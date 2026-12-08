use std::io::{Read, Write};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use ariad_protocol::{
    Address, Body, DeviceId, Frame, FrameError, JobRef, Message, MessageId, OrgId,
    PROTOCOL_VERSION, Sealed, Timestamp,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use crate::key::{ContentKey, Keyring};

/// First byte of every envelope.
pub const ENVELOPE_VERSION: u8 = 2;
/// AES-GCM nonce length in bytes.
pub const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
/// Upper bound on a message's JSON. Larger plaintext is refused when sealing
/// and treated as garbage when opening, so a small envelope cannot inflate
/// into an unbounded allocation.
pub const MAX_PLAINTEXT: usize = 32 * 1024 * 1024;

/// The clear fields of a frame about to be sealed. The kind comes from the
/// message and the key version from the keyring.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub id: MessageId,
    pub ts: Timestamp,
    pub org: OrgId,
    pub from_device: Option<DeviceId>,
    pub to: Address,
    pub job: Option<JobRef>,
}

#[derive(Debug, thiserror::Error)]
pub enum SealError {
    #[error("message JSON is larger than {MAX_PLAINTEXT} bytes")]
    TooLarge,
    #[error("a header field is longer than 65535 bytes")]
    FieldTooLong,
    #[error(transparent)]
    Frame(#[from] FrameError),
}

/// Why a frame did not open. Receivers drop the frame whatever the reason and
/// tell the sender nothing; the variants exist for local logs and tests.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    #[error("frame body is not sealed")]
    NotSealed,
    #[error("no content key for version {0}")]
    UnknownKeyVersion(u32),
    #[error("envelope is malformed")]
    Malformed,
    #[error("envelope does not authenticate")]
    Decrypt,
    #[error("plaintext is not a valid message")]
    Plaintext,
    #[error(transparent)]
    Frame(#[from] FrameError),
}

/// The additional authenticated data of a sealed frame, or `None` if the
/// body is not sealed or a string field is longer than 65535 bytes.
///
/// Integers are big-endian; `str(s)` is `u16(len) || utf8`; an optional field
/// is `0x00` when absent and `0x01 || value` when present:
///
/// ```text
/// aad = u8(v = 2) || str(id) || i64(ts) || str(org) || opt(str(from_device))
///    || to || opt(str(job.job) || opt(u32(job.turn))) || str(kind) || u32(key_version)
/// to  = 0x00 || str(id)   device
///     | 0x01 || str(id)   runner
///     | 0x02              org
///     | 0x03              service
/// ```
pub fn aad(frame: &Frame) -> Option<Vec<u8>> {
    let Body::Sealed(sealed) = &frame.body else {
        return None;
    };
    let mut out = Vec::with_capacity(128);
    out.push(PROTOCOL_VERSION);
    put_str(&mut out, &frame.id)?;
    out.extend_from_slice(&frame.ts.to_be_bytes());
    put_str(&mut out, &frame.org)?;
    match &frame.from_device {
        None => out.push(0),
        Some(d) => {
            out.push(1);
            put_str(&mut out, d)?;
        }
    }
    match &frame.to {
        Address::Device(d) => {
            out.push(0);
            put_str(&mut out, d)?;
        }
        Address::Runner(d) => {
            out.push(1);
            put_str(&mut out, d)?;
        }
        Address::Org => out.push(2),
        Address::Service => out.push(3),
    }
    match &frame.job {
        None => out.push(0),
        Some(j) => {
            out.push(1);
            put_str(&mut out, &j.job)?;
            match j.turn {
                None => out.push(0),
                Some(t) => {
                    out.push(1);
                    out.extend_from_slice(&t.to_be_bytes());
                }
            }
        }
    }
    put_str(&mut out, frame.kind().as_str())?;
    out.extend_from_slice(&sealed.key_version.to_be_bytes());
    Some(out)
}

fn put_str(out: &mut Vec<u8>, s: &str) -> Option<()> {
    let len = u16::try_from(s.len()).ok()?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(s.as_bytes());
    Some(())
}

/// Seals `msg` with the keyring's current key and returns the frame, ready to
/// send.
pub fn seal(keyring: &Keyring, header: Header, msg: &Message) -> Result<Frame, SealError> {
    let mut nonce = [0u8; NONCE_LEN];
    rand::fill(&mut nonce[..]);
    let (version, key) = keyring.current();
    seal_with_nonce(key, version, header, msg, nonce)
}

/// [`seal`] with a caller-chosen key and nonce. A nonce must never repeat
/// under the same key: only test vectors call this directly.
pub fn seal_with_nonce(
    key: &ContentKey,
    key_version: u32,
    header: Header,
    msg: &Message,
    nonce: [u8; NONCE_LEN],
) -> Result<Frame, SealError> {
    let mut frame = Frame {
        id: header.id,
        ts: header.ts,
        org: header.org,
        from_device: header.from_device,
        to: header.to,
        job: header.job,
        body: Body::Sealed(Sealed {
            kind: msg.kind(),
            key_version,
            envelope: String::new(),
        }),
    };
    frame.validate()?;
    frame.check_message(msg)?;
    let aad = aad(&frame).ok_or(SealError::FieldTooLong)?;
    let json = serde_json::to_vec(msg).expect("messages serialize");
    if json.len() > MAX_PLAINTEXT {
        return Err(SealError::TooLarge);
    }
    let ct = cipher(key)
        .encrypt(
            &Nonce::from(nonce),
            Payload {
                msg: &gzip(&json),
                aad: &aad,
            },
        )
        .expect("AES-GCM encrypts any input below its length limit");
    let mut env = Vec::with_capacity(1 + NONCE_LEN + ct.len());
    env.push(ENVELOPE_VERSION);
    env.extend_from_slice(&nonce);
    env.extend_from_slice(&ct);
    if let Body::Sealed(s) = &mut frame.body {
        s.envelope = STANDARD.encode(env);
    }
    Ok(frame)
}

/// Opens a sealed frame with the key its `key_version` names and checks that
/// the message belongs in the frame. This does not check for replays: pass
/// the frame's id and timestamp to a [`crate::ReplayGuard`] next.
pub fn open(keyring: &Keyring, frame: &Frame) -> Result<Message, OpenError> {
    let Body::Sealed(sealed) = &frame.body else {
        return Err(OpenError::NotSealed);
    };
    let key = keyring
        .get(sealed.key_version)
        .ok_or(OpenError::UnknownKeyVersion(sealed.key_version))?;
    let env = STANDARD
        .decode(&sealed.envelope)
        .map_err(|_| OpenError::Malformed)?;
    if env.len() < 1 + NONCE_LEN + TAG_LEN || env[0] != ENVELOPE_VERSION {
        return Err(OpenError::Malformed);
    }
    let (nonce, ct) = env[1..].split_at(NONCE_LEN);
    let nonce: [u8; NONCE_LEN] = nonce.try_into().expect("split at NONCE_LEN");
    let aad = aad(frame).ok_or(OpenError::Malformed)?;
    let compressed = cipher(key)
        .decrypt(&Nonce::from(nonce), Payload { msg: ct, aad: &aad })
        .map_err(|_| OpenError::Decrypt)?;
    let json = gunzip(&compressed).ok_or(OpenError::Plaintext)?;
    let msg: Message = serde_json::from_slice(&json).map_err(|_| OpenError::Plaintext)?;
    frame.check_message(&msg)?;
    Ok(msg)
}

fn cipher(key: &ContentKey) -> Aes256Gcm {
    Aes256Gcm::new(key.as_bytes().into())
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).expect("write to Vec");
    enc.finish().expect("finish to Vec")
}

fn gunzip(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    GzDecoder::new(data)
        .take(MAX_PLAINTEXT as u64 + 1)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() <= MAX_PLAINTEXT).then_some(out)
}

#[cfg(test)]
mod tests {
    use ariad_protocol::{Cancel, Reply};

    use super::*;

    fn ring() -> Keyring {
        Keyring::new(1, ContentKey::generate())
    }

    fn reply(text: String) -> (Header, Message) {
        let header = Header {
            id: "00112233445566778899aabbccddeeff".into(),
            ts: 1_767_225_600,
            org: "org_1".into(),
            from_device: Some("dev_phone".into()),
            to: Address::Runner("dev_laptop".into()),
            job: Some(JobRef {
                job: "job_1".into(),
                turn: Some(2),
            }),
        };
        let msg = Message::Reply(Reply {
            job: "job_1".into(),
            turn: 2,
            text,
        });
        (header, msg)
    }

    #[test]
    fn round_trip_large_message() {
        let ring = ring();
        let big: String = (0..200_000)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let (header, msg) = reply(big + " ✓");
        let frame = seal(&ring, header, &msg).unwrap();
        assert_eq!(open(&ring, &frame).unwrap(), msg);
        let wire = serde_json::to_string(&frame).unwrap();
        let back: Frame = serde_json::from_str(&wire).unwrap();
        assert_eq!(open(&ring, &back).unwrap(), msg);
    }

    #[test]
    fn nonces_differ() {
        let ring = ring();
        let (header, msg) = reply("hi".into());
        let a = seal(&ring, header.clone(), &msg).unwrap();
        let b = seal(&ring, header, &msg).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn seal_refuses_message_that_does_not_match_header() {
        let ring = ring();
        let (header, _) = reply("hi".into());
        let cancel = Message::Cancel(Cancel {
            job: "job_1".into(),
        });
        assert!(matches!(
            seal(&ring, header, &cancel),
            Err(SealError::Frame(_))
        ));
    }

    #[test]
    fn seal_refuses_overlong_field() {
        let ring = ring();
        let (mut header, msg) = reply("hi".into());
        header.org = "o".repeat(65_536);
        assert!(matches!(
            seal(&ring, header, &msg),
            Err(SealError::FieldTooLong)
        ));
    }

    #[test]
    fn unknown_key_version() {
        let (header, msg) = reply("hi".into());
        let frame = seal(&ring(), header, &msg).unwrap();
        let other = Keyring::new(2, ContentKey::generate());
        assert_eq!(open(&other, &frame), Err(OpenError::UnknownKeyVersion(1)));
    }

    #[test]
    fn gunzip_is_bounded() {
        let bomb = gzip(&vec![0u8; MAX_PLAINTEXT + 1]);
        assert!(bomb.len() < 64 * 1024);
        assert_eq!(gunzip(&bomb), None);
        assert_eq!(gunzip(&gzip(b"ok")).as_deref(), Some(&b"ok"[..]));
    }
}
