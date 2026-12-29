use opensearch_identity::passwords::*;
use opensearch_identity::{registrable_domain, Error, Secret, SecretBytes};

fn login(site: &str, user: &str, password: &str) -> Login {
    Login {
        site: site.into(),
        username: user.into(),
        password: Secret::new(password),
        ..Login::default()
    }
}

fn store(sites: &[&str]) -> PasswordStore {
    let mut store = PasswordStore::default();
    for site in sites {
        store.add(login(site, site, "pw"), 1).unwrap();
    }
    store
}

fn sites<'a>(found: &[&'a Login]) -> Vec<&'a str> {
    found.iter().map(|l| l.site.as_str()).collect()
}

#[test]
fn add_update_delete_search() {
    let mut store = PasswordStore::default();
    let id = store.add(login("example.com", "ann", "one"), 10).unwrap();
    assert_eq!(id.len(), 32);
    assert_eq!(store.get(&id).unwrap().created, 10);
    assert!(store.mark_used(&id, 20));

    let mut changed = store.get(&id).unwrap().clone();
    changed.password = Secret::new("two");
    changed.created = 999;
    changed.used = 0;
    store.update(changed, 30).unwrap();
    let saved = store.get(&id).unwrap();
    assert_eq!((saved.created, saved.updated, saved.used), (10, 30, 20));
    assert_eq!(saved.password.expose(), "two");

    assert_eq!(store.search("ANN").len(), 1);
    assert_eq!(store.search("two").len(), 0, "passwords are not searched");
    assert!(store.delete(&id));
    assert!(!store.delete(&id));
    assert_eq!(
        store.update(login("a.com", "b", "c"), 1),
        Err(Error::NotFound)
    );
}

#[test]
fn rejects_bad_or_oversized_logins() {
    let mut store = PasswordStore::default();
    assert!(store.add(login("", "a", "b"), 1).is_err());
    assert!(store
        .add(login("javascript:alert(1)", "a", "b"), 1)
        .is_err());
    let long = "x".repeat(5000);
    assert_eq!(
        store.add(login("a.com", "a", &long), 1),
        Err(Error::TooLarge("password"))
    );
}

#[test]
fn matches_exact_host_first_then_registrable_domain() {
    let store = store(&["https://mail.example.com", "example.com", "www.example.com"]);
    let found = store.matches_for("https://www.example.com/login?x=1");
    assert_eq!(
        sites(&found),
        ["www.example.com", "example.com", "https://mail.example.com"]
    );
}

#[test]
fn never_matches_lookalikes_or_unsafe_pages() {
    let store = store(&["example.com", "alice.github.io", "example.co.uk"]);
    for url in [
        "http://example.com",
        "example.com",
        "https://examp1e.com",
        "https://example.com.evil.com",
        "https://evil-example.com",
        "https://exаmple.com", // Cyrillic a
        "https://example.com@evil.com",
        "https://example.com:8443",
        "https://bob.github.io",
        "https://github.io",
        "https://other.co.uk",
        "https://example.org",
        "data:text/html,https://example.com",
        "file:///example.com",
    ] {
        assert!(store.matches_for(url).is_empty(), "{url}");
    }
    assert_eq!(store.matches_for("https://EXAMPLE.com./a").len(), 1);
    assert_eq!(store.matches_for("https://x.alice.github.io").len(), 1);
}

#[test]
fn addresses_without_a_registrable_domain_need_the_same_host() {
    let store = store(&["http://192.168.1.1", "https://localhost:8443"]);
    assert_eq!(store.matches_for("https://192.168.1.1/").len(), 1);
    assert!(store.matches_for("https://192.168.1.2/").is_empty());
    assert_eq!(store.matches_for("https://localhost:8443/").len(), 1);
    assert!(store.matches_for("https://localhost:9000/").is_empty());
    assert_eq!(
        registrable_domain("https://a.b.example.co.uk/x").unwrap(),
        "example.co.uk"
    );
    assert_eq!(registrable_domain("192.168.1.1"), None);
}

#[test]
fn fill_script_encodes_values_and_pins_the_origin() {
    let hostile = "a\"'\\`${x}</script>\u{2028}\n";
    let entry = login("http://Example.com/path", hostile, hostile);
    let script = fill_script(&entry);
    assert!(script.contains(r#""origin":"https://example.com""#));
    assert!(!script.contains("</script>") && !script.contains('\u{2028}'));
    // The argument is exactly one JSON object holding the original values.
    let start = script.rfind("})({").unwrap() + 3;
    let data: serde_json::Value = serde_json::from_str(&script[start..script.len() - 2]).unwrap();
    assert_eq!(data["password"], hostile);
    assert_eq!(data["username"], hostile);
    assert_eq!(fill_script(&login("ftp://x", "a", "b")), "false");
}

#[test]
fn fill_script_for_a_subdomain_page_only_when_it_matches() {
    let entry = login("example.com", "u", "p");
    let script = fill_script_for(&entry, "https://accounts.example.com/signin").unwrap();
    assert!(script.contains(r#""origin":"https://accounts.example.com""#));
    assert!(fill_script_for(&entry, "https://example.org").is_none());
    assert!(fill_script_for(&entry, "http://example.com").is_none());
}

#[test]
fn generator_honours_options() {
    let options = GeneratorOptions::default();
    for _ in 0..200 {
        let password = generate_password(&options).unwrap();
        let text = password.expose();
        assert_eq!(text.len(), 20);
        assert!(!text.contains(['I', 'l', '1', '|', 'O', '0', 'o', '\'', '"', '`']));
        assert!(text.chars().any(|c| c.is_ascii_lowercase()));
        assert!(text.chars().any(|c| c.is_ascii_uppercase()));
        assert!(text.chars().any(|c| c.is_ascii_digit()));
        assert!(text.chars().any(|c| c.is_ascii_punctuation()));
    }
    let digits = GeneratorOptions {
        length: 6,
        lowercase: false,
        uppercase: false,
        symbols: false,
        exclude_ambiguous: false,
        ..options
    };
    assert!(generate_password(&digits)
        .unwrap()
        .expose()
        .bytes()
        .all(|b| b.is_ascii_digit()));
    for length in [0, 3, 257, usize::MAX] {
        assert!(generate_password(&GeneratorOptions { length, ..options }).is_err());
    }
}

#[test]
fn passphrases() {
    let phrase = generate_passphrase(6, " ").unwrap();
    assert_eq!(phrase.expose().split(' ').count(), 6);
    assert_ne!(phrase, generate_passphrase(6, " ").unwrap());
    assert!(generate_passphrase(2, " ").is_err());
    assert!(generate_passphrase(21, " ").is_err());
}

#[test]
fn weak_and_reused() {
    let mut store = PasswordStore::default();
    for (site, password) in [
        ("a.com", "password123!"),
        ("b.com", "Xq7#mV2$pL9@wZ4!"),
        ("c.com", "Xq7#mV2$pL9@wZ4!"),
        ("d.com", "short1!"),
        ("e.com", "ann-goes-shopping"),
        ("f.com", "correct-horse-battery-staple"),
    ] {
        store.add(login(site, "ann-goes", password), 1).unwrap();
    }
    assert_eq!(sites(&store.weak()), ["a.com", "d.com", "e.com"]);
    let reused = store.reused();
    assert_eq!(reused.len(), 1);
    assert_eq!(sites(&reused[0]), ["b.com", "c.com"]);
}

#[test]
fn import_skips_repeats_and_junk() {
    let mut store = PasswordStore::default();
    let batch = vec![
        login("a.com", "u", "p"),
        login("a.com", "u", "p"),
        login("", "u", "p"),
    ];
    assert_eq!(store.import(batch.clone(), 1), 1);
    assert_eq!(store.import(batch, 2), 0);
}

#[test]
fn totp_matches_rfc_6238_vectors() {
    let seeds: [(TotpAlgorithm, &[u8]); 3] = [
        (TotpAlgorithm::Sha1, b"12345678901234567890"),
        (TotpAlgorithm::Sha256, b"12345678901234567890123456789012"),
        (
            TotpAlgorithm::Sha512,
            b"1234567890123456789012345678901234567890123456789012345678901234",
        ),
    ];
    let vectors: [(u64, [&str; 3]); 6] = [
        (59, ["94287082", "46119246", "90693936"]),
        (1111111109, ["07081804", "68084774", "25091201"]),
        (1111111111, ["14050471", "67062674", "99943326"]),
        (1234567890, ["89005924", "91819424", "93441116"]),
        (2000000000, ["69279037", "90698825", "38618901"]),
        (20000000000, ["65353130", "77737706", "47863826"]),
    ];
    for (time, codes) in vectors {
        for ((algorithm, seed), code) in seeds.iter().zip(codes) {
            let totp = Totp::new(SecretBytes::new(seed.to_vec()), 8, 30, *algorithm).unwrap();
            assert_eq!(totp.code(time), code, "{algorithm:?} at {time}");
        }
    }
}

#[test]
fn totp_from_text_and_uri() {
    // Base32 of "12345678901234567890"; the last six digits of the vector above.
    let key = "gezd gnbv gy3t qojq gezd gnbv gy3t qojq";
    assert_eq!(Totp::parse(key).unwrap().code(59), "287082");
    let uri = format!(
        "otpauth://totp/Site:me?secret={}&digits=8&period=30&algorithm=SHA1",
        key.replace(' ', "")
    );
    assert_eq!(Totp::parse(&uri).unwrap().code(59), "94287082");
    assert_eq!(Totp::parse(&uri).unwrap().seconds_left(59), 1);
    let mut entry = login("a.com", "u", "p");
    assert_eq!(entry.totp_code(59), None);
    entry.totp = Some(Secret::new(key));
    assert_eq!(entry.totp_code(59).as_deref(), Some("287082"));
    for bad in [
        "",
        "not base32 !!",
        "otpauth://hotp/x?secret=GEZDGNBV",
        "otpauth://totp/x",
        "otpauth://totp/x?secret=GEZDGNBV&digits=99",
        "otpauth://totp/x?secret=GEZDGNBV&period=0",
    ] {
        assert!(Totp::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn secrets_stay_out_of_debug_and_errors() {
    let mut entry = login("a.com", "u", "hunter2-password");
    entry.notes = Secret::new("hunter2-notes");
    entry.totp = Some(Secret::new("GEZDGNBVHUNTER2"));
    let mut store = PasswordStore::default();
    store.add(entry, 1).unwrap();
    assert!(!format!("{store:?}").to_lowercase().contains("hunter2"));
    let totp = Totp::parse("GEZDGNBVGY3TQOJQ").unwrap();
    assert!(format!("{totp:?}").contains("redacted"));
}

#[test]
fn store_survives_json_and_missing_fields() {
    let mut store = PasswordStore::default();
    store.add(login("a.com", "u", "p"), 5).unwrap();
    let json = serde_json::to_string(&store).unwrap();
    let back: PasswordStore = serde_json::from_str(&json).unwrap();
    assert_eq!(back.logins, store.logins);
    let sparse: PasswordStore = serde_json::from_str(r#"{"logins":[{"site":"a.com"}]}"#).unwrap();
    assert_eq!(sparse.logins[0].username, "");
}
