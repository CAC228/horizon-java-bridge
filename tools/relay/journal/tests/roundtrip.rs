use relay_journal::{Journal, MAX_BYTES, MAX_RECORDS};
use serde_json::{Value, json};

fn record(rows: Value) -> Value {
    json!({"class":"example/Graph","tag":{"links":[9,rows]}})
}

#[test]
fn populated_graph_survives_reload_and_preserves_a_second_owner() {
    let links: Vec<_> = (0..256)
        .map(|i| {
            json!([10,{
                "from":[4,-7_500_000_000_i64+i],"to":[4,i64::MAX-i],
                "port":[8,format!("port-{i}")],"state":[1,-1]
            }])
        })
        .collect();
    let graph = record(json!(links));
    let other = json!({"class":"different/Owner","tag":{"count":[3,9],"gain":[5,1.25],"max":[6,2.0],"pair":[2,56]}});
    let mut store = Journal::default();
    assert!(store.apply(vec![("second".into(), other.clone())]).unwrap());
    assert!(
        store
            .apply(vec![("network".into(), graph.clone())])
            .unwrap()
    );
    let mut disk = vec![];
    assert!(
        store
            .flush(|raw| {
                disk = raw.to_vec();
                Ok(disk.clone())
            })
            .unwrap()
    );
    let mut restored = Journal::read(&disk).unwrap();
    assert_eq!(restored.get("network"), Some(&graph));
    assert_eq!(restored.get("second"), Some(&other));
    assert!(!restored.apply(vec![("network".into(), graph)]).unwrap());
    assert!(
        !restored
            .flush(|_| panic!("clean journal wrote data"))
            .unwrap()
    );
}

#[test]
fn bad_writes_stay_pending_and_can_be_retried() {
    let mut store = Journal::default();
    store.apply(vec![("k".into(), record(json!([])))]).unwrap();
    let expected = store.bytes().unwrap();
    assert!(store.flush(|_| Err("disk full".into())).is_err());
    assert!(store.pending());
    assert!(store.flush(|raw| Ok(raw[1..].to_vec())).is_err());
    assert!(store.pending());
    assert!(store.flush(|raw| Ok(raw.to_vec())).unwrap());
    assert!(!store.pending());
    assert_eq!(store.bytes().unwrap(), expected);
}

#[test]
fn rejected_changes_never_partially_commit() {
    let mut store = Journal::default();
    let base = record(json!([]));
    store.apply(vec![("k".into(), base.clone())]).unwrap();
    store.flush(|raw| Ok(raw.to_vec())).unwrap();
    let before = store.bytes().unwrap();
    let mut nested = json!([8, "leaf"]);
    for _ in 0..17 {
        nested = json!([9, [nested]]);
    }
    for (key, value) in [
        ("k", json!({"class":"other/Owner","tag":{}})),
        ("new", base.clone()),
        ("", base.clone()),
        ("bad", record(json!([[1, 128]]))),
        ("bad", record(json!([[8, "a"], [3, 1]]))),
        ("bad", record(json!([[4, 1.25]]))),
        ("bad", record(json!([[12, []]]))),
        ("bad", record(json!([nested]))),
        ("bad", record(json!([[1]]))),
    ] {
        assert!(
            store
                .apply(vec![("new".into(), base.clone()), (key.into(), value)])
                .is_err()
        );
        assert_eq!(store.bytes().unwrap(), before);
        assert!(!store.pending());
    }
}

#[test]
fn reject_invalid_versions_truncation_and_oversized_input() {
    for raw in [
        json!({"version":2,"entries":{}}),
        json!({"version":1,"entries":[]}),
        json!({"version":1,"entries":{"broken":{"class":"x","tag":{"k":[3,2147483648_i64]}}}}),
    ] {
        assert!(Journal::read(&serde_json::to_vec(&raw).unwrap()).is_err());
    }
    assert!(Journal::read(b"{").is_err());
    assert!(Journal::read(&vec![b' '; MAX_BYTES + 1]).is_err());
    let mut store = Journal::default();
    store
        .apply(
            (0..MAX_RECORDS)
                .map(|i| (i.to_string(), record(json!([]))))
                .collect(),
        )
        .unwrap();
    assert!(
        store
            .apply(vec![("extra".into(), record(json!([])))])
            .is_err()
    );
    assert!(store.get("extra").is_none());
}
