//! The contract every coding agent implements.
//!
//! An adapter turns a [`JobSpec`] into an [`Invocation`] of the agent's CLI and
//! reads that CLI's output back into a [`TurnOutcome`]. Everything above this
//! module (queue, protocol, apps) works only with these types and with
//! [`Capabilities`], never with a specific agent.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::SystemTime;

use ariad_protocol::AgentId;

use crate::secrets::Secret;

/// One coding agent behind the runner.
///
/// Implementations hold their own settings (binary path, defaults) and must
/// not spawn processes or block on the network: the runner owns process
/// lifetime, timeouts and cancellation.
pub trait AgentAdapter: Send + Sync {
    /// Which agent this adapter drives.
    fn id(&self) -> AgentId;

    /// What the agent supports. The runner refuses requests that need a
    /// capability set to `false` before calling the adapter.
    fn capabilities(&self) -> Capabilities;

    /// Command for a new session in `job.cwd`.
    fn start(&self, job: &JobSpec) -> Result<Invocation, AdapterError>;

    /// Command that continues `session` in `job.cwd`, or a copy of it when
    /// `fork` is set. Only called when [`Capabilities::resume`] (and for a
    /// fork [`Capabilities::fork`]) is true.
    fn resume(&self, job: &JobSpec, session: &str, fork: bool) -> Result<Invocation, AdapterError>;

    /// Reads a finished run. Never fails: output it cannot read becomes a
    /// [`TurnState::Failed`] outcome carrying the reason in `error`.
    fn parse(&self, stdout: &[u8], exit: ExitStatus) -> TurnOutcome;

    /// Most recent sessions whose working directory is `repo` or inside it,
    /// newest first, at most `limit`. Only called when
    /// [`Capabilities::sessions`] is true.
    fn list_sessions(&self, repo: &Path, limit: usize) -> Vec<SessionInfo> {
        let _ = (repo, limit);
        Vec::new()
    }

    /// The session `id` if its working directory is `repo` or inside it.
    /// A session resumes in [`SessionInfo::cwd`], which may be a folder
    /// inside `repo`. Only called when [`Capabilities::sessions`] is true.
    fn find_session(&self, repo: &Path, id: &str) -> Option<SessionInfo> {
        self.list_sessions(repo, usize::MAX)
            .into_iter()
            .find(|s| s.id == id)
    }

    /// Packs a session from the agent's local store so another runner can
    /// import it.
    fn export_session(&self, id: &str) -> Result<SessionBundle, AdapterError> {
        let _ = id;
        Err(AdapterError::Unsupported {
            agent: self.id(),
            op: Operation::ExportSession,
        })
    }

    /// Writes `bundle` into the agent's local store with its working
    /// directory moved to `cwd`, and returns the session id to resume.
    /// `bundle.agent` always equals [`AgentAdapter::id`].
    fn import_session(&self, bundle: &SessionBundle, cwd: &Path) -> Result<String, AdapterError> {
        let _ = (bundle, cwd);
        Err(AdapterError::Unsupported {
            agent: self.id(),
            op: Operation::ImportSession,
        })
    }
}

/// What an agent can do. Apps show or hide features from these flags; the
/// runner checks them before calling the adapter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// Can continue an earlier session.
    pub resume: bool,
    /// Can continue an earlier session as a new, separate copy.
    pub fork: bool,
    /// Can list sessions started outside Ariad ([`AgentAdapter::list_sessions`]).
    pub sessions: bool,
    /// Reports cost or token usage in [`TurnOutcome::usage`].
    pub cost: bool,
    /// Can end a turn asking the user for input ([`TurnState::NeedsInput`]).
    pub needs_input: bool,
}

/// One turn the runner is about to run, independent of the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobSpec {
    /// Ariad job id, for logs and environment only; agents never see it as input.
    pub job_id: String,
    /// The agent the job runs with; equals the chosen adapter's id.
    pub agent: AgentId,
    /// Absolute working directory for the agent.
    pub cwd: PathBuf,
    /// The user's prompt or reply for this turn.
    pub prompt: String,
    /// Extra CLI arguments from the repo config, appended after the adapter's own.
    pub args: Vec<String>,
    /// Text the adapter passes through the agent's system-prompt or
    /// instructions mechanism, when set.
    pub instructions: Option<String>,
    /// The agent's stored credential, read for this turn; `None` leaves the
    /// agent to its own login.
    pub secret: Option<Secret>,
}

/// A process to spawn, as plain data so it can be inspected and tested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    /// Variables set on top of the runner's environment.
    pub env: Vec<(OsString, OsString)>,
}

impl Invocation {
    /// A [`Command`] with program, arguments, directory and environment set.
    /// Stdio, process group and timeouts are left to the caller.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args).current_dir(&self.cwd);
        cmd.envs(self.env.iter().map(|(k, v)| (k, v)));
        cmd
    }
}

/// How a turn ended, as read from the agent's output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnState {
    Done,
    NeedsInput,
    Failed,
}

impl TurnState {
    /// The protocol's snake_case name.
    pub const fn as_str(self) -> &'static str {
        match self {
            TurnState::Done => "done",
            TurnState::NeedsInput => "needs_input",
            TurnState::Failed => "failed",
        }
    }
}

/// Cost and token counts reported at the end of a turn; each is `None` when
/// the agent does not report it. [`Usage::scope`] says what they cover.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub scope: UsageScope,
}

/// What the figures in a [`Usage`] cover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsageScope {
    /// This turn only.
    #[default]
    Turn,
    /// The session's running total, including turns from earlier runs and,
    /// for a fork, the turns it copied. This turn's share is the difference
    /// from the total last reported for the session it continued.
    Session,
}

/// The result of one turn.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnOutcome {
    /// The agent's final message, with any status marker removed.
    pub text: String,
    /// The session to resume next turn; `None` when the agent reported none.
    pub session_id: Option<String>,
    pub state: TurnState,
    pub usage: Usage,
    /// Why the turn failed, when the runner or adapter knows more than `text` says.
    pub error: Option<String>,
}

impl TurnOutcome {
    /// A failed turn with no agent output.
    pub fn failed(error: impl Into<String>) -> Self {
        TurnOutcome {
            text: String::new(),
            session_id: None,
            state: TurnState::Failed,
            usage: Usage::default(),
            error: Some(error.into()),
        }
    }
}

/// Where a listed session was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionOrigin {
    /// An interactive session in a terminal or IDE.
    Terminal,
    /// A headless run, from Ariad or a script.
    Headless,
}

/// A session found in the agent's local store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: String,
    /// Absolute working directory of the session.
    pub cwd: PathBuf,
    /// Last change to the session.
    pub updated: SystemTime,
    /// First prompt, shortened by the adapter.
    pub title: String,
    /// Last assistant message, shortened by the adapter.
    pub last: String,
    pub origin: SessionOrigin,
}

/// A session packed for moving to another runner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionBundle {
    pub agent: AgentId,
    pub session_id: String,
    /// Working directory on the source runner; import rewrites it to the target's.
    pub source_cwd: PathBuf,
    /// The agent's own session files, unmodified.
    pub files: Vec<BundleFile>,
}

/// One file of a [`SessionBundle`]. Bundles come from other machines, so the
/// path is checked on construction and an adapter can join it onto its
/// session store without escaping it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleFile {
    path: PathBuf,
    contents: Vec<u8>,
}

impl BundleFile {
    /// `path` is relative to the agent's session store and made only of
    /// plain components: not empty, not absolute, no `.` or `..`.
    pub fn new(path: impl Into<PathBuf>, contents: Vec<u8>) -> Result<Self, AdapterError> {
        let path = path.into();
        let plain = path.components().next().is_some()
            && path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !plain {
            return Err(AdapterError::UnsafePath(path));
        }
        Ok(BundleFile { path, contents })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn contents(&self) -> &[u8] {
        &self.contents
    }
}

/// An adapter operation, for error reporting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Start,
    Resume,
    Fork,
    ListSessions,
    ExportSession,
    ImportSession,
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Operation::Start => "start",
            Operation::Resume => "resume",
            Operation::Fork => "fork",
            Operation::ListSessions => "list sessions",
            Operation::ExportSession => "export session",
            Operation::ImportSession => "import session",
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("{agent} does not support {op}")]
    Unsupported { agent: AgentId, op: Operation },
    #[error("invalid session id `{0}`")]
    InvalidSessionId(String),
    #[error("session `{0}` not found")]
    SessionNotFound(String),
    #[error("bundle path `{}` is not a plain relative path", .0.display())]
    UnsafePath(PathBuf),
    #[error("{0}")]
    Other(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// The adapters this runner has, one per agent.
#[derive(Default)]
pub struct Adapters {
    by_id: BTreeMap<AgentId, Box<dyn AgentAdapter>>,
}

impl Adapters {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `adapter` under its own id, returning the one it replaces.
    pub fn register(&mut self, adapter: Box<dyn AgentAdapter>) -> Option<Box<dyn AgentAdapter>> {
        self.by_id.insert(adapter.id(), adapter)
    }

    pub fn get(&self, agent: AgentId) -> Option<&dyn AgentAdapter> {
        self.by_id.get(&agent).map(|a| a.as_ref())
    }

    /// Registered agents, in [`AgentId`] order.
    pub fn agents(&self) -> impl Iterator<Item = AgentId> + '_ {
        self.by_id.keys().copied()
    }
}

impl fmt::Debug for Adapters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.by_id.keys()).finish()
    }
}
