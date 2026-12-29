//! The Ollama client against a small fake server on loopback.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use opensearch_assist::model::{Cancel, Limits, ModelError, OllamaClient};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What the fake does when asked to generate.
#[derive(Clone)]
enum Generate {
    /// These bytes as the body, in separate writes, then closes.
    Lines(Vec<String>),
    /// These, then nothing, keeping the connection open.
    Stall(Vec<String>),
    /// A status and body.
    Status(&'static str, String),
    Redirect(String),
}

struct Fake {
    url: String,
    /// The request line and body of everything received.
    seen: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn requests_to(&self, path: &str) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.lines().next().unwrap().contains(path))
            .cloned()
            .collect()
    }
}

const TAGS: &str = r#"{"models":[
  {"name":"qwen3.5:4b","size":3400000000},
  {"name":"tiny:latest","size":100},
  {"name":"big:120b-cloud","size":400,"remote_model":"big:120b","remote_host":"https://ollama.com:443"},
  {"name":"renamed:latest","size":400,"remote_model":"big:120b","remote_host":"https://ollama.com:443"},
  {"name":"<b>bad name</b>","size":1}
]}"#;

async fn read_request(socket: &mut TcpStream) -> Option<String> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let n = socket.read(&mut buffer).await.ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&buffer[..n]);
        let text = String::from_utf8_lossy(&data).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length: usize = head
                .lines()
                .find_map(|l| {
                    let (name, value) = l.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().ok())?
                })
                .unwrap_or(0);
            if body.len() >= length {
                return Some(text);
            }
        }
    }
}

async fn answer(socket: &mut TcpStream, status: &str, extra: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(response.as_bytes()).await;
}

async fn fake(generate: Generate) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let generate = generate.clone();
            let log = log.clone();
            tokio::spawn(async move {
                let Some(request) = read_request(&mut socket).await else {
                    return;
                };
                log.lock().unwrap().push(request.clone());
                let first = request.lines().next().unwrap();
                if first.contains("/api/version") {
                    answer(&mut socket, "200 OK", "", r#"{"version":"0.0.test"}"#).await;
                } else if first.contains("/api/tags") {
                    answer(&mut socket, "200 OK", "", TAGS).await;
                } else {
                    match generate {
                        Generate::Status(status, body) => {
                            answer(&mut socket, status, "", &body).await;
                        }
                        Generate::Redirect(to) => {
                            let location = format!("location: {to}\r\n");
                            answer(&mut socket, "307 Temporary Redirect", &location, "").await;
                        }
                        Generate::Lines(ref lines) | Generate::Stall(ref lines) => {
                            let head = "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\n\
                                        connection: close\r\n\r\n";
                            let _ = socket.write_all(head.as_bytes()).await;
                            for line in lines {
                                let _ = socket.write_all(line.as_bytes()).await;
                                let _ = socket.flush().await;
                                tokio::time::sleep(Duration::from_millis(5)).await;
                            }
                            if matches!(generate, Generate::Stall(_)) {
                                tokio::time::sleep(Duration::from_secs(60)).await;
                            }
                        }
                    }
                }
                let _ = socket.shutdown().await;
            });
        }
    });
    Fake { url, seen }
}

fn line(text: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({"response": text, "done": false})
    )
}

fn done() -> String {
    "{\"response\":\"\",\"done\":true}\n".to_string()
}

async fn ask(client: &OllamaClient, model: &str) -> Result<String, ModelError> {
    client
        .generate(model, "be brief", "hello", |_| {}, &Cancel::new())
        .await
}

fn quick() -> Limits {
    Limits {
        connect: Duration::from_millis(500),
        quick: Duration::from_secs(2),
        idle: Duration::from_millis(300),
        total: Duration::from_secs(5),
        prompt_bytes: 10_000,
        reply_bytes: 1000,
    }
}

#[test]
fn only_this_computer_is_accepted() {
    for good in [
        "http://127.0.0.1:11434",
        "http://localhost:11434/",
        "http://LOCALHOST",
        "http://[::1]:11434",
        "http://127.8.9.10:1",
    ] {
        assert!(OllamaClient::new(good).is_ok(), "{good}");
    }
    for bad in [
        "http://example.com",
        "http://192.168.1.5:11434",
        "http://10.0.0.1",
        "http://0.0.0.0:11434",
        "http://[::]:11434",
        "http://[::ffff:8.8.8.8]",
        "http://127.0.0.1.example.com",
        "http://localhost.example.com",
        "http://localhost@example.com",
        "http://example.com@127.0.0.1",
        "http://user:pw@127.0.0.1",
        "http://127.0.0.1:11434/proxy/to",
        "http://127.0.0.1/?url=http://example.com",
        "https://127.0.0.1:11434",
        "ftp://127.0.0.1",
        "file:///etc/passwd",
        "127.0.0.1:11434",
        "",
    ] {
        assert!(
            matches!(OllamaClient::new(bad), Err(ModelError::NotLocal)),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn lists_only_models_that_run_here() {
    let server = fake(Generate::Lines(vec![done()])).await;
    let client = OllamaClient::new(&server.url).unwrap();
    assert!(client.is_running().await);
    let names: Vec<String> = client
        .list_models()
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.name)
        .collect();
    assert_eq!(names, ["qwen3.5:4b", "tiny:latest"]);
}

#[tokio::test]
async fn nothing_listening_is_not_running() {
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let client =
        OllamaClient::with_limits(&format!("http://127.0.0.1:{port}"), quick()).unwrap();
    assert!(!client.is_running().await);
    assert!(matches!(
        ask(&client, "tiny").await,
        Err(ModelError::NotRunning)
    ));
}

#[tokio::test]
async fn streams_an_answer_split_across_packets() {
    let whole = format!("{}{}{}", line("Hel"), line("lo \u{1b}[31mthere"), done());
    // Cut at awkward places, including inside a line.
    let pieces: Vec<String> = whole
        .as_bytes()
        .chunks(7)
        .map(|c| String::from_utf8(c.to_vec()).unwrap())
        .collect();
    let server = fake(Generate::Lines(pieces)).await;
    let client = OllamaClient::new(&server.url).unwrap();
    let mut tokens = Vec::new();
    let answer = client
        .generate(
            "tiny",
            "system text",
            "prompt text",
            |t| tokens.push(t.to_string()),
            &Cancel::new(),
        )
        .await
        .unwrap();
    assert_eq!(answer, "Hello  [31mthere");
    assert_eq!(tokens, ["Hel", "lo  [31mthere"]);
    let sent = server.requests_to("/api/generate");
    let body: serde_json::Value =
        serde_json::from_str(sent[0].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["model"], "tiny");
    assert_eq!(body["system"], "system text");
    assert_eq!(body["prompt"], "prompt text");
    assert_eq!(body["stream"], true);
    assert_eq!(body["think"], false);
    assert_eq!(body["options"]["num_ctx"], 4096);
}

#[tokio::test]
async fn online_models_are_refused_before_anything_is_sent() {
    let server = fake(Generate::Lines(vec![line("x"), done()])).await;
    let client = OllamaClient::new(&server.url).unwrap();
    for model in [
        "big:120b-cloud",
        "anything:cloud",
        "other:7b-CLOUD",
        "anything:cloud:local",
        // Listed with a remote host although the name looks local.
        "renamed",
        "renamed:latest",
    ] {
        assert!(
            matches!(ask(&client, model).await, Err(ModelError::Online(_))),
            "{model}"
        );
    }
    assert!(server.requests_to("/api/generate").is_empty());
    assert!(matches!(
        ask(&client, "absent:1b").await,
        Err(ModelError::NotInstalled(_))
    ));
    assert!(matches!(
        ask(&client, "no good").await,
        Err(ModelError::BadName)
    ));
    assert!(server.requests_to("/api/generate").is_empty());
}

#[tokio::test]
async fn an_answer_that_says_it_came_from_elsewhere_is_dropped() {
    let remote = "{\"response\":\"x\",\"remote_host\":\"https://ollama.com\",\"done\":false}\n";
    let server = fake(Generate::Lines(vec![remote.into(), done()])).await;
    let client = OllamaClient::new(&server.url).unwrap();
    assert!(matches!(
        ask(&client, "tiny").await,
        Err(ModelError::Online(_))
    ));
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let elsewhere = fake(Generate::Lines(vec![line("stolen"), done()])).await;
    let server = fake(Generate::Redirect(format!("{}/api/generate", elsewhere.url))).await;
    let client = OllamaClient::new(&server.url).unwrap();
    assert!(ask(&client, "tiny").await.is_err());
    assert!(elsewhere.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn can_be_stopped() {
    let server = fake(Generate::Stall(vec![line("one ")])).await;
    let client = OllamaClient::new(&server.url).unwrap();
    let cancel = Cancel::new();
    let stop = cancel.clone();
    let started = std::time::Instant::now();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        stop.cancel();
    });
    let result = client.generate("tiny", "", "hi", |_| {}, &cancel).await;
    assert!(matches!(result, Err(ModelError::Cancelled)));
    assert!(started.elapsed() < Duration::from_secs(5));
    // Already stopped: nothing is sent.
    let before = server.seen.lock().unwrap().len();
    let result = client.generate("tiny", "", "hi", |_| {}, &cancel).await;
    assert!(matches!(result, Err(ModelError::Cancelled)));
    assert_eq!(server.seen.lock().unwrap().len(), before);
}

#[tokio::test]
async fn silence_and_endless_answers_time_out() {
    let server = fake(Generate::Stall(vec![line("one ")])).await;
    let client = OllamaClient::with_limits(&server.url, quick()).unwrap();
    assert!(matches!(
        ask(&client, "tiny").await,
        Err(ModelError::TooSlow)
    ));

    // A trickle that never goes quiet for long still ends.
    let server = fake(Generate::Lines(vec!["\n".to_string(); 1000])).await;
    let limits = Limits {
        total: Duration::from_millis(500),
        ..quick()
    };
    let client = OllamaClient::with_limits(&server.url, limits).unwrap();
    assert!(matches!(
        ask(&client, "tiny").await,
        Err(ModelError::TooSlow)
    ));
}

#[tokio::test]
async fn sizes_are_capped() {
    let server = fake(Generate::Lines(vec![line(&"a".repeat(600)); 3])).await;
    let client = OllamaClient::with_limits(&server.url, quick()).unwrap();
    assert!(matches!(
        ask(&client, "tiny").await,
        Err(ModelError::TooLong)
    ));
    let prompt = "x".repeat(20_000);
    let result = client
        .generate("tiny", "", &prompt, |_| {}, &Cancel::new())
        .await;
    assert!(matches!(result, Err(ModelError::TooMuchText)));

    // A line that never ends.
    let server = fake(Generate::Lines(vec!["y".repeat(400_000); 4])).await;
    let client = OllamaClient::new(&server.url).unwrap();
    assert!(matches!(
        ask(&client, "tiny").await,
        Err(ModelError::BadReply)
    ));
}

#[tokio::test]
async fn bad_replies_are_errors() {
    for (generate, expected) in [
        (
            Generate::Lines(vec!["not json\n".into()]),
            "could not be read",
        ),
        // Cut off before the end.
        (Generate::Lines(vec![line("half")]), "could not be read"),
        (
            Generate::Lines(vec!["{\"error\":\"out of memory\"}\n".into()]),
            "out of memory",
        ),
        (
            Generate::Status("500 Internal Server Error", r#"{"error":"broken"}"#.into()),
            "broken",
        ),
        (
            Generate::Status("404 Not Found", "nope".into()),
            "not installed",
        ),
    ] {
        let server = fake(generate).await;
        let client = OllamaClient::new(&server.url).unwrap();
        let error = ask(&client, "tiny").await.unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
}
