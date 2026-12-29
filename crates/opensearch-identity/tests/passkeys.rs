//! Checks the answers as a website's server would.

use data_encoding::BASE64URL_NOPAD as B64;
use opensearch_identity::passkeys::{create, Asked, Kind, Moment, PasskeyStore, Refusal, Request};
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::pkcs8::DecodePublicKey;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MOMENT: Moment = Moment { now: 100, verified: true, copied: false };

fn ask(request: Value, page: &str) -> Result<Asked, Refusal> {
    Request::read(&request.to_string()).unwrap().check(page)
}

fn new_key(rp: Option<&str>, page: &str) -> Result<Asked, Refusal> {
    ask(
        json!({ "kind": "create", "number": 3, "challenge": "AAEC", "rpId": rp, "rpName": "Shop", "userId": "dXNlcg", "userName": "dana@example.com", "algorithms": [-8, -7, -257] }),
        page,
    )
}

fn binary(answer: &Value, field: &str) -> Vec<u8> {
    B64.decode(answer[field].as_str().unwrap().as_bytes()).unwrap()
}

#[test]
fn a_server_accepts_a_new_passkey_and_its_signature() {
    let asked = new_key(Some("example.com"), "https://login.example.com/join?x=1").unwrap();
    let (passkey, made) = create(&asked, MOMENT);

    let client: Value = serde_json::from_slice(&binary(&made, "clientDataJSON")).unwrap();
    assert_eq!(client, json!({ "type": "webauthn.create", "challenge": "AAEC", "origin": "https://login.example.com", "crossOrigin": false }));
    let data = binary(&made, "authenticatorData");
    assert_eq!(data[..32], Sha256::digest(b"example.com")[..]);
    assert_eq!(data[32], 0x01 | 0x04 | 0x08 | 0x40);
    assert_eq!(data[53..55], [0, 32]);
    assert_eq!(B64.encode(&data[55..87]), passkey.id);
    assert_eq!(data.len(), 164);
    let attestation = binary(&made, "attestationObject");
    assert!(attestation.ends_with(&data) && attestation.starts_with(b"\xa3\x63fmt\x64none"));
    let public = VerifyingKey::from(p256::PublicKey::from_public_key_der(&binary(&made, "publicKey")).unwrap());
    let point = public.to_encoded_point(false);
    assert_eq!((&data[97..129], &data[132..]), (&point.x().unwrap()[..], &point.y().unwrap()[..]));

    let mut store = PasskeyStore::default();
    store.add(passkey);
    let sign_in = ask(json!({ "kind": "get", "number": 4, "challenge": "BBBB", "rpId": "example.com" }), "https://example.com/").unwrap();
    assert_eq!(sign_in.kind, Kind::SignIn);
    let id = store.matching(&sign_in)[0].id.clone();
    let answer = store.passkeys[0].sign(&sign_in, Moment { verified: false, copied: true, ..MOMENT }).unwrap();
    assert_eq!((answer["id"].as_str().unwrap(), answer["userHandle"].as_str().unwrap()), (id.as_str(), "dXNlcg"));
    let mut signed = binary(&answer, "authenticatorData");
    assert_eq!(signed[32], 0x01 | 0x08 | 0x10);
    signed.extend(Sha256::digest(binary(&answer, "clientDataJSON")));
    public.verify(&signed, &Signature::from_der(&binary(&answer, "signature")).unwrap()).unwrap();
}

#[test]
fn a_website_can_ask_only_for_its_own_passkeys() {
    for (rp, page) in [
        ("bank.example", "https://evil.example/"),
        ("example.com", "https://notexample.com/"),
        ("com", "https://example.com/"),
        ("co.uk", "https://shop.co.uk/"),
        ("github.io", "https://someone.github.io/"),
        ("login.example.com", "https://example.com/"),
        ("example.com", "http://example.com/"),
        ("127.0.0.1", "https://127.0.0.1/"),
    ] {
        assert!(matches!(new_key(Some(rp), page), Err(Refusal::Forbidden(3, "SecurityError"))), "{rp} on {page}");
    }
    assert_eq!(new_key(None, "https://a.example.com/").unwrap().rp_id, "a.example.com");
}

#[test]
fn lists_from_the_website_are_respected() {
    let asked = new_key(None, "https://example.com/").unwrap();
    let (passkey, _) = create(&asked, MOMENT);
    let id = passkey.id.clone();
    let mut store = PasskeyStore::default();
    store.add(passkey);
    let get = |allowed: &[&str], page| ask(json!({ "kind": "get", "challenge": "AAAA", "allowed": allowed }), page).unwrap();
    assert_eq!(store.matching(&get(&[&id], "https://example.com/")).len(), 1);
    assert!(store.matching(&get(&["AAAA"], "https://example.com/")).is_empty());
    assert!(store.matching(&get(&[], "https://a.example.com/")).is_empty());
    let mut again = asked.clone();
    assert!(!store.excluded(&again));
    again.excluded.push(id.clone());
    assert!(store.excluded(&again));
    // A second passkey for the same account takes the first one's place.
    store.add(create(&asked, MOMENT).0);
    assert_eq!(store.passkeys.len(), 1);
    assert!(!store.delete(&id));
}

#[test]
fn odd_requests_are_refused_or_left_to_the_system() {
    let page = "https://example.com/";
    let with = |field: &str, value: Value| {
        let mut request = json!({ "kind": "create", "number": 9, "challenge": "AAEC", "userId": "dXNlcg", "algorithms": [-7] });
        request[field] = value;
        ask(request, page)
    };
    assert_eq!(with("algorithms", json!([-257])).unwrap_err(), Refusal::System(9));
    assert_eq!(with("attachment", json!("cross-platform")).unwrap_err(), Refusal::System(9));
    assert_eq!(with("kind", json!("withdraw")).unwrap_err(), Refusal::Withdrawn(9));
    assert_eq!(with("challenge", json!("\"}")).unwrap_err(), Refusal::Forbidden(9, "TypeError"));
    assert_eq!(with("userId", json!("")).unwrap_err(), Refusal::Forbidden(9, "TypeError"));
    assert_eq!(with("userName", json!("a\u{202e}b\nc")).unwrap().user_name, "abc");
    assert!(Request::read("nonsense").is_none() && Request::read(&"a".repeat(200_000)).is_none());
}
