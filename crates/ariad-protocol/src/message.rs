use serde::{Deserialize, Serialize};

use crate::frame::SealedKind;
use crate::{AgentId, DeviceId, JobId, RepoId, Timestamp};

/// Plaintext of a sealed frame body. `kind` repeats the frame's kind; check
/// it with [`crate::Frame::check_message`].
///
/// Optional fields are omitted when absent; lists and booleans are always
/// present.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Message {
    // App -> runner.
    Run(Run),
    Reply(Reply),
    Cancel(Cancel),
    FetchResult(FetchResult),
    Sessions(SessionsQuery),
    Adopt(Adopt),
    MoveSession(MoveSession),
    // Runner -> app.
    Status(Status),
    Result(TurnResult),
    SessionList(SessionList),
    Hello(Hello),
    // Runner -> runner.
    SessionBundle(SessionBundle),
}

impl Message {
    pub fn kind(&self) -> SealedKind {
        match self {
            Message::Run(_) => SealedKind::Run,
            Message::Reply(_) => SealedKind::Reply,
            Message::Cancel(_) => SealedKind::Cancel,
            Message::FetchResult(_) => SealedKind::FetchResult,
            Message::Sessions(_) => SealedKind::Sessions,
            Message::Adopt(_) => SealedKind::Adopt,
            Message::MoveSession(_) => SealedKind::MoveSession,
            Message::Status(_) => SealedKind::Status,
            Message::Result(_) => SealedKind::Result,
            Message::SessionList(_) => SealedKind::SessionList,
            Message::Hello(_) => SealedKind::Hello,
            Message::SessionBundle(_) => SealedKind::SessionBundle,
        }
    }
}

/// Starts a job: the first turn of a new session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub job: JobId,
    pub turn: u32,
    pub repo: RepoId,
    /// Agent to run; absent means the repo's default (first listed) agent.
    /// The runner refuses an agent the repo does not list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    pub prompt: String,
}

/// Answers a job: the next turn of its session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub job: JobId,
    pub turn: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cancel {
    pub job: JobId,
}

/// Asks the runner to send the full `result` of a turn again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchResult {
    pub job: JobId,
    /// Absent means the latest turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
}

/// Lists agent sessions on the runner, including ones started in a terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionsQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<RepoId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Turns an existing session into job `job`. Replies continue that same
/// session, or with `fork` a copy of it, leaving the original untouched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adopt {
    pub job: JobId,
    pub repo: RepoId,
    pub agent: AgentId,
    pub session_id: String,
    pub fork: bool,
}

/// Asks the runner that holds job `job` to export its session and send it to
/// `target` as a `session_bundle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveSession {
    pub job: JobId,
    pub target: DeviceId,
    /// Repo id on the target runner; absent means the same id as the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_repo: Option<RepoId>,
    /// Continue a copy on the target and leave the source session usable.
    pub fork: bool,
    /// Paths, relative to the repo, left out of the files snapshot.
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Queued,
    Started,
    NeedsInput,
    Done,
    Failed,
    Cancelled,
    BusyRejected,
}

/// State of a job's current turn, sent on every change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub job: JobId,
    pub repo: RepoId,
    pub agent: AgentId,
    pub state: State,
    pub turn: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Short excerpt of the turn's result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// What the agent asks, when `state` is `needs_input`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Full body of one turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnResult {
    pub job: JobId,
    pub turn: u32,
    pub input: String,
    pub result: String,
    pub log_tail: String,
}

/// Answer to `sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionList {
    pub sessions: Vec<SessionInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionOrigin {
    /// Started interactively in a terminal.
    Terminal,
    /// Started by a headless run.
    Headless,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub session_id: String,
    pub agent: AgentId,
    pub repo: RepoId,
    /// Last modification of the transcript.
    pub updated: Timestamp,
    /// First prompt of the session.
    pub title: String,
    /// Last assistant text.
    pub last: String,
    pub origin: SessionOrigin,
    /// Folder the session runs in, relative to the repo; absent when it is
    /// the repo itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// Set when the session already belongs to a job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<JobId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Battery {
    pub pct: u8,
    pub charging: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoInfo {
    pub id: RepoId,
    /// Agents this repo may run; the first is the default.
    pub agents: Vec<AgentId>,
}

/// What a runner offers and how its machine is doing. Sent on connect and
/// whenever it changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// Runner version.
    pub version: String,
    pub repos: Vec<RepoInfo>,
    pub busy_jobs: Vec<JobId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<Battery>,
    /// True when the machine never sleeps, lid closed included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sleep_disabled: Option<bool>,
}

/// Bytes carried with a message: inline, or stored in object storage.
/// Always ciphertext under the organization's content key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Blob {
    Inline {
        /// Base64.
        data: String,
    },
    Stored {
        /// Object storage key.
        key: String,
        size: u64,
        /// Lowercase hex SHA-256 of the stored bytes.
        sha256: String,
    },
}

/// The code state a moved session needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Wip {
    /// Uncommitted work pushed as a branch of `remote`.
    Branch { name: String },
    /// Uncommitted work as a patch against `base_commit`.
    Patch { patch: Blob },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative to the repo.
    pub path: String,
    /// Lowercase hex SHA-256 of the plaintext file.
    pub sha256: String,
    pub size: u64,
}

/// One kind of work state a session depends on. A text-only session has no
/// workspace entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Workspace {
    Git {
        remote: String,
        /// Commit the session started from.
        base_commit: String,
        /// Absent when there is no uncommitted work.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wip: Option<Wip>,
    },
    Files {
        files: Vec<FileEntry>,
        snapshot: Blob,
    },
    /// Work held in other services, referenced by link only.
    External { links: Vec<String> },
}

/// A session and its work state, sent from the source runner to the target
/// runner of a `move_session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionBundle {
    pub job: JobId,
    pub agent: AgentId,
    pub session_id: String,
    /// Working directory of the session on the source runner, for rewriting
    /// paths in the transcript.
    pub source_cwd: String,
    pub target_repo: RepoId,
    pub fork: bool,
    pub transcript: Blob,
    pub workspace: Vec<Workspace>,
}
