use std::collections::HashSet;

use ariad_crypto::{
    ContentKey, Header, KEY_LEN, Keyring, NONCE_LEN, Replay, ReplayGuard, aad, open,
    seal_with_nonce,
};
use ariad_protocol::{Body, Frame, Kind, Message};
use serde_json::{Value, json};

const ENVELOPE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../vectors/envelope-v2.json"
);
const PROTOCOL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../vectors/protocol-v2.json"
);

fn load(path: &str) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    serde_json::from_str(&text).expect("vectors are JSON")
}

fn key(hex_key: &str) -> ContentKey {
    let b: [u8; KEY_LEN] = hex::decode(hex_key).unwrap().try_into().unwrap();
    ContentKey::from_bytes(b)
}

fn keyring(v: &Value) -> Keyring {
    let keys = v["keys"].as_object().expect("keys is an object");
    let mut ring: Option<Keyring> = None;
    for (version, k) in keys {
        let version: u32 = version.parse().unwrap();
        let k = key(k.as_str().unwrap());
        match &mut ring {
            None => ring = Some(Keyring::new(version, k)),
            Some(r) => r.insert(version, k),
        }
    }
    ring.expect("at least one key")
}

fn name(e: &Value) -> &str {
    e["name"].as_str().expect("entry has a name")
}

fn frame(e: &Value) -> Frame {
    serde_json::from_value(e["frame"].clone())
        .unwrap_or_else(|err| panic!("{}: frame does not parse: {err}", name(e)))
}

fn header(f: &Frame) -> Header {
    Header {
        id: f.id.clone(),
        ts: f.ts,
        org: f.org.clone(),
        from_device: f.from_device.clone(),
        to: f.to.clone(),
        job: f.job.clone(),
    }
}

#[test]
fn sealed_vectors_open() {
    let v = load(ENVELOPE);
    let ring = keyring(&v);
    assert_eq!(ring.current().0, v["current_key_version"]);
    let mut kinds = HashSet::new();
    let mut versions = HashSet::new();
    for e in v["sealed"].as_array().unwrap() {
        let n = name(e);
        let f = frame(e);
        let Body::Sealed(s) = &f.body else {
            panic!("{n}: not sealed")
        };
        assert_eq!(
            hex::encode(aad(&f).unwrap()),
            e["aad"].as_str().unwrap(),
            "{n}: aad"
        );
        let msg: Message = serde_json::from_value(e["message"].clone()).unwrap();
        assert_eq!(
            open(&ring, &f).unwrap_or_else(|err| panic!("{n}: {err}")),
            msg
        );
        kinds.insert(f.kind());
        versions.insert(s.key_version);
    }
    for k in Kind::ALL.into_iter().filter(|k| k.sealed().is_some()) {
        assert!(kinds.contains(&k), "no sealed vector for kind {k}");
    }
    assert!(
        versions.len() > 1,
        "vectors must cover an older key version"
    );
}

#[test]
fn rust_sealed_vectors_are_reproducible() {
    let v = load(ENVELOPE);
    let ring = keyring(&v);
    for e in v["sealed"].as_array().unwrap() {
        if e["source"] != "rust" {
            continue;
        }
        let n = name(e);
        let f = frame(e);
        let Body::Sealed(s) = &f.body else {
            panic!("{n}: not sealed")
        };
        let nonce: [u8; NONCE_LEN] = hex::decode(e["nonce"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        let msg: Message = serde_json::from_value(e["message"].clone()).unwrap();
        let k = ring.get(s.key_version).unwrap();
        let sealed = seal_with_nonce(k, s.key_version, header(&f), &msg, nonce).unwrap();
        assert_eq!(serde_json::to_value(&sealed).unwrap(), e["frame"], "{n}");
    }
}

#[test]
fn tampered_vectors_do_not_open() {
    let v = load(ENVELOPE);
    let ring = keyring(&v);
    for e in v["tampered"].as_array().unwrap() {
        let f = frame(e);
        assert!(open(&ring, &f).is_err(), "{}: opened", name(e));
    }
}

#[test]
fn replay_steps() {
    let v = load(ENVELOPE);
    let r = &v["replay"];
    let mut g = ReplayGuard::new(
        r["max_age"].as_i64().unwrap(),
        r["max_skew"].as_i64().unwrap(),
    );
    for (i, s) in r["steps"].as_array().unwrap().iter().enumerate() {
        let got = g.check(
            s["id"].as_str().unwrap(),
            s["ts"].as_i64().unwrap(),
            s["now"].as_i64().unwrap(),
        );
        let want = match s["result"].as_str().unwrap() {
            "ok" => Ok(()),
            "repeat" => Err(Replay::Repeat),
            "stale" => Err(Replay::Stale),
            "future" => Err(Replay::Future),
            other => panic!("unknown result {other}"),
        };
        assert_eq!(got, want, "replay step {i}");
    }
}

/// Regenerates `vectors/envelope-v2.json` from the sealed frames in
/// `vectors/protocol-v2.json`, keeping entries sealed by other
/// implementations: `REGEN_VECTORS=1 cargo test -p ariad-crypto --test vectors -- --ignored`.
#[test]
#[ignore]
fn gen_vectors() {
    if std::env::var("REGEN_VECTORS").is_err() {
        return;
    }
    // Throwaway keys, never used in production.
    let k1: [u8; KEY_LEN] = std::array::from_fn(|i| i as u8);
    let k3: [u8; KEY_LEN] = std::array::from_fn(|i| (0x20 + i) as u8);
    let wrong = [0xffu8; KEY_LEN];
    let keys = json!({ "1": hex::encode(k1), "3": hex::encode(k3) });
    let ring = keyring(&json!({ "keys": keys }));

    let protocol = load(PROTOCOL);
    let mut sealed = Vec::new();
    for (i, e) in protocol["frames"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e.get("message").is_some())
        .enumerate()
    {
        let f = frame(e);
        let Body::Sealed(s) = &f.body else {
            panic!("{}: not sealed", name(e))
        };
        let msg: Message = serde_json::from_value(e["message"].clone()).unwrap();
        let nonce: [u8; NONCE_LEN] = std::array::from_fn(|j| (i * 16 + j) as u8);
        let k = ring.get(s.key_version).expect("vector key version in ring");
        let out = seal_with_nonce(k, s.key_version, header(&f), &msg, nonce).unwrap();
        sealed.push(json!({
            "name": name(e),
            "source": "rust",
            "nonce": hex::encode(nonce),
            "aad": hex::encode(aad(&out).unwrap()),
            "message": e["message"],
            "frame": out,
        }));
    }

    let run = sealed[0]["frame"].clone();
    let status_org = sealed
        .iter()
        .find(|e| e["frame"]["kind"] == "status" && e["frame"]["to"] == "org")
        .expect("a status to org")["frame"]
        .clone();
    let with = |base: &Value, f: &dyn Fn(&mut Value)| {
        let mut x = base.clone();
        f(&mut x);
        x
    };
    let flip = |base: &Value, at: usize| {
        with(base, &|x| {
            let b64 = base64_decode(x["body"].as_str().unwrap());
            let mut b = b64;
            let at = if at == usize::MAX { b.len() - 1 } else { at };
            b[at] ^= 1;
            x["body"] = base64_encode(&b).into();
        })
    };
    let mut tampered = vec![
        (
            "id changed",
            with(&run, &|x| {
                x["id"] = "ffffffffffffffffffffffffffffffff".into()
            }),
        ),
        (
            "ts changed",
            with(&run, &|x| x["ts"] = (x["ts"].as_i64().unwrap() + 1).into()),
        ),
        (
            "org changed",
            with(&run, &|x| x["org"] = "org_other".into()),
        ),
        (
            "from_device changed",
            with(&run, &|x| x["from_device"] = "dev_phone2".into()),
        ),
        (
            "to changed",
            with(&run, &|x| x["to"] = json!({ "runner": "dev_buildbox" })),
        ),
        (
            "job changed",
            with(&run, &|x| x["job"]["job"] = "job_99".into()),
        ),
        ("turn changed", with(&run, &|x| x["job"]["turn"] = 7.into())),
        (
            "kind relabeled",
            with(&run, &|x| x["kind"] = "reply".into()),
        ),
        (
            "key_version relabeled",
            with(&run, &|x| x["key_version"] = 1.into()),
        ),
        (
            "unknown key_version",
            with(&run, &|x| x["key_version"] = 2.into()),
        ),
        (
            "broadcast narrowed to one device",
            with(&status_org, &|x| {
                x["to"] = json!({ "device": "dev_phone1" })
            }),
        ),
        ("envelope version byte", flip(&run, 0)),
        ("nonce", flip(&run, 1)),
        ("ciphertext", flip(&run, 1 + NONCE_LEN)),
        ("tag", flip(&run, usize::MAX)),
        (
            "truncated",
            with(&run, &|x| {
                let b = base64_decode(x["body"].as_str().unwrap());
                x["body"] = base64_encode(&b[..1 + NONCE_LEN + 15]).into();
            }),
        ),
        ("not base64", with(&run, &|x| x["body"] = "%%%".into())),
    ];
    {
        let f: Frame = serde_json::from_value(run.clone()).unwrap();
        let msg: Message = serde_json::from_value(sealed[0]["message"].clone()).unwrap();
        let out = seal_with_nonce(
            &ContentKey::from_bytes(wrong),
            3,
            header(&f),
            &msg,
            [9; NONCE_LEN],
        )
        .unwrap();
        tampered.push(("wrong key", serde_json::to_value(out).unwrap()));
    }
    let tampered: Vec<Value> = tampered
        .into_iter()
        .map(|(n, f)| json!({ "name": n, "frame": f }))
        .collect();

    let old = std::fs::read_to_string(ENVELOPE)
        .ok()
        .map(|t| serde_json::from_str::<Value>(&t).unwrap());
    if let Some(old) = &old {
        for e in old["sealed"].as_array().into_iter().flatten() {
            if e["source"] != "rust" {
                sealed.push(e.clone());
            }
        }
    }

    let replay = json!({
        "max_age": 600,
        "max_skew": 60,
        "steps": [
            { "id": "a", "ts": 1000, "now": 1000, "result": "ok" },
            { "id": "a", "ts": 1000, "now": 1000, "result": "repeat" },
            { "id": "b", "ts": 399, "now": 1000, "result": "stale" },
            { "id": "b", "ts": 400, "now": 1000, "result": "ok" },
            { "id": "c", "ts": 1061, "now": 1000, "result": "future" },
            { "id": "c", "ts": 1060, "now": 1000, "result": "ok" },
            { "id": "a", "ts": 1000, "now": 1599, "result": "repeat" },
            { "id": "b", "ts": 400, "now": 1599, "result": "stale" },
            { "id": "a", "ts": 1000, "now": 1700, "result": "stale" },
            { "id": "d", "ts": 1500, "now": 1500, "result": "ok" },
            { "id": "d", "ts": 1500, "now": 2000, "result": "repeat" }
        ]
    });

    let doc = json!({
        "description": "Ariad protocol v2 envelope vectors. Throwaway keys, never used in production.",
        "keys": keys,
        "current_key_version": 3,
        "sealed": sealed,
        "tampered": tampered,
        "replay": replay,
    });
    std::fs::write(ENVELOPE, serde_json::to_string_pretty(&doc).unwrap() + "\n").unwrap();
}

fn base64_decode(s: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

fn base64_encode(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(b)
}
