use opensearch_docs::packs::{
    fingerprint, generate_signing_key, read_verified, write_signed, Manifest, Pack, PackDoc,
};
use opensearch_docs::DocsError;

fn sample() -> Pack {
    Pack {
        manifest: Manifest {
            id: "tides".into(),
            name: "Tides".into(),
            topic: "oceanography".into(),
            version: "1.0".into(),
            author: "Ada".into(),
            description: "Tide tables".into(),
            created: 1_790_000_000,
            license: "CC-BY-4.0".into(),
        },
        docs: vec![PackDoc {
            url: "https://example.com/tides".into(),
            title: "Tides".into(),
            headings: vec!["Spring tides".into()],
            text: "The moon pulls the sea. ".repeat(500),
        }],
    }
}

#[test]
fn signed_pack_round_trips_and_is_compressed() {
    let key = generate_signing_key();
    let bytes = write_signed(&sample(), &key).unwrap();
    assert!(bytes.len() < 2000, "{}", bytes.len());
    let verified = read_verified(&bytes).unwrap();
    assert_eq!(verified.pack.manifest.name, "Tides");
    assert_eq!(verified.pack.docs[0].text, sample().docs[0].text);
    assert_eq!(verified.signer_public_key, key.public_key());
    assert_eq!(verified.fingerprint, fingerprint(&key.public_key()));
}

#[test]
fn fingerprint_is_grouped_hex() {
    let print = fingerprint(&[7; 32]);
    let groups: Vec<&str> = print.split(' ').collect();
    assert_eq!(groups.len(), 8, "{print}");
    assert!(groups
        .iter()
        .all(|g| g.len() == 4 && g.chars().all(|c| c.is_ascii_hexdigit())));
    assert_ne!(print, fingerprint(&[8; 32]));
}

#[test]
fn every_flipped_byte_is_rejected() {
    let bytes = write_signed(&sample(), &generate_signing_key()).unwrap();
    for i in 0..bytes.len() {
        let mut tampered = bytes.clone();
        tampered[i] ^= 0x01;
        assert!(read_verified(&tampered).is_err(), "byte {i} accepted");
    }
}

#[test]
fn truncated_extended_and_foreign_input_is_rejected() {
    let bytes = write_signed(&sample(), &generate_signing_key()).unwrap();
    for len in [0, 3, 10, 56, bytes.len() - 1] {
        assert!(read_verified(&bytes[..len]).is_err());
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(read_verified(&longer).is_err());
    assert!(read_verified(b"PK\x03\x04 definitely a zip file, not a pack at all, padded out to length........................................").is_err());
}

#[test]
fn swapping_in_another_key_is_a_signature_error() {
    let bytes = write_signed(&sample(), &generate_signing_key()).unwrap();
    let mut swapped = bytes.clone();
    swapped[24..56].copy_from_slice(&generate_signing_key().public_key());
    assert!(matches!(read_verified(&swapped), Err(DocsError::Signature)));
}

#[test]
fn key_persists_but_does_not_print() {
    let key = generate_signing_key();
    let json = serde_json::to_string(&key).unwrap();
    let back: opensearch_docs::packs::PackKey = serde_json::from_str(&json).unwrap();
    assert_eq!(back.public_key(), key.public_key());
    assert_eq!(format!("{key:?}"), "PackKey(..)");
}
