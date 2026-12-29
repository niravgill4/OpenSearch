//! Has a file of its own so that nothing else runs meanwhile.

use std::sync::Arc;
use std::time::Duration;

use opensearch_mixnet::Mixnet;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

mod common;
use common::{echo, network};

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
