use opensearch_identity::sync::*;
use proptest::prelude::*;
use serde_json::{json, Value};

fn state(device: &str, edits: &[(u8, u8, u8, u64)]) -> SyncState {
    let mut state = SyncState::new(device);
    for &(key, value, delete, now) in edits {
        let id = key.to_string();
        if delete == 0 {
            state.delete("k", &id, now);
        } else {
            state
                .put("k", &id, json!({ "v": value, "w": 1 }), now)
                .unwrap();
        }
    }
    state
}

fn merged(a: &SyncState, b: &SyncState) -> SyncState {
    let mut out = a.clone();
    out.merge(b);
    out
}

fn contents(state: &SyncState) -> Vec<Record> {
    state.records().cloned().collect()
}

/// Few keys, devices and instants, so that collisions are common.
fn any_state() -> impl Strategy<Value = SyncState> {
    let edits = prop::collection::vec((0u8..4, 0u8..3, 0u8..3, 0u64..5), 0..12);
    ("[ab]", edits).prop_map(|(device, edits)| state(&device, &edits))
}

proptest! {
    #[test]
    fn merge_is_commutative(a in any_state(), b in any_state()) {
        prop_assert_eq!(contents(&merged(&a, &b)), contents(&merged(&b, &a)));
    }

    #[test]
    fn merge_is_associative(a in any_state(), b in any_state(), c in any_state()) {
        let left = merged(&merged(&a, &b), &c);
        let right = merged(&a, &merged(&b, &c));
        prop_assert_eq!(contents(&left), contents(&right));
    }

    #[test]
    fn merge_is_idempotent(a in any_state(), b in any_state()) {
        let once = merged(&a, &b);
        let mut twice = once.clone();
        prop_assert_eq!(twice.merge(&b).applied, 0);
        prop_assert_eq!(&twice, &once);
        prop_assert_eq!(contents(&merged(&a, &a)), contents(&a));
    }

    #[test]
    fn an_edit_after_syncing_wins_whatever_the_clocks_say(
        first in 0u64..1_000_000, second in 0u64..1_000_000
    ) {
        let mut a = SyncState::new("a");
        a.put("k", "1", json!("old"), first).unwrap();
        let mut b = SyncState::new("b");
        b.merge(&a);
        b.put("k", "1", json!("new"), second).unwrap();
        a.merge(&b);
        prop_assert_eq!(a.get("k", "1"), Some(&json!("new")));
    }

    #[test]
    fn hostile_state_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..200)) {
        let _ = SyncState::from_json(&bytes);
    }
}

#[test]
fn deletions_propagate_and_expire() {
    let mut a = SyncState::new("a");
    a.put("bookmark", "1", json!("x"), 1000).unwrap();
    let mut b = SyncState::new("b");
    b.merge(&a);
    assert!(
        b.delete("bookmark", "1", 500),
        "a slow clock can still delete"
    );
    assert!(!b.delete("bookmark", "1", 501));
    a.merge(&b);
    assert_eq!(a.get("bookmark", "1"), None);
    assert_eq!(a.live("bookmark").count(), 0);
    assert_eq!(a.records().count(), 1);
    assert_eq!(a.expire_tombstones(1000, TOMBSTONE_TTL_MS), 0);
    assert_eq!(
        a.expire_tombstones(TOMBSTONE_TTL_MS + 2000, TOMBSTONE_TTL_MS),
        1
    );
    assert_eq!(a.records().count(), 0);
}

#[test]
fn malformed_remote_records_are_rejected() {
    let far_future = json!({"records":{"k":{"1":{"kind":"k","id":"1","updated":{"wall_ms":u64::MAX}},
        "2":{"kind":"","id":"2"},
        "3":{"kind":"k","id":"3","device":"z","value":1}}}});
    let other = SyncState::from_json(far_future.to_string().as_bytes()).unwrap();
    let mut mine = SyncState::new("a");
    let report = mine.merge(&other);
    assert_eq!((report.applied, report.rejected), (1, 2));
    assert!(mine.put(&"k".repeat(300), "1", Value::Null, 1).is_err());
    let huge = json!("x".repeat(2 << 20));
    assert!(mine.put("k", "1", huge, 1).is_err());
}

#[test]
fn a_maximal_remote_stamp_does_not_block_local_edits() {
    let poisoned = json!({"records":{"k":{"1":{"kind":"k","id":"1","device":"z",
        "updated":{"wall_ms":99_999_999_999_999u64,"counter":u32::MAX},"value":1}}}});
    let other = SyncState::from_json(poisoned.to_string().as_bytes()).unwrap();
    let mut mine = SyncState::new("a");
    assert_eq!(mine.merge(&other).applied, 1);
    mine.put("k", "1", json!(2), 5).unwrap();
    mine.put("k", "2", json!(3), 6).unwrap();
    assert_eq!(mine.get("k", "1"), Some(&json!(2)));
    assert_eq!(mine.merge(&other).applied, 0);
}

#[test]
fn state_round_trips_and_hides_values() {
    let mut a = SyncState::default();
    a.put("login", "1", json!({"password": "hunter2"}), 1)
        .unwrap();
    assert!(!a.device.is_empty());
    let bytes = serde_json::to_vec(&a).unwrap();
    assert_eq!(SyncState::from_json(&bytes).unwrap(), a);
    assert!(!format!("{a:?}").contains("hunter2"));
}
