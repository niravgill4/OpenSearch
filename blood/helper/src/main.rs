//! `opensearch-helper tor` runs an embedded Tor client and reports to the browser that started it,
//! over the loopback connection named in `OPENSEARCH_REPORT`: first the secret from there, then
//! `port N`, then `status ...` every second. It ends when that connection does, so it never
//! outlives the browser. `opensearch-helper device-secret PATH` prints the device secret as hex.

use std::io::Write;
use std::net::TcpStream;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use opensearch_net::{EmbeddedTorProxy, TorStatus, TrackerBlocker};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["tor"] => tor(),
        ["device-secret", path] => device_secret(path),
        _ => Err("usage: opensearch-helper tor | device-secret PATH".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn tor() -> Result<(), Box<dyn std::error::Error>> {
    let report = std::env::var("OPENSEARCH_REPORT")?;
    let (to, secret) = report.split_once(' ').ok_or("OPENSEARCH_REPORT is not `PORT SECRET`")?;
    let mut browser = TcpStream::connect(("127.0.0.1", to.parse::<u16>()?))?;
    writeln!(browser, "{secret}")?;
    let runtime = tokio::runtime::Runtime::new()?;
    // Blood checks trackers and the offline lock before it connects; this is the second check.
    let blocker = Arc::new(TrackerBlocker::with_builtin_rules());
    let proxy = EmbeddedTorProxy::start(runtime.handle(), blocker, Arc::new(AtomicBool::new(false)))?;
    writeln!(browser, "port {}", proxy.port())?;
    proxy.trigger_bootstrap();
    loop {
        let now = match proxy.status() {
            // The client was told to start above, so this only means that it has not begun yet.
            TorStatus::Idle => "Starting".to_string(),
            TorStatus::Bootstrapping(f) => format!("Bootstrapping {:.0}%", f * 100.0),
            TorStatus::Ready => "Connected".to_string(),
            TorStatus::Error(e) => format!("Error: {}", e.replace('\n', " ")),
        };
        writeln!(browser, "status {now}")?;
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn device_secret(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let key = opensearch_vault::load_or_create_device_secret(path)?;
    let hex: String = key.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    println!("{hex}");
    Ok(())
}
