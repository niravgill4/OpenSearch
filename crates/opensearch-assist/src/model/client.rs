//! A client for an Ollama server on this computer.
//!
//! The address must be a loopback one, proxies and redirects are off, and models that Ollama
//! would run on its own servers ("cloud" models) are refused: a local address alone does not
//! keep the page text on this computer.

use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::{Response, StatusCode};
use serde::Deserialize;
use serde_json::json;
use url::{Host, Url};

use crate::text;

/// Where Ollama listens unless told otherwise.
pub const DEFAULT_URL: &str = "http://127.0.0.1:11434";

/// How often a wait checks whether it was cancelled.
const TICK: Duration = Duration::from_millis(50);
const MAX_LIST_BYTES: usize = 1024 * 1024;
const MAX_LINE_BYTES: usize = 1024 * 1024;
const MAX_STREAM_BYTES: usize = 32 * 1024 * 1024;
const MAX_NAME: usize = 200;
const MAX_MODELS: usize = 500;

/// Messages are written for the person using the browser.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("The model server must be on this computer.")]
    NotLocal,
    #[error("Ollama is not running on this computer.")]
    NotRunning,
    #[error("The model {0} is not installed.")]
    NotInstalled(String),
    #[error("The model {0} runs on someone else's computers, so it is not used.")]
    Online(String),
    #[error("That is not a model name.")]
    BadName,
    #[error("That is too much text for the model.")]
    TooMuchText,
    #[error("The answer grew too long and was stopped.")]
    TooLong,
    #[error("The model took too long to answer.")]
    TooSlow,
    #[error("Stopped.")]
    Cancelled,
    #[error("The model server reported a problem: {0}")]
    Server(String),
    #[error("The model server sent a reply that could not be read.")]
    BadReply,
}

/// A stop button that can be pressed from any thread. Clones share it.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// How long to wait and how much to accept.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub connect: Duration,
    /// For short questions: is the server there, which models has it.
    pub quick: Duration,
    /// The longest silence while generating. The first word can be slow: the model has to
    /// be read from disk.
    pub idle: Duration,
    /// The longest a whole answer may take.
    pub total: Duration,
    pub prompt_bytes: usize,
    pub reply_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(2),
            quick: Duration::from_secs(5),
            idle: Duration::from_secs(180),
            total: Duration::from_secs(900),
            prompt_bytes: 200 * 1024,
            reply_bytes: 200 * 1024,
        }
    }
}

/// A model this computer has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledModel {
    pub name: String,
    pub size_bytes: u64,
}

#[derive(Deserialize)]
struct Tags {
    #[serde(default)]
    models: Vec<Tag>,
}

#[derive(Deserialize)]
struct Tag {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    remote_model: Option<String>,
    #[serde(default)]
    remote_host: Option<String>,
}

impl Tag {
    fn is_online(&self) -> bool {
        is_online_name(&self.name)
            || [&self.remote_model, &self.remote_host]
                .iter()
                .any(|r| r.as_deref().is_some_and(|r| !r.is_empty()))
    }
}

#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    response: String,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    remote_model: Option<String>,
    #[serde(default)]
    remote_host: Option<String>,
}

/// Talks to Ollama. Its methods need a Tokio runtime with the time and IO drivers.
#[derive(Debug, Clone)]
pub struct OllamaClient {
    base: Url,
    http: reqwest::Client,
    limits: Limits,
}

impl OllamaClient {
    /// `base_url` such as [`DEFAULT_URL`]. Anything but `localhost` or a loopback address
    /// is refused.
    pub fn new(base_url: &str) -> Result<Self, ModelError> {
        Self::with_limits(base_url, Limits::default())
    }

    pub fn with_limits(base_url: &str, limits: Limits) -> Result<Self, ModelError> {
        let base = loopback_url(base_url)?;
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(limits.connect)
            .build()
            .map_err(|_| ModelError::NotRunning)?;
        Ok(Self { base, http, limits })
    }

    pub async fn is_running(&self) -> bool {
        #[derive(Deserialize)]
        struct Version {
            #[serde(rename = "version")]
            _version: String,
        }
        self.get("api/version")
            .await
            .is_ok_and(|body| serde_json::from_slice::<Version>(&body).is_ok())
    }

    /// The models that run on this computer.
    pub async fn list_models(&self) -> Result<Vec<InstalledModel>, ModelError> {
        Ok(self
            .tags()
            .await?
            .into_iter()
            .filter(|t| !t.is_online() && is_model_name(&t.name))
            .map(|t| InstalledModel {
                name: t.name,
                size_bytes: t.size,
            })
            .collect())
    }

    /// Asks `model` and hands each piece of the answer to `on_token` as it arrives. Returns
    /// the whole answer. Both are untrusted text with control characters removed.
    pub async fn generate(
        &self,
        model: &str,
        system: &str,
        prompt: &str,
        mut on_token: impl FnMut(&str),
        cancel: &Cancel,
    ) -> Result<String, ModelError> {
        if !is_model_name(model) {
            return Err(ModelError::BadName);
        }
        if is_online_name(model) {
            return Err(ModelError::Online(model.to_string()));
        }
        let bytes = system.len().saturating_add(prompt.len());
        if bytes > self.limits.prompt_bytes {
            return Err(ModelError::TooMuchText);
        }
        let end = Instant::now() + self.limits.total;
        let latest = format!("{model}:latest");
        let tags = wait(self.tags(), end, cancel).await??;
        let tag = tags
            .iter()
            .find(|t| t.name == model)
            .or_else(|| tags.iter().find(|t| t.name == latest))
            .ok_or_else(|| ModelError::NotInstalled(model.to_string()))?;
        if tag.is_online() {
            return Err(ModelError::Online(model.to_string()));
        }

        // Ollama cuts off the start of a prompt that does not fit, which would lose the
        // instructions, so make room. Three bytes to a token is on the careful side.
        let context = (bytes / 3 + 1536).clamp(4096, 32_768);
        let body = json!({
            "model": model,
            "system": system,
            "prompt": prompt,
            "stream": true,
            "think": false,
            "options": { "num_ctx": context, "num_predict": 4096, "temperature": 0.2 },
        });
        let request = self
            .http
            .post(self.url("api/generate")?)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string());
        let idle = |end: Instant| end.min(Instant::now() + self.limits.idle);
        let mut response = wait(request.send(), idle(end), cancel)
            .await?
            .map_err(|_| ModelError::NotRunning)?;
        if response.status() != StatusCode::OK {
            let status = response.status();
            let body = read_body(&mut response, MAX_LIST_BYTES, idle(end), cancel).await?;
            if status == StatusCode::NOT_FOUND {
                return Err(ModelError::NotInstalled(model.to_string()));
            }
            let message = serde_json::from_slice::<Chunk>(&body)
                .ok()
                .and_then(|c| c.error)
                .unwrap_or_else(|| format!("error {}", status.as_u16()));
            return Err(ModelError::Server(text::line(&message, 200)));
        }

        let mut answer = String::new();
        let mut buffer: Vec<u8> = Vec::new();
        let mut received = 0usize;
        loop {
            let piece = wait(response.chunk(), idle(end), cancel)
                .await?
                .map_err(|_| ModelError::BadReply)?;
            let finished = piece.is_none();
            match piece {
                Some(piece) => {
                    received = received.saturating_add(piece.len());
                    if received > MAX_STREAM_BYTES {
                        return Err(ModelError::TooLong);
                    }
                    buffer.extend_from_slice(&piece);
                }
                None => buffer.push(b'\n'),
            }
            let mut used = 0;
            while let Some(at) = buffer[used..].iter().position(|&b| b == b'\n') {
                let line = &buffer[used..used + at];
                used += at + 1;
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let chunk: Chunk =
                    serde_json::from_slice(line).map_err(|_| ModelError::BadReply)?;
                if chunk.remote_model.is_some() || chunk.remote_host.is_some() {
                    return Err(ModelError::Online(model.to_string()));
                }
                if let Some(error) = chunk.error {
                    return Err(ModelError::Server(text::line(&error, 200)));
                }
                if !chunk.response.is_empty() {
                    let token = text::clean(&chunk.response, MAX_LINE_BYTES);
                    if answer.len().saturating_add(token.len()) > self.limits.reply_bytes {
                        return Err(ModelError::TooLong);
                    }
                    answer.push_str(&token);
                    on_token(&token);
                    if cancel.is_cancelled() {
                        return Err(ModelError::Cancelled);
                    }
                }
                if chunk.done {
                    return Ok(answer);
                }
            }
            buffer.drain(..used);
            if finished || buffer.len() > MAX_LINE_BYTES {
                return Err(ModelError::BadReply);
            }
        }
    }

    fn url(&self, path: &str) -> Result<Url, ModelError> {
        self.base.join(path).map_err(|_| ModelError::NotLocal)
    }

    async fn get(&self, path: &str) -> Result<Vec<u8>, ModelError> {
        let end = Instant::now() + self.limits.quick;
        let never = Cancel::new();
        let request = self.http.get(self.url(path)?);
        let mut response = wait(request.send(), end, &never)
            .await?
            .map_err(|_| ModelError::NotRunning)?;
        if response.status() != StatusCode::OK {
            return Err(ModelError::Server(format!(
                "error {}",
                response.status().as_u16()
            )));
        }
        read_body(&mut response, MAX_LIST_BYTES, end, &never).await
    }

    async fn tags(&self) -> Result<Vec<Tag>, ModelError> {
        let body = self.get("api/tags").await?;
        let mut tags: Tags = serde_json::from_slice(&body).map_err(|_| ModelError::BadReply)?;
        tags.models.truncate(MAX_MODELS);
        Ok(tags.models)
    }
}

/// Waits for `future`, but not past `end` and not after `cancel`.
async fn wait<F: Future>(
    future: F,
    end: Instant,
    cancel: &Cancel,
) -> Result<F::Output, ModelError> {
    let mut future = pin!(future);
    loop {
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ModelError::TooSlow);
        }
        if let Ok(output) = tokio::time::timeout(left.min(TICK), future.as_mut()).await {
            return Ok(output);
        }
    }
}

async fn read_body(
    response: &mut Response,
    cap: usize,
    end: Instant,
    cancel: &Cancel,
) -> Result<Vec<u8>, ModelError> {
    let mut body = Vec::new();
    while let Some(piece) = wait(response.chunk(), end, cancel)
        .await?
        .map_err(|_| ModelError::BadReply)?
    {
        if body.len().saturating_add(piece.len()) > cap {
            return Err(ModelError::BadReply);
        }
        body.extend_from_slice(&piece);
    }
    Ok(body)
}

/// Checks that an address is this computer, and writes `localhost` as `127.0.0.1` so that no
/// name lookup can send it elsewhere.
fn loopback_url(base_url: &str) -> Result<Url, ModelError> {
    let mut url =
        Url::parse(text::truncate(base_url.trim(), 2048)).map_err(|_| ModelError::NotLocal)?;
    let plain = url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none();
    let local = match url.host() {
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        Some(Host::Domain(name)) if name.eq_ignore_ascii_case("localhost") => {
            url.set_host(Some("127.0.0.1"))
                .map_err(|_| ModelError::NotLocal)?;
            true
        }
        _ => false,
    };
    if plain && local {
        Ok(url)
    } else {
        Err(ModelError::NotLocal)
    }
}

fn is_model_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-:/".contains(c))
}

/// Ollama sends `name:cloud` and `name:tag-cloud` to its own servers.
fn is_online_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let mut parts: Vec<&str> = name.split(':').collect();
    // A trailing ":local" does not hide an earlier "cloud".
    while parts.len() > 1 && parts.last() == Some(&"local") {
        parts.pop();
    }
    parts.len() > 1
        && parts
            .last()
            .is_some_and(|tag| *tag == "cloud" || tag.ends_with("-cloud"))
}
