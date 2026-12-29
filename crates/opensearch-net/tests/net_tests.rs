use std::net::{IpAddr, Ipv4Addr};

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use opensearch_index::{PirDatabase, PirShardServer};
use opensearch_net::{
    build_dns_a_query, is_public_address, parse_dns_response, sanitize_url, DohResolver, Gate, Dial, Outcome,
    EmbeddedTorProxy, FingerprintShield, FirstPartyCookieJar, IsolationPartition,
    NetError, PirHttpClient, PirHttpServer, RoutingPolicy,
    SecurityLevel, SessionRoutingState, ShieldedClient, ShieldedSocksProxy,
    SplitStateCoordinator, TorStatus, TrackerBlocker,
};

#[test]
fn test_tracker_blocker_domains_subdomains_and_exceptions() {
    let blocker = TrackerBlocker::from_rules(&[
        "! Comment",
        "||doubleclick.net^",
        "||google-analytics.com^",
        "@@||safe.doubleclick.net^",
        "/beacon.js",
    ]);

    assert!(blocker.should_block("https://ad.doubleclick.net/imp"));
    assert!(blocker.should_block("https://ssl.google-analytics.com/ga.js"));
    assert!(blocker.should_block("https://example.org/assets/beacon.js?v=1"));
    assert!(!blocker.should_block("https://safe.doubleclick.net/ok"));
    assert!(!blocker.should_block("https://rust-lang.org/learn"));
}

#[test]
fn test_sanitize_url_strips_tracking() {
    let clean = sanitize_url("https://example.com/search?q=rust&utm_source=x&fbclid=123&gclid=456");
    assert_eq!(clean, "https://example.com/search?q=rust");
}

#[test]
fn test_fpi_blocks_third_party_cookies_and_isolates_sites() {
    let mut jar = FirstPartyCookieJar::new();
    let part_a = IsolationPartition::new("https://news.example.com/article", "ephemeral-1");
    let part_b = IsolationPartition::new("https://shop.other.org/cart", "ephemeral-1");

    // First-party cookie succeeds.
    assert!(jar.store_set_cookie(&part_a, "https://example.com/auth", "sid=abc123; HttpOnly"));
    assert_eq!(
        jar.cookie_header_for(&part_a, "https://www.example.com/home").as_deref(),
        Some("sid=abc123")
    );

    // Third-party cookie on same tab is blocked.
    assert!(!jar.store_set_cookie(&part_a, "https://tracker.net/pixel", "uid=evil"));
    assert_eq!(jar.cookie_header_for(&part_a, "https://tracker.net/pixel"), None);

    // Different top-level site never sees site A's cookies.
    assert_eq!(jar.cookie_header_for(&part_b, "https://example.com/embed"), None);

    // Profile wipe clears all cookies for ephemeral-1.
    jar.wipe_profile("ephemeral-1");
    assert_eq!(jar.cookie_header_for(&part_a, "https://example.com/home"), None);
}

#[test]
fn test_doh_wire_query_and_response_roundtrip() {
    let q = build_dns_a_query("example.com").unwrap();
    // Header (12) + 7,"example" (8) + 3,"com" (4) + 0 (1) + QTYPE (2) + QCLASS (2) = 29
    assert_eq!(q.len(), 29);

    // Build a synthetic RFC 1035 response with 1 A record (93.184.216.34, TTL=300)
    let mut resp = q.clone();
    resp[2] = 0x81; // QR=1, RD=1
    resp[3] = 0x80; // RA=1
    resp[7] = 0x01; // ANCOUNT=1
    resp.extend_from_slice(&[0xC0, 0x0C]); // Name pointer to offset 12
    resp.extend_from_slice(&[0x00, 0x01]); // TYPE A
    resp.extend_from_slice(&[0x00, 0x01]); // CLASS IN
    resp.extend_from_slice(&300u32.to_be_bytes()); // TTL 300
    resp.extend_from_slice(&[0x00, 0x04]); // RDLENGTH 4
    resp.extend_from_slice(&[93, 184, 216, 34]);

    let (ips, ttl) = parse_dns_response(&resp).unwrap();
    assert_eq!(ips, vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))]);
    assert_eq!(ttl, 300);
}

#[test]
fn test_anti_fingerprint_preload_js() {
    let js = FingerprintShield::preload_hardening_js(42);
    assert!(js.contains("iceTransportPolicy: 'relay'"));
    assert!(js.contains("hardwareConcurrency"));
    assert!(js.contains("getBattery"));

    let safer_js = FingerprintShield::preload_hardening_js_with_level(42, SecurityLevel::Safer);
    assert!(safer_js.contains("AudioContext"));
    assert!(safer_js.contains("WebGL2RenderingContext"));
    // Hiding must not mean breaking.
    assert!(!safer_js.contains("sendBeacon") && !safer_js.contains("return null;"));
}

#[tokio::test]
async fn test_shielded_client_blocks_tracker_before_network() {
    let client = ShieldedClient::new(
        RoutingPolicy::DirectShielded,
        TrackerBlocker::with_builtin_rules(),
        "https://dns.quad9.net/dns-query",
    )
    .unwrap();

    let part = IsolationPartition::new("https://example.com", "default");
    let err = client
        .fetch_shielded("https://doubleclick.net/ad.js", &part)
        .await
        .unwrap_err();
    assert!(matches!(err, NetError::BlockedByShield { .. }));
}

#[tokio::test]
async fn test_embedded_tor_proxy_binds_loopback_nonblocking() {
    let blocker = Arc::new(TrackerBlocker::with_builtin_rules());
    let offline = Arc::new(AtomicBool::new(false));
    let proxy = EmbeddedTorProxy::start(&tokio::runtime::Handle::current(), Gate::new(blocker, offline)).unwrap();
    assert_ne!(proxy.port(), 0);
    assert!(proxy.socks5_addr().starts_with("127.0.0.1:"));
    assert!(matches!(
        proxy.status(),
        TorStatus::Idle | TorStatus::Bootstrapping(_) | TorStatus::Ready
    ));
}

#[tokio::test]
async fn test_shielded_socks_proxy_blocks_trackers_and_binds_loopback() {
    let blocker = Arc::new(TrackerBlocker::with_builtin_rules());
    assert!(blocker.should_block_host("ad.doubleclick.net"));
    assert!(!blocker.should_block_host("rust-lang.org"));

    let doh = Arc::new(DohResolver::new("https://1.1.1.1/dns-query").unwrap());
    let offline = Arc::new(AtomicBool::new(false));
    let proxy = ShieldedSocksProxy::start(&tokio::runtime::Handle::current(), Gate::new(blocker, offline), doh).unwrap();
    assert_ne!(proxy.port(), 0);
    assert!(proxy.socks5_addr().starts_with("127.0.0.1:"));
}

#[test]
fn test_oblivious_split_state_routing() {
    let state = SessionRoutingState {
        session_id: [0xABu8; 16],
        destination_hash: *blake3::hash(b"https://example.org").as_bytes(),
        epoch: 42,
        route_flags: 0x07,
    };
    let key = [0x99u8; 32];

    let shares = SplitStateCoordinator::split(&state, 3, &key).unwrap();
    assert_eq!(shares.len(), 3);

    // Fewer than 3 shares must fail reconstruction.
    assert!(SplitStateCoordinator::reconstruct(&shares[0..2], &key).is_err());

    // All 3 shares reconstruct the exact original state.
    let recovered = SplitStateCoordinator::reconstruct(&shares, &key).unwrap();
    assert_eq!(recovered, state);

    // Tampered share fails MAC verification.
    let mut tampered = shares.clone();
    tampered[1].share_bytes[0] ^= 0xFF;
    assert!(SplitStateCoordinator::reconstruct(&tampered, &key).is_err());
}

#[tokio::test]
async fn test_live_http_two_server_xor_pir() {
    let records = vec![
        b"dns:example.com=93.184.216.34".to_vec(),
        b"dns:eff.org=173.239.79.196".to_vec(),
        b"dns:rust-lang.org=13.224.161.90".to_vec(),
    ];
    let db = PirDatabase::from_records(records.clone()).unwrap();
    let shard_a = Arc::new(PirShardServer::new(db.clone()));
    let shard_b = Arc::new(PirShardServer::new(db.clone()));

    let rt = tokio::runtime::Handle::current();
    let srv_a = PirHttpServer::start(&rt, "127.0.0.1:0", shard_a).unwrap();
    let srv_b = PirHttpServer::start(&rt, "127.0.0.1:0", shard_b).unwrap();

    let client = reqwest::Client::new();
    let recovered = PirHttpClient::query(&client, &srv_a.url(), &srv_b.url(), records.len(), 2)
        .await
        .unwrap();
    assert_eq!(recovered, db.get_plain(2).unwrap());
}

#[test]
fn test_trailing_dot_does_not_get_past_the_blocker() {
    let blocker = TrackerBlocker::with_builtin_rules();
    assert!(blocker.should_block_host("ad.doubleclick.net."));
    assert!(blocker.should_block("https://ad.doubleclick.net./imp"));
}

#[test]
fn test_only_public_addresses_count_as_public() {
    for private in [
        "0.0.0.0", "10.1.2.3", "100.64.0.1", "127.0.0.1", "169.254.169.254", "172.16.0.1",
        "192.168.1.1", "224.0.0.1", "255.255.255.255", "::", "::1", "::ffff:192.168.1.1",
        "fc00::1", "fe80::1", "ff02::1",
    ] {
        assert!(!is_public_address(private.parse().unwrap()), "{private}");
    }
    for public in ["1.1.1.1", "100.128.0.1", "172.32.0.1", "93.184.216.34", "2606:4700::1111"] {
        assert!(is_public_address(public.parse().unwrap()), "{public}");
    }
}

#[tokio::test]
async fn test_direct_proxy_refuses_to_reach_this_computer() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let local = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = local.local_addr().unwrap().port();
    let proxy = ShieldedSocksProxy::start(
        &tokio::runtime::Handle::current(),
        Gate::new(Arc::new(TrackerBlocker::with_builtin_rules()), Arc::new(AtomicBool::new(false))),
        Arc::new(DohResolver::new("https://1.1.1.1/dns-query").unwrap()),
    )
    .unwrap();

    let mut client = tokio::net::TcpStream::connect(("127.0.0.1", proxy.port())).await.unwrap();
    client.write_all(&[5, 1, 0]).await.unwrap();
    let mut greeting = [0u8; 2];
    client.read_exact(&mut greeting).await.unwrap();
    let mut request = vec![5, 1, 0, 1, 127, 0, 0, 1];
    request.extend_from_slice(&port.to_be_bytes());
    client.write_all(&request).await.unwrap();
    let mut reply = [0u8; 10];
    client.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply[1], 0x02);
    let reached = tokio::time::timeout(std::time::Duration::from_millis(200), local.accept()).await;
    assert!(reached.is_err(), "the local service was reached");
}

#[tokio::test]
async fn test_redirect_to_a_blocked_address_is_not_followed() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = server.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = server.accept().await.unwrap();
        let _ = socket.read(&mut [0u8; 2048]).await;
        let _ = socket
            .write_all(b"HTTP/1.1 302 Found\r\nLocation: http://ad.doubleclick.net./x\r\nContent-Length: 0\r\n\r\n")
            .await;
    });
    let client = ShieldedClient::new(
        RoutingPolicy::DirectShielded,
        TrackerBlocker::with_builtin_rules(),
        "https://1.1.1.1/dns-query",
    )
    .unwrap();
    let url = format!("http://{address}/");
    let partition = IsolationPartition::new(&url, "test");
    let error = client.fetch_shielded(&url, &partition).await.unwrap_err();
    assert!(format!("{error:?}").contains("redirect to a blocked address"), "{error:?}");
}

#[tokio::test]
async fn test_each_tor_tab_gets_its_own_port() {
    let tor = EmbeddedTorProxy::start(
        &tokio::runtime::Handle::current(),
        Gate::new(Arc::new(TrackerBlocker::with_builtin_rules()), Arc::new(AtomicBool::new(false))),
    )
    .unwrap();
    let first = tor.listen_isolated("tab-1").unwrap();
    let second = tor.listen_isolated("tab-2").unwrap();
    assert_ne!(first.port(), second.port());
    assert_ne!(first.port(), tor.port());
    let port = first.port();
    drop(first);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

async fn socks_connect(proxy_port: u16, host: &str, port: u16) -> (tokio::net::TcpStream, u8) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut client = tokio::net::TcpStream::connect(("127.0.0.1", proxy_port)).await.unwrap();
    client.write_all(&[5, 1, 0]).await.unwrap();
    client.read_exact(&mut [0u8; 2]).await.unwrap();
    let mut request = vec![5, 1, 0, 3, host.len() as u8];
    request.extend_from_slice(host.as_bytes());
    request.extend_from_slice(&port.to_be_bytes());
    client.write_all(&request).await.unwrap();
    let mut reply = [0u8; 10];
    client.read_exact(&mut reply).await.unwrap();
    (client, reply[1])
}

/// A SOCKS5 server that accepts any request and echoes what it is sent.
async fn echo_vpn() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                s.read_exact(&mut [0u8; 3]).await.unwrap();
                s.write_all(&[5, 0]).await.unwrap();
                let mut head = [0u8; 5];
                s.read_exact(&mut head).await.unwrap();
                s.read_exact(&mut vec![0u8; head[4] as usize + 2]).await.unwrap();
                s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    address
}

#[tokio::test]
async fn test_a_vpn_port_records_traffic_and_never_falls_back() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let offline = Arc::new(AtomicBool::new(false));
    let mut gate = Gate::new(Arc::new(TrackerBlocker::with_builtin_rules()), Arc::clone(&offline));
    gate.sink = Some(Arc::new(move |e| sink.lock().unwrap().push(e)));
    let doh = Arc::new(DohResolver::new("https://127.0.0.1:1/dns-query").unwrap());
    let proxy = ShieldedSocksProxy::start(&tokio::runtime::Handle::current(), gate, doh).unwrap();

    let vpn = proxy.listen("tab-7", Dial::Upstream(echo_vpn().await)).unwrap();
    let (mut client, code) = socks_connect(vpn.port(), "example.com", 443).await;
    assert_eq!(code, 0);
    client.write_all(b"hello").await.unwrap();
    let mut echoed = [0u8; 5];
    client.read_exact(&mut echoed).await.unwrap();
    assert_eq!(&echoed, b"hello");

    // The offline lock cuts connections that are already open.
    offline.store(true, std::sync::atomic::Ordering::Relaxed);
    let ended = tokio::time::timeout(std::time::Duration::from_secs(2), client.read(&mut [0u8; 1])).await;
    assert!(matches!(ended, Ok(Ok(0)) | Ok(Err(_))), "{ended:?}");
    let (_, code) = socks_connect(vpn.port(), "example.com", 443).await;
    assert_eq!(code, 2);
    offline.store(false, std::sync::atomic::Ordering::Relaxed);

    let (_, code) = socks_connect(vpn.port(), "ad.doubleclick.net", 443).await;
    assert_eq!(code, 2);
    let dead = proxy.listen("tab-8", Dial::Upstream("127.0.0.1:1".to_string())).unwrap();
    let (_, code) = socks_connect(dead.port(), "example.com", 443).await;
    assert_eq!(code, 4);

    let events = events.lock().unwrap();
    let seen: Vec<_> = events.iter().map(|e| (e.source.as_str(), e.host.as_str(), &e.outcome)).collect();
    assert_eq!(seen[0], ("tab-7", "example.com", &Outcome::Opened));
    assert_eq!((events[1].outcome.clone(), events[1].bytes_up, events[1].bytes_down), (Outcome::Closed, 5, 5));
    assert!(matches!(seen[2].2, Outcome::Blocked(why) if why == "offline lock"));
    assert!(matches!(seen[3].2, Outcome::Blocked(why) if why == "tracker or ad"));
    assert!(matches!(seen[4], ("tab-8", "example.com", Outcome::Failed(_))));
}

#[tokio::test]
async fn test_many_lookups_of_one_name_all_finish() {
    let doh = Arc::new(DohResolver::new("https://127.0.0.1:1/dns-query").unwrap());
    let lookups: Vec<_> = (0..200)
        .map(|_| {
            let doh = Arc::clone(&doh);
            tokio::spawn(async move { doh.resolve("example.com").await.is_err() })
        })
        .collect();
    for lookup in lookups {
        let failed = tokio::time::timeout(std::time::Duration::from_secs(20), lookup).await;
        assert!(failed.expect("a lookup hung").unwrap());
    }
}

/// Three relays on this computer, and a real website behind them.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn real_a_website_opens_through_the_mixnet() {
    use opensearch_mixnet::{Directory, ExitPolicy, Mixnet, Relay, RelayEntry, RelayKey, Rhythm};

    let mut directory = Directory { name: "Test".into(), expires: u64::MAX, rhythm: Rhythm::default(), relays: Vec::new() };
    let mut listeners = Vec::new();
    for n in 0..3u8 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        directory.relays.push(RelayEntry {
            name: n.to_string(),
            operator: n.to_string(),
            address: listener.local_addr().unwrap().to_string(),
            key: data_encoding::BASE64.encode(RelayKey::from_seed([n; 32]).public()),
            exit: n == 0,
        });
        listeners.push(listener);
    }
    let mut relays = Vec::new();
    for (n, listener) in listeners.into_iter().enumerate() {
        let exit = (n == 0).then(ExitPolicy::default);
        relays.push(Relay::start(listener, RelayKey::from_seed([n as u8; 32]), directory.clone(), exit).await.unwrap());
    }
    let gate = Gate::new(Arc::new(TrackerBlocker::with_builtin_rules()), Arc::new(AtomicBool::new(false)));
    let doh = Arc::new(DohResolver::new("https://1.1.1.1/dns-query").unwrap());
    let proxy = ShieldedSocksProxy::start(&tokio::runtime::Handle::current(), gate, doh).unwrap();
    let port = proxy.listen("test", Dial::Mixnet(Mixnet::new(directory).lane())).unwrap();
    let policy = RoutingPolicy::TorIsolated { socks5_addr: format!("127.0.0.1:{}", port.port()), isolation_id: "test".into() };
    let client = ShieldedClient::new(policy, TrackerBlocker::with_builtin_rules(), "https://1.1.1.1/dns-query").unwrap();
    let url = "https://example.com/";
    let page = client.fetch_shielded(url, &IsolationPartition::new(url, "test")).await.unwrap();
    assert!(page.status == 200 && page.body.contains("Example Domain"));
    assert!(relays.iter().all(|r| r.circuits() == 1));
    println!("MIXNET opened {url}");
}
