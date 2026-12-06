//! Ariad protocol v2: frame and message types shared by the runner, the hosted
//! services and the apps.
//!
//! Every message travels in a [`Frame`]. The frame's routing fields are in
//! clear so the gateway and the job & session service can route, store and
//! acknowledge it. The body is either a sealed envelope, whose plaintext is a
//! [`Message`], or a clear control body (presence, ack, error, sync, upload)
//! that carries no prompt, reply or session content.
//!
//! Sealing and opening envelopes is the crypto core's job; this crate only
//! defines the shapes. The JSON vectors in `vectors/protocol-v2.json` at the
//! repo root pin the wire format for this crate and the TypeScript mirror in
//! `ts/`.

mod control;
mod frame;
mod message;

pub use control::{
    Ack, AckStage, ErrorBody, ErrorCode, Presence, PresenceEntry, SealedBlob, SyncRequest,
    SyncResult, Upload, UploadSession, UploadTurn,
};
pub use frame::{Address, Body, Frame, FrameError, JobRef, Kind, Sealed, SealedKind, Sender};
pub use message::{
    Adopt, Battery, Blob, Cancel, FetchResult, FileEntry, Hello, Message, MoveSession, Reply,
    RepoInfo, Run, SessionBundle, SessionInfo, SessionList, SessionOrigin, SessionsQuery, State,
    Status, TurnResult, Wip, Workspace,
};

/// Value of the `v` field in every frame.
pub const PROTOCOL_VERSION: u8 = 2;

/// Opaque id of a device (phone, runner or web client), issued at enrollment.
pub type DeviceId = String;
/// Opaque id of an organization.
pub type OrgId = String;
/// Per-message id: 128 random bits, lowercase hex. Receivers reject repeats.
pub type MessageId = String;
/// Job id, chosen by the app that starts the job.
pub type JobId = String;
/// Repo id from the runner's config: a plain label, not a path.
pub type RepoId = String;
/// Agent id from the runner's config, such as `claude` or `codex`.
pub type AgentId = String;
/// Opaque sync position issued by the job & session service.
pub type Cursor = String;
/// Unix time in seconds.
pub type Timestamp = i64;
