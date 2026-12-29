//! A proxy set in the environment must not be used. Alone in its own file, because it changes
//! the environment of the whole test process.

use std::net::TcpListener;
use std::time::Duration;

use opensearch_assist::model::{Limits, OllamaClient};

#[test]
fn a_proxy_from_the_environment_is_ignored() {
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    let address = format!("http://{}", proxy.local_addr().unwrap());
    for name in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        std::env::set_var(name, &address);
    }
    std::env::remove_var("NO_PROXY");
    std::env::remove_var("no_proxy");

    let limits = Limits {
        quick: Duration::from_millis(500),
        ..Limits::default()
    };
    // Port 9 has nothing listening: the request fails unless a proxy takes it.
    let client = OllamaClient::with_limits("http://127.0.0.1:9", limits).unwrap();
    let running = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(client.is_running());
    assert!(!running);
    assert!(proxy.accept().is_err(), "the request went to the proxy");
}
