//! A whole network on this computer.

use std::sync::Arc;
use std::time::{Duration, Instant};

use data_encoding::BASE64;
use opensearch_mixnet::{Directory, ExitPolicy, MixError, Mixnet, Relay, RelayEntry, RelayKey, Rhythm};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const RHYTHM: Rhythm = Rhythm { cells_up_per_second: 40, cells_down_per_second: 40, delay_ms: 10 };

/// Relays by different people, of which the last connects to `port`.
async fn network(port: u16) -> (Vec<Relay>, Arc<Mixnet>) {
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
async fn echo() -> u16 {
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

async fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < Duration::from_secs(15), "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn streams_arrive_whole_and_in_order() {
    let port = echo().await;
    let (relays, net) = network(port).await;
    let lane = net.lane();
    let mut all = Vec::new();
    for n in 0..4u8 {
        let mut stream = lane.connect("127.0.0.1", port).await.unwrap();
        all.push(tokio::spawn(async move {
            // More than may be on its way at once.
            let sent: Vec<u8> = (0..600_000u32).map(|i| (i.wrapping_mul(31) >> 3) as u8 ^ n).collect();
            let (mut read, mut write) = tokio::io::split(&mut stream);
            let mut back = Vec::new();
            let (_, read) = tokio::join!(
                async {
                    write.write_all(&sent[..sent.len() / (1 + n as usize * 20)]).await.unwrap();
                    write.shutdown().await.unwrap();
                },
                read.read_to_end(&mut back),
            );
            read.unwrap();
            assert!(back == sent[..sent.len() / (1 + n as usize * 20)], "stream {n}");
        }));
    }
    for stream in all {
        stream.await.unwrap();
    }
    assert!(relays.iter().all(|r| r.circuits() == 1), "one connection for the lane");
    let _other = net.lane().connect("127.0.0.1", port).await.unwrap();
    assert!(relays.iter().all(|r| r.circuits() == 2), "and one of its own for another");

    drop(lane);
    until("a lane that nobody has any more should close", || relays.iter().all(|r| r.circuits() == 1)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_websites_can_be_reached() {
    let port = echo().await;
    let (_relays, net) = network(port).await;
    let lane = net.lane();
    assert_eq!(lane.connect("127.0.0.1", 22).await.err(), Some(MixError::Refused), "another port");
    assert_eq!(lane.connect("name.invalid", port).await.err(), Some(MixError::Refused));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut directory = net.directory().clone();
    directory.relays[2].address = listener.local_addr().unwrap().to_string();
    directory.relays[2].key = BASE64.encode(RelayKey::from_seed([9; 32]).public());
    let policy = ExitPolicy { ports: vec![port], private_too: false };
    let _exit = Relay::start(listener, RelayKey::from_seed([9; 32]), directory.clone(), Some(policy)).await.unwrap();
    for relay in &_relays {
        relay.use_directory(directory.clone());
    }
    let refused = Mixnet::new(directory).lane().connect("127.0.0.1", port).await;
    assert_eq!(refused.err(), Some(MixError::Refused), "the computer the relay runs on");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_stops_or_pretends_is_noticed() {
    let port = echo().await;
    let (mut relays, net) = network(port).await;
    let mut stream = net.lane().connect("127.0.0.1", port).await.unwrap();
    stream.write_all(b"hello").await.unwrap();
    let mut back = [0; 5];
    stream.read_exact(&mut back).await.unwrap();

    // Someone else at the address of a relay.
    let mut directory = net.directory().clone();
    for relay in &mut directory.relays {
        relay.key = BASE64.encode(RelayKey::from_seed([relay.name.len() as u8 + relay.exit as u8; 32]).public());
    }
    assert_eq!(Mixnet::new(directory).lane().connect("127.0.0.1", port).await.err(), Some(MixError::Impostor));

    relays.clear();
    let gone = Mixnet::new(net.directory().clone()).lane().connect("127.0.0.1", port).await;
    assert_eq!(gone.err(), Some(MixError::Unreachable));
}

/// Someone who watches the user's line must not see when something is sent.
#[tokio::test(flavor = "multi_thread")]
async fn the_line_looks_the_same_whether_or_not_it_is_used() {
    let port = echo().await;
    let (_relays, net) = network(port).await;
    // A wire tap before each relay counts what passes.
    let mut directory = net.directory().clone();
    let (up, down) = (Arc::new(std::sync::atomic::AtomicU64::new(0)), Arc::new(std::sync::atomic::AtomicU64::new(0)));
    for relay in &mut directory.relays {
        let tap = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let real = std::mem::replace(&mut relay.address, tap.local_addr().unwrap().to_string());
        let (up, down) = (Arc::clone(&up), Arc::clone(&down));
        tokio::spawn(async move {
            while let Ok((user, _)) = tap.accept().await {
                let there = TcpStream::connect(&real).await.unwrap();
                let ((user_read, user_write), (read, write)) = (user.into_split(), there.into_split());
                tokio::spawn(count(user_read, write, Arc::clone(&up)));
                tokio::spawn(count(read, user_write, Arc::clone(&down)));
            }
        });
    }
    let lane = Mixnet::new(directory).lane();
    let mut stream = lane.connect("127.0.0.1", port).await.unwrap();
    let passed = |during: Duration| {
        let (up, down) = (Arc::clone(&up), Arc::clone(&down));
        async move {
            let read = || (up.load(std::sync::atomic::Ordering::Relaxed), down.load(std::sync::atomic::Ordering::Relaxed));
            let before = read();
            tokio::time::sleep(during).await;
            ((read().0 - before.0) as f64, (read().1 - before.1) as f64)
        }
    };
    let quiet = passed(Duration::from_secs(3)).await;
    let busy = tokio::spawn(async move {
        let mut buffer = vec![7; 60_000];
        loop {
            stream.write_all(&buffer).await.unwrap();
            stream.read_exact(&mut buffer).await.unwrap();
        }
    });
    let used = passed(Duration::from_secs(3)).await;
    busy.abort();
    let alike = |a: f64, b: f64| (a / b - 1.0).abs() < 0.1;
    assert!(quiet.0 > 100_000.0 && alike(quiet.0, used.0) && alike(quiet.1, used.1), "{quiet:?} {used:?}");
}

async fn count(mut from: tokio::net::tcp::OwnedReadHalf, mut to: tokio::net::tcp::OwnedWriteHalf, passed: Arc<std::sync::atomic::AtomicU64>) {
    let mut buffer = vec![0; 65536];
    while let Ok(n @ 1..) = from.read(&mut buffer).await {
        passed.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
        if to.write_all(&buffer[..n]).await.is_err() {
            return;
        }
    }
}
