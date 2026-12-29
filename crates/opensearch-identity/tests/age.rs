use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use opensearch_identity::age::{authorization_metadata_urls, issuer_metadata_urls, AgeError, AgeQuestion, AgeStore, Issuing, Offer};
use serde_json::{json, Value};

const TO: &str = "https://shop.example/answer?a=1";
const ISSUER: &str = "https://id.example/age";

fn link(changes: &[(&str, Option<&str>)], claims: &[&str]) -> String {
    let claims: Vec<Value> = claims.iter().map(|c| json!({ "path": ["eu.europa.ec.av.1", c] })).collect();
    let query = json!({ "credentials": [{ "id": "proof", "format": "mso_mdoc", "meta": { "doctype_value": "eu.europa.ec.av.1" }, "claims": claims }] });
    let query = query.to_string();
    let client = format!("redirect_uri:{TO}");
    let mut fields = vec![
        ("response_type", "vp_token"),
        ("response_mode", "direct_post"),
        ("client_id", &client),
        ("response_uri", TO),
        ("nonce", "a nonce"),
        ("state", "s&t"),
        ("dcql_query", &query),
    ];
    for (name, value) in changes {
        fields.retain(|(n, _)| n != name);
        fields.extend(value.map(|v| (*name, v)));
    }
    let mut form = url::form_urlencoded::Serializer::new("av://?".to_string());
    form.extend_pairs(fields);
    form.finish()
}

fn offer(pin: bool) -> Offer {
    let mut grant = json!({ "pre-authorized_code": "a code" });
    if pin {
        grant["tx_code"] = json!({ "length": 4 });
    }
    let text = json!({
        "credential_issuer": ISSUER,
        "credential_configuration_ids": ["identity_card", "proof_of_age"],
        "grants": { "urn:ietf:params:oauth:grant-type:pre-authorized_code": grant },
    });
    Offer::from_json(&text.to_string()).unwrap()
}

fn about() -> Value {
    json!({
        "credential_issuer": ISSUER,
        "credential_endpoint": "https://id.example/credential",
        "nonce_endpoint": "https://id.example/nonce",
        "batch_credential_issuance": { "batch_size": 3 },
        "credential_configurations_supported": {
            "identity_card": { "format": "mso_mdoc", "doctype": "eu.europa.ec.eudi.pid.1" },
            "proof_of_age": { "format": "mso_mdoc", "doctype": "eu.europa.ec.av.1" },
        },
    })
}

#[test]
fn only_plain_questions_about_age_are_answered() {
    let asked = AgeQuestion::read(&link(&[], &["age_over_18"])).unwrap();
    assert_eq!((asked.host().as_str(), asked.ages().collect::<Vec<_>>()), ("shop.example", vec![18]));
    assert_eq!(asked.refusal(), "error=access_denied&state=s%26t");

    let read = |changes: &[(&str, Option<&str>)]| AgeQuestion::read(&link(changes, &["age_over_18"]));
    // Someone else's name, a place that is not secure, and an answer sent another way.
    assert_eq!(read(&[("client_id", Some("redirect_uri:https://other.example/"))]), Err(AgeError::Invalid));
    let insecure = "http://shop.example/";
    let client = format!("redirect_uri:{insecure}");
    assert_eq!(read(&[("client_id", Some(&client)), ("response_uri", Some(insecure))]), Err(AgeError::Invalid));
    assert_eq!(read(&[("response_mode", Some("fragment"))]), Err(AgeError::Invalid));
    assert_eq!(read(&[("nonce", None)]), Err(AgeError::Invalid));
    assert_eq!(AgeQuestion::read(&format!("{}&nonce=b", link(&[], &["age_over_18"]))), Err(AgeError::Invalid));
    assert_eq!(AgeQuestion::read(&link(&[], &["age_over_18", "birth_date"])), Err(AgeError::AsksForMore));
    assert_eq!(AgeQuestion::read(&link(&[], &[])), Err(AgeError::Invalid));
    let card = r#"{"credentials":[{"id":"a","format":"mso_mdoc","meta":{"doctype_value":"eu.europa.ec.eudi.pid.1"},"claims":[{"path":["eu.europa.ec.av.1","age_over_18"]}]}]}"#;
    assert_eq!(read(&[("dcql_query", Some(card))]), Err(AgeError::AsksForMore));
    assert_eq!(AgeQuestion::read("https://shop.example/?response_type=vp_token"), Err(AgeError::NotAge));
}

#[test]
fn an_offer_is_read_and_followed() {
    let inside = "openid-credential-offer://?credential_offer=%7B%22credential_issuer%22%3A%22http%3A%2F%2Fid.example%22%2C%22credential_configuration_ids%22%3A%5B%5D%2C%22grants%22%3A%7B%22urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Apre-authorized_code%22%3A%7B%22pre-authorized_code%22%3A%22x%22%7D%7D%7D";
    assert_eq!(Offer::read(inside).err(), Some(AgeError::Invalid), "an issuer that is not secure");
    let elsewhere = Offer::read("AV://?credential_offer_uri=https%3A%2F%2Fid.example%2Foffer%2F1").unwrap();
    assert_eq!(elsewhere.err().as_deref(), Some("https://id.example/offer/1"));

    let offer = offer(true);
    assert!(offer.token_form(" 1234 ").ends_with("&pre-authorized_code=a+code&tx_code=1234"));
    assert_eq!(issuer_metadata_urls(ISSUER)[0], "https://id.example/.well-known/openid-credential-issuer/age");
    assert_eq!(authorization_metadata_urls("https://id.example").len(), 2);
    let server = json!({ "token_endpoint": "http://id.example/token" });
    assert_eq!(Issuing::token_endpoint(&server), Err(AgeError::Invalid));

    let issuing = offer.plan(&about()).unwrap();
    let request: Value = serde_json::from_str(&issuing.request(Some("n"), 5)).unwrap();
    assert_eq!(request["credential_configuration_id"], "proof_of_age");
    assert_eq!(request["proofs"]["jwt"].as_array().unwrap().len(), 3);
    for reply in [json!({}), json!({ "credentials": [] }), json!({ "credentials": [{ "credential": "oA" }] })] {
        assert!(issuing.proofs(&reply).is_err());
    }
    let mut other = about();
    other["credential_issuer"] = "https://other.example".into();
    assert_eq!(offer.plan(&other).err(), Some(AgeError::Invalid));
}

/// Fetches proofs from, and shows one to, code by others: see `age-issuer`, which needs
/// `npm install` first.
#[test]
#[ignore]
fn real_an_independent_issuer_and_website_agree() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/age-issuer");
    let mut node = Command::new("node")
        .arg("issuer.js")
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (mut to, mut from) = (node.stdin.take().unwrap(), BufReader::new(node.stdout.take().unwrap()).lines());
    let mut say = |message: Value| -> Value {
        writeln!(to, "{message}").unwrap();
        let reply: Value = serde_json::from_str(&from.next().unwrap().unwrap()).unwrap();
        assert!(reply["error"].is_null(), "{}", reply["error"].as_str().unwrap());
        reply
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let issuing = offer(false).plan(&about()).unwrap();
    let body: Value = serde_json::from_str(&issuing.request(Some("fresh"), now)).unwrap();
    let reply = say(json!({ "do": "issue", "body": body, "nonce": "fresh", "issuer": ISSUER }));
    let another = offer(false).plan(&about()).unwrap();
    assert!(another.proofs(&reply).is_err(), "proofs for keys that are not ours");

    let mut store = AgeStore { proofs: issuing.proofs(&reply).unwrap(), issuer: String::new() };
    // As it is after a restart.
    store = serde_json::from_str(&serde_json::to_string(&store).unwrap()).unwrap();
    assert_eq!((store.usable(now), store.usable(now + 40 * 86_400)), (3, 0));
    let sixteen = AgeQuestion::read(&link(&[], &["age_over_16"])).unwrap();
    assert!(store.take(&sixteen, now).is_none());

    let question = AgeQuestion::read(&link(&[], &["age_over_18"])).unwrap();
    let form = store.take(&question, now).unwrap().answer(&question).unwrap();
    assert_eq!(store.usable(now), 2);
    let fields: Vec<(String, String)> = url::form_urlencoded::parse(form.as_bytes()).into_owned().collect();
    assert_eq!((fields[1].0.as_str(), fields[1].1.as_str()), ("state", "s&t"));
    let token: Value = serde_json::from_str(&fields[0].1).unwrap();
    let mut shown = json!({
        "do": "check", "token": token["proof"][0], "clientId": format!("redirect_uri:{TO}"), "nonce": "a nonce", "responseUri": TO,
    });
    assert_eq!(say(shown.clone())["shown"], json!([["age_over_18", true]]), "and not that the user is over 21");
    shown["nonce"] = "another".into();
    writeln!(to, "{shown}").unwrap();
    assert!(from.next().unwrap().unwrap().contains("error"), "a proof must be worth nothing for another question");
    drop(to);
    node.wait().unwrap();
}
