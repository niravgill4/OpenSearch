//! A whole network on this computer.

use std::time::{Duration, Instant};

use data_encoding::BASE64;
use opensearch_mixnet::{ExitPolicy, MixError, Mixnet, Relay, RelayKey};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

mod common;
use common::{echo, network};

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
