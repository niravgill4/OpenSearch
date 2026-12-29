use opensearch_identity::recovery::*;
use opensearch_identity::sealed::*;
use opensearch_identity::{Error, Secret};

const FAST: SealParams = SealParams {
    m_cost_kib: 64,
    t_cost: 1,
    p_cost: 1,
};
const SECRET: &[u8] = b"an example 32 byte vault secret!";

#[test]
fn printable_key_round_trip_and_forgiving_input() {
    let key = RecoveryKey::generate();
    let code = key.to_printable();
    let text = code.expose();
    assert_eq!(text.len(), 60 + 11);
    assert!(text.split('-').all(|group| group.len() == 5));
    let kit = RecoveryKit::seal(SECRET, &key).unwrap();

    let sloppy = text
        .to_lowercase()
        .replace('-', " ")
        .replace('0', "o")
        .replace('1', "l");
    let again = RecoveryKey::parse(&sloppy).unwrap();
    assert_eq!(kit.open(&again).unwrap().expose(), SECRET);
    assert_eq!(format!("{key:?}"), "RecoveryKey([redacted])");
}

#[test]
fn every_single_character_typo_is_detected() {
    let code = RecoveryKey::generate().to_printable();
    let chars: Vec<char> = code.expose().chars().collect();
    for i in (0..chars.len()).filter(|i| chars[*i] != '-') {
        for wrong in "0123456789ABCDEFGHJKMNPQRSTVWXYZU".chars() {
            if wrong != chars[i] {
                let mut typo = chars.clone();
                typo[i] = wrong;
                let typo: String = typo.into_iter().collect();
                assert!(
                    RecoveryKey::parse(&typo).is_err(),
                    "position {i} as {wrong}"
                );
            }
        }
    }
    assert!(RecoveryKey::parse("").is_err());
    assert!(RecoveryKey::parse(&"A".repeat(10_000)).is_err());
}

#[test]
fn kit_rejects_wrong_key_and_tampering() {
    let key = RecoveryKey::generate();
    let kit = RecoveryKit::seal(SECRET, &key).unwrap();
    let denied = Error::Authentication("recovery kit");
    assert_eq!(kit.open(&RecoveryKey::generate()).unwrap_err(), denied);
    let mut bad = kit.clone();
    *bad.sealed.last_mut().unwrap() ^= 1;
    assert_eq!(bad.open(&key).unwrap_err(), denied);
    assert!(RecoveryKit::default().open(&key).is_err());
    assert!(RecoveryKit::seal(b"", &key).is_err());
    assert!(RecoveryKit::seal(&[0; 2000], &key).is_err());
}

#[test]
fn any_threshold_of_shares_restores_the_secret() {
    let shares = split(SECRET, 3, 5).unwrap();
    let text: Vec<&str> = shares.iter().map(Secret::expose).collect();
    for a in 0..5 {
        for b in a + 1..5 {
            for c in b + 1..5 {
                let restored = combine(&[text[c], text[a], text[b]]).unwrap();
                assert_eq!(restored.expose(), SECRET);
            }
        }
    }
    assert_eq!(combine(&text).unwrap().expose(), SECRET);
    let info = share_info(text[4]).unwrap();
    assert_eq!((info.threshold, info.index), (3, 5));
}

#[test]
fn share_mistakes_give_clear_errors() {
    let shares = split(SECRET, 2, 3).unwrap();
    let other = split(SECRET, 2, 3).unwrap();
    let (a, b) = (shares[0].expose(), shares[1].expose());
    assert_eq!(
        combine(&[a, other[1].expose()]).unwrap_err(),
        Error::MixedShares
    );
    assert_eq!(combine(&[a, a]).unwrap_err(), Error::DuplicateShare);
    assert_eq!(
        combine(&[a]).unwrap_err(),
        Error::NotEnoughShares { need: 2, have: 1 }
    );
    assert!(combine(&[]).is_err());
    let wrong = if &b[10..11] == "Z" { "Y" } else { "Z" };
    let typo = format!("{}{wrong}{}", &b[..10], &b[11..]);
    assert_eq!(
        combine(&[a, &typo]).unwrap_err(),
        Error::BadShare { position: 2 }
    );
    // A recovery key is not a share and a share is not a recovery key.
    let key = RecoveryKey::generate().to_printable();
    assert!(share_info(key.expose()).is_err());
    assert!(RecoveryKey::parse(a).is_err());
    for (k, n) in [(0, 3), (1, 3), (4, 3)] {
        assert!(split(SECRET, k, n).is_err());
    }
}

#[test]
fn sheet_escapes_everything() {
    let code = Secret::new("<b>&\"");
    let html = printable_sheet("<script>x</script>", "a & b", &[("\"><img>", &code)]);
    assert!(!html.contains("<script>") && !html.contains("<img>") && !html.contains("<b>"));
    assert!(html.contains("a &amp; b") && html.contains("default-src 'none'"));
}

#[test]
fn passphrase_sealing() {
    let sealed = seal_with_params(SECRET, "correct horse", FAST).unwrap();
    assert_eq!(
        open_with_passphrase(&sealed, "correct horse")
            .unwrap()
            .expose(),
        SECRET
    );
    let empty = seal_with_params(b"", "p", FAST).unwrap();
    assert!(open_with_passphrase(&empty, "p")
        .unwrap()
        .expose()
        .is_empty());
    assert_eq!(
        open_with_passphrase(&sealed, "wrong").unwrap_err(),
        Error::Authentication("sealed data")
    );
    assert!(seal_with_params(SECRET, "", FAST).is_err());
}

#[test]
fn default_parameters_work() {
    let sealed = seal_with_passphrase(b"x", "p").unwrap();
    assert_eq!(&sealed[..9], b"OSSEALED\x01");
    assert_eq!(&sealed[9..13], (64u32 * 1024).to_le_bytes());
    assert_eq!(open_with_passphrase(&sealed, "p").unwrap().expose(), b"x");
}

#[test]
fn every_altered_byte_and_truncation_fails() {
    let sealed = seal_with_params(b"data", "p", FAST).unwrap();
    for i in 0..sealed.len() {
        let mut bad = sealed.clone();
        bad[i] ^= 1;
        assert!(open_with_passphrase(&bad, "p").is_err(), "byte {i}");
        assert!(
            open_with_passphrase(&sealed[..i], "p").is_err(),
            "cut at {i}"
        );
    }
}

#[test]
fn hostile_parameters_are_refused_before_allocating() {
    let sealed = seal_with_params(b"data", "p", FAST).unwrap();
    for offset in [9, 13, 17] {
        for value in [0u32, u32::MAX] {
            let mut bad = sealed.clone();
            bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert_eq!(
                open_with_passphrase(&bad, "p").unwrap_err(),
                Error::Invalid("key derivation parameters")
            );
        }
    }
}
