use serde::{Deserialize, Serialize};

use crate::frame::Frame;
use crate::message::{Blob, State};
use crate::{AgentId, Cursor, DeviceId, JobId, MessageId, RepoId, Timestamp};

/// Which devices are connected. A full list on connect, then changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Presence {
    pub devices: Vec<PresenceEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceEntry {
    pub device: DeviceId,
    pub online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AckStage {
    /// The job & session service stored the frame; sent by the gateway.
    Stored,
    /// The recipient got the frame; sent by the recipient.
    Received,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ack {
    /// Id of the acknowledged frame.
    pub ref_id: MessageId,
    pub stage: AckStage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidFrame,
    UnsupportedVersion,
    Unauthorized,
    Forbidden,
    UnknownDevice,
    LimitReached,
    TooLarge,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// Id of the frame that failed, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_id: Option<MessageId>,
    pub code: ErrorCode,
    /// Server-written detail; never carries frame content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Asks for frames addressed to this device after `cursor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRequest {
    /// Absent on a device's first sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Cursor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Answer to `sync`: stored frames in order, and the cursor to send next.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncResult {
    pub frames: Vec<Frame>,
    pub cursor: Cursor,
    /// More frames are waiting after `cursor`.
    pub more: bool,
}

/// An envelope sealed by the crypto core, carried inside a clear body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedBlob {
    pub key_version: u32,
    /// Base64.
    pub envelope: String,
}

/// A runner's batched history. The service stores each turn once per
/// `job` + `turn` and each session once per `session_id`, so a retried
/// upload is a no-op.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Upload {
    pub turns: Vec<UploadTurn>,
    pub sessions: Vec<UploadSession>,
}

/// One turn: metadata in clear, input, result and logs sealed in `content`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UploadTurn {
    pub job: JobId,
    pub turn: u32,
    pub repo: RepoId,
    pub agent: AgentId,
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    pub content: SealedBlob,
}

/// A session transcript. The transcript blob is sealed; its working
/// directory travels inside it, not here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadSession {
    pub session_id: String,
    pub agent: AgentId,
    pub repo: RepoId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<JobId>,
    pub size: u64,
    pub transcript: Blob,
}
