use std::collections::HashSet;

use ariad_protocol::{Frame, Kind, Message};
use serde_json::Value;

fn vectors() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vectors/protocol-v2.json"
    );
    let text = std::fs::read_to_string(path).expect("read vectors/protocol-v2.json");
    serde_json::from_str(&text).expect("vectors are JSON")
}

fn entries<'a>(v: &'a Value, key: &str) -> &'a Vec<Value> {
    v[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array"))
}

fn name(e: &Value) -> &str {
    e["name"].as_str().expect("entry has a name")
}

#[test]
fn frames_round_trip() {
    let v = vectors();
    let mut kinds = HashSet::new();
    for e in entries(&v, "frames") {
        let n = name(e);
        let frame: Frame = serde_json::from_value(e["frame"].clone())
            .unwrap_or_else(|err| panic!("{n}: frame does not parse: {err}"));
        assert_eq!(
            serde_json::to_value(&frame).unwrap(),
            e["frame"],
            "{n}: frame round trip"
        );
        kinds.insert(frame.kind());

        if let Some(m) = e.get("message") {
            let msg: Message = serde_json::from_value(m.clone())
                .unwrap_or_else(|err| panic!("{n}: message does not parse: {err}"));
            assert_eq!(
                &serde_json::to_value(&msg).unwrap(),
                m,
                "{n}: message round trip"
            );
            frame
                .check_message(&msg)
                .unwrap_or_else(|err| panic!("{n}: {err}"));
        } else {
            assert!(
                frame.kind().sealed().is_none(),
                "{n}: sealed frame without its message"
            );
        }
    }
    for k in Kind::ALL {
        assert!(kinds.contains(&k), "no vector for kind {k}");
    }
}

#[test]
fn invalid_frames_are_rejected() {
    let v = vectors();
    for e in entries(&v, "invalid_frames") {
        let r = serde_json::from_value::<Frame>(e["frame"].clone());
        assert!(r.is_err(), "{}: parsed but should not", name(e));
    }
}

#[test]
fn invalid_messages_are_rejected() {
    let v = vectors();
    for e in entries(&v, "invalid_messages") {
        let r = serde_json::from_value::<Message>(e["message"].clone());
        assert!(r.is_err(), "{}: parsed but should not", name(e));
    }
}

#[test]
fn mismatched_messages_fail_check() {
    let v = vectors();
    for e in entries(&v, "mismatched_messages") {
        let n = name(e);
        let frame: Frame = serde_json::from_value(e["frame"].clone()).unwrap();
        let msg: Message = serde_json::from_value(e["message"].clone()).unwrap();
        assert!(
            frame.check_message(&msg).is_err(),
            "{n}: check passed but should not"
        );
    }
}
