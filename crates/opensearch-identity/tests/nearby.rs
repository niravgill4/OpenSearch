use opensearch_identity::nearby::*;
use opensearch_identity::Error;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::net::{TcpListener, TcpStream};

const HELLO: usize = 38;
const CONFIRM: usize = 32;

fn payload(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn code(text: &str) -> PairingCode {
    PairingCode::parse(text).unwrap()
}

#[test]
fn pairing_codes() {
    let generated = PairingCode::generate();
    assert_eq!(generated.digits().len(), 6);
    assert_eq!(code("123 456"), code("123-456"));
    for bad in ["", "12345", "1234567", "12345a", "１２３４５６"] {
        assert!(PairingCode::parse(bad).is_err(), "{bad}");
    }
    assert!(!format!("{:?}", code("987654")).contains("987654"));
}

#[tokio::test]
async fn send_over_duplex_with_a_tiny_buffer() {
    for len in [0, 1, 65536, 200_000] {
        let data = payload(len);
        let (a, b) = duplex(7);
        let secret = code("111111");
        let mut sent = 0;
        let mut got = 0;
        let (served, received) = tokio::join!(
            serve_once(a, &secret, &data, |p| sent = p.done),
            receive(b, &secret, |p| got = p.done),
        );
        served.unwrap();
        assert_eq!(received.unwrap().expose(), data);
        assert_eq!((sent, got), (len as u64, len as u64));
    }
}

/// The app runs transfers on a multi-threaded runtime.
#[tokio::test(flavor = "multi_thread")]
async fn transfers_can_be_spawned() {
    let (a, b) = duplex(1024);
    let secret = code("121212");
    let theirs = secret.clone();
    let sender = tokio::spawn(async move { serve_once(a, &secret, b"hello", |_| {}).await });
    let receiver = tokio::spawn(async move { receive(b, &theirs, |_| {}).await });
    sender.await.unwrap().unwrap();
    assert_eq!(receiver.await.unwrap().unwrap().expose(), b"hello");
    let (a, b) = duplex(1024);
    let secret = code("121212");
    let one = tokio::spawn(async move { exchange(a, &code("121212"), b"1", |_| {}).await });
    let two = tokio::spawn(async move { exchange(b, &secret, b"2", |_| {}).await });
    assert_eq!(one.await.unwrap().unwrap().expose(), b"2");
    assert_eq!(two.await.unwrap().unwrap().expose(), b"1");
}

#[tokio::test]
async fn exchange_over_loopback_tcp() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (mine, theirs) = (payload(3_000_000), payload(2_000_000));
    let secret = code("222222");
    let host = async {
        let (stream, _) = listener.accept().await.unwrap();
        exchange(stream, &secret, &mine, |_| {}).await
    };
    let guest = async {
        let stream = TcpStream::connect(address).await.unwrap();
        exchange(stream, &secret, &theirs, |_| {}).await
    };
    let (host_got, guest_got) = tokio::join!(host, guest);
    assert_eq!(host_got.unwrap().expose(), theirs);
    assert_eq!(guest_got.unwrap().expose(), mine);
}

#[tokio::test]
async fn wrong_code_reveals_nothing() {
    let (a, b) = duplex(1024);
    let (right, wrong) = (code("333333"), code("333334"));
    let (served, received) = tokio::join!(
        serve_once(a, &right, b"private", |_| {}),
        receive(b, &wrong, |_| {}),
    );
    assert_eq!(served.unwrap_err(), Error::Pairing);
    assert_eq!(received.unwrap_err(), Error::Pairing);
}

#[tokio::test]
async fn mismatched_roles_are_refused() {
    let secret = code("444444");
    let (a, b) = duplex(1024);
    let (one, two) = tokio::join!(
        serve_once(a, &secret, b"x", |_| {}),
        exchange(b, &secret, b"y", |_| {}),
    );
    assert_eq!(one.unwrap_err(), Error::Pairing);
    assert_eq!(two.unwrap_err(), Error::Pairing);
}

#[tokio::test]
async fn a_reflected_session_is_refused() {
    // The attacker knows no code and just sends back whatever arrives.
    let (a, mut echo) = duplex(1 << 16);
    let reflect = async move {
        let mut buffer = [0u8; 256];
        while let Ok(n) = echo.read(&mut buffer).await {
            if n == 0 || echo.write_all(&buffer[..n]).await.is_err() {
                break;
            }
        }
    };
    let secret = code("555555");
    let (result, ()) = tokio::join!(exchange(a, &secret, b"data", |_| {}), reflect);
    assert_eq!(result.unwrap_err(), Error::Pairing);
}

#[tokio::test]
async fn garbage_and_early_close_fail_cleanly() {
    let secret = code("666666");
    for garbage in [&b""[..], &[0u8; 10], &[0xff; 200]] {
        let (a, mut b) = duplex(1024);
        let attacker = async {
            let _ = b.write_all(garbage).await;
            let _ = b.shutdown().await;
            let mut sink = Vec::new();
            let _ = b.read_to_end(&mut sink).await;
        };
        let (result, ()) = tokio::join!(receive(a, &secret, |_| {}), attacker);
        assert_eq!(result.unwrap_err(), Error::Pairing);
    }
}

#[tokio::test(start_paused = true)]
async fn a_silent_peer_times_out() {
    let (a, _b) = duplex(1024);
    let result = receive(a, &code("777777"), |_| {}).await;
    assert_eq!(result.unwrap_err(), Error::Timeout);
}

/// What a man in the middle does to the sender's frame number `index`.
#[derive(Clone, Copy, Debug)]
enum Attack {
    None,
    Flip(usize),
    Drop(usize),
    Replay(usize),
    Swap(usize),
    CutAfter(usize),
    Oversize(usize),
}

async fn forward(
    from: &mut (impl AsyncReadExt + Unpin),
    to: &mut (impl AsyncWriteExt + Unpin),
    len: usize,
) -> Option<()> {
    let mut bytes = vec![0; len];
    from.read_exact(&mut bytes).await.ok()?;
    to.write_all(&bytes).await.ok()
}

async fn frame(from: &mut (impl AsyncReadExt + Unpin)) -> Option<Vec<u8>> {
    let len = from.read_u32().await.ok()?;
    let mut bytes = len.to_be_bytes().to_vec();
    bytes.resize(4 + len as usize, 0);
    from.read_exact(&mut bytes[4..]).await.ok()?;
    Some(bytes)
}

async fn relay(
    from: &mut (impl AsyncReadExt + Unpin),
    to: &mut (impl AsyncWriteExt + Unpin),
    attack: Attack,
) -> Option<()> {
    forward(from, to, HELLO).await?;
    forward(from, to, CONFIRM).await?;
    let mut index = 0;
    while let Some(mut bytes) = frame(from).await {
        match attack {
            Attack::Flip(at) if at == index => *bytes.last_mut()? ^= 1,
            Attack::Drop(at) if at == index => bytes.clear(),
            Attack::Replay(at) if at == index => bytes.extend_from_within(..),
            Attack::Swap(at) if at == index => {
                let next = frame(from).await?;
                bytes.splice(0..0, next);
            }
            Attack::CutAfter(at) if at == index => break,
            Attack::Oversize(at) if at == index => bytes[..4].fill(0xff),
            _ => {}
        }
        to.write_all(&bytes).await.ok()?;
        index += 1;
    }
    Some(())
}

async fn tamper(sender: DuplexStream, receiver: DuplexStream, attack: Attack) {
    let (mut from_sender, mut to_sender) = tokio::io::split(sender);
    let (mut from_receiver, mut to_receiver) = tokio::io::split(receiver);
    let forwards = async {
        relay(&mut from_sender, &mut to_receiver, attack).await;
        let _ = to_receiver.shutdown().await;
    };
    let backwards = async {
        let _ = tokio::io::copy(&mut from_receiver, &mut to_sender).await;
        let _ = to_sender.shutdown().await;
    };
    tokio::join!(forwards, backwards);
}

/// Time is paused, so a side left waiting times out at once.
#[tokio::test(start_paused = true)]
async fn tampering_truncation_and_replay_are_detected() {
    // Frames: 0 start, 1..=3 data, 4 end.
    let data = payload(150_000);
    let secret = code("888888");
    let mut attacks = vec![Attack::None];
    for at in 0..5 {
        attacks.extend([
            Attack::Flip(at),
            Attack::Drop(at),
            Attack::Replay(at),
            Attack::CutAfter(at),
            Attack::Oversize(at),
        ]);
        if at < 4 {
            attacks.push(Attack::Swap(at));
        }
    }
    for attack in attacks {
        let (a, middle_a) = duplex(1 << 20);
        let (middle_b, b) = duplex(1 << 20);
        let (served, received, ()) = tokio::join!(
            serve_once(a, &secret, &data, |_| {}),
            receive(b, &secret, |_| {}),
            tamper(middle_a, middle_b, attack),
        );
        match attack {
            Attack::None => {
                served.unwrap();
                assert_eq!(received.unwrap().expose(), data);
            }
            // A repeat of the final frame arrives after the receiver is done.
            Attack::Replay(4) => assert_eq!(received.unwrap().expose(), data),
            _ => {
                let error = received.unwrap_err();
                assert!(
                    matches!(error, Error::Transfer | Error::Timeout),
                    "{attack:?}: {error:?}"
                );
                assert!(served.is_err(), "{attack:?}");
            }
        }
    }
}

#[tokio::test]
async fn oversized_payloads_are_refused_before_connecting() {
    let big = vec![0u8; MAX_PAYLOAD + 1];
    let (a, _b) = duplex(64);
    let result = serve_once(a, &code("999999"), &big, |_| {}).await;
    assert_eq!(result.unwrap_err(), Error::TooLarge("payload"));
}

#[test]
fn local_addresses_exclude_loopback() {
    assert!(local_addresses().iter().all(|ip| !ip.is_loopback()));
}
