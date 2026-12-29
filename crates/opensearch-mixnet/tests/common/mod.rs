use std::sync::Arc;

use data_encoding::BASE64;
use opensearch_mixnet::{Directory, ExitPolicy, Mixnet, Relay, RelayEntry, RelayKey, Rhythm};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

const RHYTHM: Rhythm = Rhythm { cells_up_per_second: 40, cells_down_per_second: 40, delay_ms: 10 };

/// Relays by different people, of which the last connects to `port`.
pub async fn network(port: u16) -> (Vec<Relay>, Arc<Mixnet>) {
    let mut listeners = Vec::new();
    let mut directory = Directory { name: "Test".into(), expires: u64::MAX, rhythm: RHYTHM, relays: Vec::new() };
    for n in 0..3u8 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        directory.relays.push(RelayEntry {
            name: format!("Relay {n}"),
            operator: format!("Operator {n}"),
            address: listener.local_addr().unwrap().to_string(),
            key: BASE64.encode(RelayKey::from_seed([n; 32]).public()),
            exit: n == 2,
        });
        listeners.push(listener);
    }
    let mut relays = Vec::new();
    for (n, listener) in listeners.into_iter().enumerate() {
        let exit = (n == 2).then(|| ExitPolicy { ports: vec![port], private_too: true });
        relays.push(Relay::start(listener, RelayKey::from_seed([n as u8; 32]), directory.clone(), exit).await.unwrap());
    }
    (relays, Mixnet::new(directory))
}

/// A website that sends back what it gets, and closes when the visitor has finished.
pub async fn echo() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = socket.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
                let _ = write.shutdown().await;
            });
        }
    });
    port
}
