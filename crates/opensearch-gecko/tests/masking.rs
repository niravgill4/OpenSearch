//! Asks a real Firefox what a website can learn. Needs one installed, or `OPENSEARCH_FIREFOX`.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;

use opensearch_gecko::{find, Connection, MaskedWindow};

const PAGE: &str = r#"<!doctype html><title>Probe</title><script>
const gl = document.createElement('canvas').getContext('webgl');
const info = gl && gl.getExtension('WEBGL_debug_renderer_info');
const draw = () => {
  const c = document.createElement('canvas'); c.width = c.height = 40;
  const x = c.getContext('2d'); x.fillStyle = '#123456'; x.fillRect(0, 0, 40, 40); x.fillText('mask', 3, 20);
  return x.getImageData(0, 0, 40, 40).data.join();
};
const seen = {
  zone: new Date(2026, 6, 1).getTimezoneOffset(),
  language: navigator.language,
  screen: screen.width === innerWidth && screen.height === innerHeight,
  ratio: devicePixelRatio,
  graphics: gl ? gl.getParameter(info ? info.UNMASKED_RENDERER_WEBGL : gl.RENDERER) : 'none',
  canvas: draw() === draw(),
  touch: navigator.maxTouchPoints,
  rtc: typeof RTCPeerConnection,
  cores: navigator.hardwareConcurrency,
};
fetch('/seen', { method: 'POST', body: JSON.stringify(seen) });
</script>"#;

/// A proxy that plays every website itself.
fn serve(mut stream: TcpStream, hosts: &Sender<String>, seen: &Sender<String>) -> Option<()> {
    let mut byte = [0; 2];
    stream.read_exact(&mut byte).ok()?;
    stream.read_exact(&mut vec![0; byte[1] as usize]).ok()?;
    stream.write_all(&[5, 0]).ok()?;
    let mut head = [0; 5];
    stream.read_exact(&mut head).ok()?;
    // An address instead of a name would mean that Firefox looked the name up itself.
    let mut rest = vec![0; if head[3] == 3 { head[4] as usize + 2 } else { 5 }];
    stream.read_exact(&mut rest).ok()?;
    let host = if head[3] == 3 { String::from_utf8_lossy(&rest[..rest.len() - 2]).into_owned() } else { "an address".into() };
    hosts.send(host.clone()).ok()?;
    // It has no certificate, and Firefox tries that first.
    if host != "probe.test" || rest.ends_with(&443u16.to_be_bytes()) {
        return None;
    }
    stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).ok()?;
    let mut request = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let n = stream.read(&mut buffer).ok().filter(|n| *n > 0)?;
        request.extend_from_slice(&buffer[..n]);
        let text = String::from_utf8_lossy(&request);
        if text.starts_with("POST /seen") {
            if let Some((_, body)) = text.split_once("\r\n\r\n").filter(|(_, b)| b.ends_with('}')) {
                seen.send(body.to_string()).ok()?;
                return stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").ok();
            }
        } else if text.ends_with("\r\n\r\n") {
            let page = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}", PAGE.len());
            return stream.write_all(page.as_bytes()).ok();
        }
    }
}

#[test]
#[ignore]
fn real_firefox_hides_the_computer() {
    let firefox = find().expect("Firefox is not installed");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let ((hosts, asked), (seen, answer)) = (channel(), channel());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (hosts, seen) = (hosts.clone(), seen.clone());
            std::thread::spawn(move || serve(stream, &hosts, &seen));
        }
    });
    // Another time zone and language than the ones it should claim.
    std::env::set_var("TZ", "Asia/Tokyo");
    std::env::set_var("LANG", "pt_PT.UTF-8");
    let profile = std::env::temp_dir().join(format!("opensearch_masked_{}", std::process::id()));
    let mut window = MaskedWindow::open(&firefox, profile.clone(), &Connection { proxy_port: port, https_only: false }, "http://probe.test/").unwrap();
    let seen: String = answer.recv_timeout(Duration::from_secs(40)).expect("the page did not answer");
    println!("MASK {seen}");
    // What it does by itself takes a little while.
    std::thread::sleep(Duration::from_secs(20));
    let hosts: BTreeSet<String> = asked.try_iter().collect();
    println!("MASK reached {hosts:?}");
    assert!(window.is_open());
    drop(window);
    assert!(!profile.exists(), "the profile is still there");

    for part in [r#""zone":0"#, r#""language":"en-US""#, r#""screen":true"#, r#""canvas":false"#, r#""rtc":"undefined""#] {
        assert!(seen.contains(part), "{part} is not in {seen}");
    }
    assert!(!seen.contains("llvmpipe") && !seen.contains("Microsoft Basic"), "the graphics card shows: {seen}");
    // Mozilla's lists of revoked certificates and the like, which cannot be turned off,
    // with the servers for their signatures and files, and on Windows a look for a new version.
    let lists = [
        "aus5.mozilla.org",
        "firefox.settings.services.mozilla.com",
        "content-signature-2.cdn.mozilla.net",
        "firefox-settings-attachments.cdn.mozilla.net",
    ];
    let others: Vec<_> = hosts.iter().filter(|h| *h != "probe.test" && !lists.contains(&h.as_str())).collect();
    assert!(others.is_empty(), "it talked to {others:?}");
}
