use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::control::{Ack, ErrorBody, Presence, SyncRequest, SyncResult, Upload};
use crate::message::Message;
use crate::{DeviceId, JobId, MessageId, OrgId, PROTOCOL_VERSION, Timestamp};

/// Every message kind, as it appears in a frame's `kind` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    // App -> runner, sealed.
    Run,
    Reply,
    Cancel,
    FetchResult,
    Sessions,
    Adopt,
    MoveSession,
    // Runner -> app, sealed.
    Status,
    Result,
    SessionList,
    Hello,
    // Runner -> runner, sealed.
    SessionBundle,
    // Gateway -> any, clear.
    Presence,
    Ack,
    Error,
    // Device <-> job & session service, clear.
    Sync,
    SyncResult,
    Upload,
}

impl Kind {
    pub const ALL: [Kind; 18] = [
        Kind::Run,
        Kind::Reply,
        Kind::Cancel,
        Kind::FetchResult,
        Kind::Sessions,
        Kind::Adopt,
        Kind::MoveSession,
        Kind::Status,
        Kind::Result,
        Kind::SessionList,
        Kind::Hello,
        Kind::SessionBundle,
        Kind::Presence,
        Kind::Ack,
        Kind::Error,
        Kind::Sync,
        Kind::SyncResult,
        Kind::Upload,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Run => "run",
            Kind::Reply => "reply",
            Kind::Cancel => "cancel",
            Kind::FetchResult => "fetch_result",
            Kind::Sessions => "sessions",
            Kind::Adopt => "adopt",
            Kind::MoveSession => "move_session",
            Kind::Status => "status",
            Kind::Result => "result",
            Kind::SessionList => "session_list",
            Kind::Hello => "hello",
            Kind::SessionBundle => "session_bundle",
            Kind::Presence => "presence",
            Kind::Ack => "ack",
            Kind::Error => "error",
            Kind::Sync => "sync",
            Kind::SyncResult => "sync_result",
            Kind::Upload => "upload",
        }
    }

    /// The sealed kind, if frames of this kind carry an encrypted body.
    pub fn sealed(self) -> Option<SealedKind> {
        Some(match self {
            Kind::Run => SealedKind::Run,
            Kind::Reply => SealedKind::Reply,
            Kind::Cancel => SealedKind::Cancel,
            Kind::FetchResult => SealedKind::FetchResult,
            Kind::Sessions => SealedKind::Sessions,
            Kind::Adopt => SealedKind::Adopt,
            Kind::MoveSession => SealedKind::MoveSession,
            Kind::Status => SealedKind::Status,
            Kind::Result => SealedKind::Result,
            Kind::SessionList => SealedKind::SessionList,
            Kind::Hello => SealedKind::Hello,
            Kind::SessionBundle => SealedKind::SessionBundle,
            _ => return None,
        })
    }

    /// Who may send frames of this kind. The frame itself only shows whether
    /// a device or the server sent it; the gateway knows which kind of device
    /// is on each connection and enforces the rest.
    pub fn sender(self) -> Sender {
        match self {
            Kind::Run
            | Kind::Reply
            | Kind::Cancel
            | Kind::FetchResult
            | Kind::Sessions
            | Kind::Adopt
            | Kind::MoveSession => Sender::App,
            Kind::Status
            | Kind::Result
            | Kind::SessionList
            | Kind::Hello
            | Kind::SessionBundle
            | Kind::Upload => Sender::Runner,
            Kind::Sync => Sender::Device,
            Kind::Presence | Kind::Error | Kind::SyncResult => Sender::Server,
            Kind::Ack => Sender::Any,
        }
    }

    /// Whether frames of this kind may be addressed to `to`.
    pub fn accepts(self, to: &Address) -> bool {
        use Address as A;
        match self {
            Kind::Run
            | Kind::Reply
            | Kind::Cancel
            | Kind::FetchResult
            | Kind::Sessions
            | Kind::Adopt
            | Kind::MoveSession
            | Kind::SessionBundle => matches!(to, A::Runner(_)),
            Kind::Status | Kind::Result | Kind::SessionList | Kind::Hello | Kind::Presence => {
                matches!(to, A::Device(_) | A::Org)
            }
            Kind::Error | Kind::SyncResult => matches!(to, A::Device(_) | A::Runner(_)),
            Kind::Sync | Kind::Upload => matches!(to, A::Service),
            Kind::Ack => true,
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Kinds whose frame body is a sealed envelope around a [`Message`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SealedKind {
    Run,
    Reply,
    Cancel,
    FetchResult,
    Sessions,
    Adopt,
    MoveSession,
    Status,
    Result,
    SessionList,
    Hello,
    SessionBundle,
}

impl From<SealedKind> for Kind {
    fn from(k: SealedKind) -> Kind {
        match k {
            SealedKind::Run => Kind::Run,
            SealedKind::Reply => Kind::Reply,
            SealedKind::Cancel => Kind::Cancel,
            SealedKind::FetchResult => Kind::FetchResult,
            SealedKind::Sessions => Kind::Sessions,
            SealedKind::Adopt => Kind::Adopt,
            SealedKind::MoveSession => Kind::MoveSession,
            SealedKind::Status => Kind::Status,
            SealedKind::Result => Kind::Result,
            SealedKind::SessionList => Kind::SessionList,
            SealedKind::Hello => Kind::Hello,
            SealedKind::SessionBundle => Kind::SessionBundle,
        }
    }
}

/// Who may send a kind of frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sender {
    /// A phone or web app device; `from_device` is set.
    App,
    /// A runner device; `from_device` is set.
    Runner,
    /// Any device; `from_device` is set.
    Device,
    /// The gateway or the job & session service; `from_device` is absent.
    Server,
    /// A device or the server.
    Any,
}

/// Where a frame goes.
///
/// On the wire: `{"device": "<id>"}`, `{"runner": "<id>"}`, `"org"` or
/// `"service"`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Address {
    /// One app device (phone or web).
    Device(DeviceId),
    /// One runner.
    Runner(DeviceId),
    /// Every app device of the frame's organization.
    Org,
    /// The job & session service, reached through the gateway.
    Service,
}

/// Job and turn a request belongs to, in clear so the job & session service
/// can store the turn before the gateway acks it. `job` + `turn` is the
/// turn's idempotency key.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JobRef {
    pub job: JobId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
}

/// Encrypted body of a frame. The plaintext is the JSON of a [`Message`]
/// whose kind equals `kind`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub kind: SealedKind,
    /// Version of the organization content key the envelope is sealed with.
    pub key_version: u32,
    /// The envelope, base64 as produced by the crypto core.
    pub envelope: String,
}

/// A frame body: sealed, or one of the clear control bodies.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Sealed(Sealed),
    Presence(Presence),
    Ack(Ack),
    Error(ErrorBody),
    Sync(SyncRequest),
    SyncResult(SyncResult),
    Upload(Upload),
}

impl Body {
    pub fn kind(&self) -> Kind {
        match self {
            Body::Sealed(s) => s.kind.into(),
            Body::Presence(_) => Kind::Presence,
            Body::Ack(_) => Kind::Ack,
            Body::Error(_) => Kind::Error,
            Body::Sync(_) => Kind::Sync,
            Body::SyncResult(_) => Kind::SyncResult,
            Body::Upload(_) => Kind::Upload,
        }
    }
}

/// The outer frame of every protocol v2 message.
///
/// Wire shape:
/// `{ v: 2, id, ts, org, from_device?, to, job?, kind, key_version?, body }`.
/// `key_version` is present exactly when the body is sealed. Deserializing
/// runs [`Frame::validate`], so a frame that parses is well formed; one built
/// in code should be validated before it is sent.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub id: MessageId,
    pub ts: Timestamp,
    pub org: OrgId,
    /// Sending device; absent on frames from the gateway or the job service.
    pub from_device: Option<DeviceId>,
    pub to: Address,
    /// Set on `run`, `reply` and `cancel`, absent on every other kind.
    pub job: Option<JobRef>,
    pub body: Body,
}

impl Frame {
    pub fn kind(&self) -> Kind {
        self.body.kind()
    }

    /// Checks the rules that tie the routing fields to the kind.
    pub fn validate(&self) -> Result<(), FrameError> {
        let kind = self.kind();
        let sender_ok = match kind.sender() {
            Sender::App | Sender::Runner | Sender::Device => self.from_device.is_some(),
            Sender::Server => self.from_device.is_none(),
            Sender::Any => true,
        };
        if !sender_ok {
            return Err(FrameError::Sender(kind));
        }
        if !kind.accepts(&self.to) {
            return Err(FrameError::Address(kind));
        }
        let job_ok = match (kind, &self.job) {
            (Kind::Run | Kind::Reply, Some(j)) => j.turn.is_some(),
            (Kind::Cancel, Some(j)) => j.turn.is_none(),
            (Kind::Run | Kind::Reply | Kind::Cancel, None) => false,
            (_, job) => job.is_none(),
        };
        if !job_ok {
            return Err(FrameError::JobRef(kind));
        }
        if let Body::SyncResult(r) = &self.body {
            for f in &r.frames {
                f.validate()?;
            }
        }
        Ok(())
    }

    /// Checks that an opened message belongs in this frame: same kind, and
    /// for `run`, `reply` and `cancel` the same job and turn as the clear
    /// `job` field. Receivers call this after opening the envelope and drop
    /// the frame if it fails.
    pub fn check_message(&self, msg: &Message) -> Result<(), FrameError> {
        let Body::Sealed(sealed) = &self.body else {
            return Err(FrameError::MessageMismatch);
        };
        if sealed.kind != msg.kind() {
            return Err(FrameError::MessageMismatch);
        }
        let expected = match msg {
            Message::Run(m) => Some(JobRef {
                job: m.job.clone(),
                turn: Some(m.turn),
            }),
            Message::Reply(m) => Some(JobRef {
                job: m.job.clone(),
                turn: Some(m.turn),
            }),
            Message::Cancel(m) => Some(JobRef {
                job: m.job.clone(),
                turn: None,
            }),
            _ => None,
        };
        if self.job != expected {
            return Err(FrameError::MessageMismatch);
        }
        Ok(())
    }
}

/// Why a frame is malformed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    /// `v` is not [`PROTOCOL_VERSION`].
    UnsupportedVersion(u64),
    /// The body's shape does not match the kind, or `key_version` is present
    /// on a clear kind or missing on a sealed one.
    Body(Kind, String),
    /// `from_device` is present or absent against the kind's sender.
    Sender(Kind),
    /// The kind may not be sent to this address.
    Address(Kind),
    /// `job` is missing, misshapen or not allowed on this kind.
    JobRef(Kind),
    /// An opened message does not match its frame.
    MessageMismatch,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::UnsupportedVersion(v) => write!(f, "unsupported protocol version {v}"),
            FrameError::Body(k, why) => write!(f, "bad body for {k}: {why}"),
            FrameError::Sender(k) => write!(f, "from_device not allowed or missing for {k}"),
            FrameError::Address(k) => write!(f, "{k} cannot be sent to this address"),
            FrameError::JobRef(k) => write!(f, "job field not allowed or missing for {k}"),
            FrameError::MessageMismatch => f.write_str("message does not match its frame"),
        }
    }
}

impl std::error::Error for FrameError {}

#[derive(Serialize)]
struct WireOut<'a> {
    v: u8,
    id: &'a str,
    ts: Timestamp,
    org: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    from_device: Option<&'a str>,
    to: &'a Address,
    #[serde(skip_serializing_if = "Option::is_none")]
    job: Option<&'a JobRef>,
    kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    key_version: Option<u32>,
    body: BodyOut<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum BodyOut<'a> {
    Sealed(&'a str),
    Presence(&'a Presence),
    Ack(&'a Ack),
    Error(&'a ErrorBody),
    Sync(&'a SyncRequest),
    SyncResult(&'a SyncResult),
    Upload(&'a Upload),
}

impl Serialize for Frame {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let (key_version, body) = match &self.body {
            Body::Sealed(b) => (Some(b.key_version), BodyOut::Sealed(&b.envelope)),
            Body::Presence(b) => (None, BodyOut::Presence(b)),
            Body::Ack(b) => (None, BodyOut::Ack(b)),
            Body::Error(b) => (None, BodyOut::Error(b)),
            Body::Sync(b) => (None, BodyOut::Sync(b)),
            Body::SyncResult(b) => (None, BodyOut::SyncResult(b)),
            Body::Upload(b) => (None, BodyOut::Upload(b)),
        };
        WireOut {
            v: PROTOCOL_VERSION,
            id: &self.id,
            ts: self.ts,
            org: &self.org,
            from_device: self.from_device.as_deref(),
            to: &self.to,
            job: self.job.as_ref(),
            kind: self.kind(),
            key_version,
            body,
        }
        .serialize(s)
    }
}

#[derive(Deserialize)]
struct WireIn {
    v: u64,
    id: MessageId,
    ts: Timestamp,
    org: OrgId,
    from_device: Option<DeviceId>,
    to: Address,
    job: Option<JobRef>,
    kind: Kind,
    key_version: Option<u32>,
    body: serde_json::Value,
}

impl TryFrom<WireIn> for Frame {
    type Error = FrameError;

    fn try_from(w: WireIn) -> Result<Frame, FrameError> {
        if w.v != u64::from(PROTOCOL_VERSION) {
            return Err(FrameError::UnsupportedVersion(w.v));
        }
        let kind = w.kind;
        let bad = |why: String| FrameError::Body(kind, why);
        let body = match (kind.sealed(), w.key_version) {
            (Some(sealed), Some(key_version)) => match w.body {
                serde_json::Value::String(envelope) => Body::Sealed(Sealed {
                    kind: sealed,
                    key_version,
                    envelope,
                }),
                _ => return Err(bad("sealed body must be a string".into())),
            },
            (Some(_), None) => return Err(bad("key_version missing".into())),
            (None, Some(_)) => return Err(bad("key_version on a clear kind".into())),
            (None, None) => {
                let b = w.body;
                let r = match kind {
                    Kind::Presence => serde_json::from_value(b).map(Body::Presence),
                    Kind::Ack => serde_json::from_value(b).map(Body::Ack),
                    Kind::Error => serde_json::from_value(b).map(Body::Error),
                    Kind::Sync => serde_json::from_value(b).map(Body::Sync),
                    Kind::SyncResult => serde_json::from_value(b).map(Body::SyncResult),
                    Kind::Upload => serde_json::from_value(b).map(Body::Upload),
                    _ => unreachable!("every kind without a sealed form is listed"),
                };
                r.map_err(|e| bad(e.to_string()))?
            }
        };
        let frame = Frame {
            id: w.id,
            ts: w.ts,
            org: w.org,
            from_device: w.from_device,
            to: w.to,
            job: w.job,
            body,
        };
        frame.validate()?;
        Ok(frame)
    }
}

impl<'de> Deserialize<'de> for Frame {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Frame, D::Error> {
        Frame::try_from(WireIn::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_names_match_serde() {
        for k in Kind::ALL {
            assert_eq!(serde_json::to_value(k).unwrap(), k.as_str());
            if let Some(s) = k.sealed() {
                assert_eq!(Kind::from(s), k);
                assert_eq!(serde_json::to_value(s).unwrap(), k.as_str());
            }
        }
    }

    #[test]
    fn address_wire_shape() {
        let a: Vec<Address> =
            serde_json::from_str(r#"[{"device":"p1"},{"runner":"r1"},"org","service"]"#).unwrap();
        assert_eq!(
            a,
            [
                Address::Device("p1".into()),
                Address::Runner("r1".into()),
                Address::Org,
                Address::Service
            ]
        );
    }

    #[test]
    fn unsealed_frame_cannot_check_message() {
        let f: Frame = serde_json::from_str(
            r#"{"v":2,"id":"a","ts":1,"org":"o","to":{"device":"p"},"kind":"ack","body":{"ref_id":"b","stage":"stored"}}"#,
        )
        .unwrap();
        let m: Message = serde_json::from_str(r#"{"kind":"cancel","job":"j"}"#).unwrap();
        assert_eq!(f.check_message(&m), Err(FrameError::MessageMismatch));
    }
}
