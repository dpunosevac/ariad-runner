//! Turning a request into a process to run, and its output into an outcome,
//! through whichever adapter the repo config selects.

use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use ariad_protocol::AgentId;

use crate::adapter::{
    AdapterError, Adapters, AgentAdapter, Invocation, JobSpec, Operation, SessionBundle,
    SessionInfo, TurnOutcome,
};
use crate::config::{AgentRefused, RepoConfig};
use crate::secrets::{SecretError, SecretStore};

/// A run or reply as the runner receives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnRequest {
    pub job_id: String,
    /// `None` runs the repo's default agent.
    pub agent: Option<AgentId>,
    pub prompt: String,
    /// Absolute working directory: the repo folder or a folder inside it.
    pub cwd: PathBuf,
    /// Continue this session instead of starting a new one.
    pub resume: Option<Resume>,
    pub instructions: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resume {
    pub session_id: String,
    /// Continue in a new copy, leaving the original session untouched.
    pub fork: bool,
}

/// A turn ready to spawn, bound to the adapter that will read its output.
pub struct PreparedTurn<'a> {
    pub adapter: &'a dyn AgentAdapter,
    pub job: JobSpec,
    pub invocation: Invocation,
}

impl PreparedTurn<'_> {
    pub fn finish(&self, stdout: &[u8], exit: ExitStatus) -> TurnOutcome {
        self.adapter.parse(stdout, exit)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TurnError {
    #[error(transparent)]
    Refused(#[from] AgentRefused),
    #[error("no adapter for {0} on this runner")]
    NoAdapter(AgentId),
    #[error(transparent)]
    Adapter(#[from] AdapterError),
    #[error("reading the {agent} secret: {source}")]
    Secret { agent: AgentId, source: SecretError },
}

/// Picks the agent from `repo`, checks it can do what `req` asks, and builds
/// the command with the agent's secret from `secrets`, read now so a changed
/// secret applies to the next turn.
pub fn prepare<'a>(
    adapters: &'a Adapters,
    repo: &RepoConfig,
    secrets: &dyn SecretStore,
    req: TurnRequest,
) -> Result<PreparedTurn<'a>, TurnError> {
    let agent = repo.resolve_agent(req.agent)?;
    let adapter = adapters.get(agent).ok_or(TurnError::NoAdapter(agent))?;
    let secret = secrets
        .get(agent)
        .map_err(|source| TurnError::Secret { agent, source })?;
    let job = JobSpec {
        job_id: req.job_id,
        agent,
        cwd: req.cwd,
        prompt: req.prompt,
        args: repo.args_for(agent).to_vec(),
        instructions: req.instructions,
        secret,
    };
    let invocation = match &req.resume {
        None => adapter.start(&job)?,
        Some(r) => {
            require(adapter, Operation::Resume)?;
            if r.fork {
                require(adapter, Operation::Fork)?;
            }
            adapter.resume(&job, &r.session_id, r.fork)?
        }
    };
    Ok(PreparedTurn {
        adapter,
        job,
        invocation,
    })
}

/// Sessions in `dir` from every agent `repo` allows that can list them, newest
/// first, at most `limit` in total.
pub fn list_sessions(
    adapters: &Adapters,
    repo: &RepoConfig,
    dir: &Path,
    limit: usize,
) -> Vec<(AgentId, SessionInfo)> {
    let mut all: Vec<_> = repo
        .agents()
        .iter()
        .filter_map(|&agent| adapters.get(agent))
        .filter(|a| require(*a, Operation::ListSessions).is_ok())
        .flat_map(|a| {
            a.list_sessions(dir, limit)
                .into_iter()
                .map(move |s| (a.id(), s))
        })
        .collect();
    all.sort_by_key(|x| std::cmp::Reverse(x.1.updated));
    all.truncate(limit);
    all
}

/// The session `id` of `agent`, if it was started in `dir` or a folder inside
/// it. Resume it with [`TurnRequest::cwd`] set to the returned session's cwd.
pub fn find_session(
    adapters: &Adapters,
    repo: &RepoConfig,
    agent: AgentId,
    dir: &Path,
    id: &str,
) -> Result<Option<SessionInfo>, TurnError> {
    let agent = repo.resolve_agent(Some(agent))?;
    let adapter = adapters.get(agent).ok_or(TurnError::NoAdapter(agent))?;
    require(adapter, Operation::ListSessions)?;
    Ok(adapter.find_session(dir, id))
}

/// Imports a bundle with the adapter of the agent that exported it.
pub fn import_session(
    adapters: &Adapters,
    bundle: &SessionBundle,
    cwd: &Path,
) -> Result<String, TurnError> {
    let adapter = adapters
        .get(bundle.agent)
        .ok_or(TurnError::NoAdapter(bundle.agent))?;
    Ok(adapter.import_session(bundle, cwd)?)
}

fn require(adapter: &dyn AgentAdapter, op: Operation) -> Result<(), AdapterError> {
    let caps = adapter.capabilities();
    let supported = match op {
        Operation::Resume => caps.resume,
        Operation::Fork => caps.fork,
        Operation::ListSessions => caps.sessions,
        Operation::Start | Operation::ExportSession | Operation::ImportSession => true,
    };
    if supported {
        Ok(())
    } else {
        Err(AdapterError::Unsupported {
            agent: adapter.id(),
            op,
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::collections::BTreeMap;
    use std::os::unix::process::ExitStatusExt;

    use super::*;
    use crate::adapter::{BundleFile, Capabilities, SessionOrigin, TurnState, Usage};
    use crate::secrets::{MemorySecrets, NoSecrets, Secret};

    /// Echoes its inputs into the invocation so tests can see which adapter
    /// ran and with what.
    struct Fake {
        id: AgentId,
        caps: Capabilities,
    }

    impl AgentAdapter for Fake {
        fn id(&self) -> AgentId {
            self.id
        }

        fn capabilities(&self) -> Capabilities {
            self.caps
        }

        fn start(&self, job: &JobSpec) -> Result<Invocation, AdapterError> {
            Ok(self.invocation(job, &["start"]))
        }

        fn resume(
            &self,
            job: &JobSpec,
            session: &str,
            fork: bool,
        ) -> Result<Invocation, AdapterError> {
            let verb = if fork { "fork" } else { "resume" };
            Ok(self.invocation(job, &[verb, session]))
        }

        fn parse(&self, stdout: &[u8], exit: ExitStatus) -> TurnOutcome {
            if !exit.success() {
                return TurnOutcome::failed(format!("{} exited with {exit}", self.id));
            }
            TurnOutcome {
                text: String::from_utf8_lossy(stdout).into_owned(),
                session_id: Some(format!("{}-session", self.id)),
                state: TurnState::Done,
                usage: Usage::default(),
                error: None,
            }
        }

        fn list_sessions(&self, repo: &Path, limit: usize) -> Vec<SessionInfo> {
            let newest = match self.id {
                AgentId::Claude => 15,
                _ => 20,
            };
            (0..3u64)
                .map(|i| SessionInfo {
                    id: format!("{}-{i}", self.id),
                    cwd: repo.to_owned(),
                    updated: std::time::UNIX_EPOCH + std::time::Duration::from_secs(newest - i * 7),
                    title: String::new(),
                    last: String::new(),
                    origin: SessionOrigin::Terminal,
                })
                .take(limit)
                .collect()
        }
    }

    impl Fake {
        fn invocation(&self, job: &JobSpec, words: &[&str]) -> Invocation {
            let mut args: Vec<_> = words.iter().map(Into::into).collect();
            args.push(job.prompt.clone().into());
            args.extend(job.args.iter().map(Into::into));
            Invocation {
                program: self.id.as_str().into(),
                args,
                cwd: job.cwd.clone(),
                env: Vec::new(),
            }
        }
    }

    const ALL: Capabilities = Capabilities {
        resume: true,
        fork: true,
        sessions: true,
        cost: true,
        needs_input: true,
    };

    fn adapters(codex_caps: Capabilities) -> Adapters {
        let mut a = Adapters::new();
        a.register(Box::new(Fake {
            id: AgentId::Claude,
            caps: ALL,
        }));
        a.register(Box::new(Fake {
            id: AgentId::Codex,
            caps: codex_caps,
        }));
        a
    }

    fn repo(agents: &[AgentId]) -> RepoConfig {
        let args = BTreeMap::from([(AgentId::Codex, vec!["--extra".to_string()])]);
        let args = args
            .into_iter()
            .filter(|(a, _)| agents.contains(a))
            .collect();
        RepoConfig::new("/repo", agents.to_vec(), args).unwrap()
    }

    fn request(agent: Option<AgentId>, resume: Option<Resume>) -> TurnRequest {
        TurnRequest {
            job_id: "j1".into(),
            agent,
            prompt: "hi".into(),
            cwd: "/repo/sub".into(),
            resume,
            instructions: None,
        }
    }

    fn argv(inv: &Invocation) -> Vec<String> {
        std::iter::once(inv.program.to_string_lossy().into_owned())
            .chain(inv.args.iter().map(|a| a.to_string_lossy().into_owned()))
            .collect()
    }

    #[test]
    fn default_and_requested_agents_route_to_their_adapter() {
        let adapters = adapters(ALL);
        let repo = repo(&[AgentId::Claude, AgentId::Codex]);

        let t = prepare(&adapters, &repo, &NoSecrets, request(None, None)).unwrap();
        assert_eq!(t.job.agent, AgentId::Claude);
        assert_eq!(argv(&t.invocation), ["claude", "start", "hi"]);
        assert_eq!(t.invocation.cwd, Path::new("/repo/sub"));

        let t = prepare(
            &adapters,
            &repo,
            &NoSecrets,
            request(Some(AgentId::Codex), None),
        )
        .unwrap();
        assert_eq!(t.adapter.id(), AgentId::Codex);
        assert_eq!(argv(&t.invocation), ["codex", "start", "hi", "--extra"]);

        let out = t.finish(b"ok", ExitStatus::from_raw(0));
        assert_eq!(out.state, TurnState::Done);
        assert_eq!(out.session_id.as_deref(), Some("codex-session"));
        assert_eq!(out.text, "ok");
    }

    #[test]
    fn resume_and_fork_pass_the_session() {
        let adapters = adapters(ALL);
        let repo = repo(&[AgentId::Claude]);
        let resume = |fork| {
            Some(Resume {
                session_id: "s1".into(),
                fork,
            })
        };

        let t = prepare(&adapters, &repo, &NoSecrets, request(None, resume(false))).unwrap();
        assert_eq!(argv(&t.invocation), ["claude", "resume", "s1", "hi"]);
        let t = prepare(&adapters, &repo, &NoSecrets, request(None, resume(true))).unwrap();
        assert_eq!(argv(&t.invocation), ["claude", "fork", "s1", "hi"]);
    }

    #[test]
    fn unlisted_agent_is_refused() {
        let adapters = adapters(ALL);
        let repo = repo(&[AgentId::Claude]);
        let err = prepare(
            &adapters,
            &repo,
            &NoSecrets,
            request(Some(AgentId::Codex), None),
        )
        .err()
        .unwrap();
        assert!(matches!(err, TurnError::Refused(r) if r.agent == AgentId::Codex));
    }

    #[test]
    fn listed_agent_without_adapter_is_reported() {
        let mut adapters = Adapters::new();
        adapters.register(Box::new(Fake {
            id: AgentId::Claude,
            caps: ALL,
        }));
        let repo = repo(&[AgentId::Codex, AgentId::Claude]);
        let err = prepare(&adapters, &repo, &NoSecrets, request(None, None))
            .err()
            .unwrap();
        assert!(matches!(err, TurnError::NoAdapter(AgentId::Codex)));
    }

    #[test]
    fn missing_capabilities_refuse_before_the_adapter_runs() {
        let no_fork = Capabilities { fork: false, ..ALL };
        let adapters = adapters(no_fork);
        let repo = repo(&[AgentId::Codex]);

        let fork = Some(Resume {
            session_id: "s1".into(),
            fork: true,
        });
        let err = prepare(&adapters, &repo, &NoSecrets, request(None, fork))
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "codex does not support fork");

        let adapters = self::adapters(Capabilities::default());
        let resume = Some(Resume {
            session_id: "s1".into(),
            fork: false,
        });
        let err = prepare(&adapters, &repo, &NoSecrets, request(None, resume))
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "codex does not support resume");
    }

    #[test]
    fn failed_exit_becomes_failed_outcome() {
        let adapters = adapters(ALL);
        let t = prepare(
            &adapters,
            &repo(&[AgentId::Claude]),
            &NoSecrets,
            request(None, None),
        )
        .unwrap();
        let out = t.finish(b"", ExitStatus::from_raw(1 << 8));
        assert_eq!(out.state, TurnState::Failed);
        assert!(out.error.is_some());
    }

    #[test]
    fn the_agents_own_secret_reaches_the_job() {
        let adapters = adapters(ALL);
        let repo = repo(&[AgentId::Claude, AgentId::Codex]);
        let secrets = MemorySecrets::default();
        secrets
            .set(AgentId::Codex, &Secret::new("codex-tok").unwrap())
            .unwrap();

        let t = prepare(&adapters, &repo, &secrets, request(None, None)).unwrap();
        assert_eq!(t.job.secret, None);
        let t = prepare(
            &adapters,
            &repo,
            &secrets,
            request(Some(AgentId::Codex), None),
        )
        .unwrap();
        assert_eq!(t.job.secret, Some(Secret::new("codex-tok").unwrap()));
    }

    #[test]
    fn find_session_checks_the_repo_and_capability() {
        let repo = repo(&[AgentId::Claude, AgentId::Codex]);
        let dir = Path::new("/repo");
        let found = find_session(&adapters(ALL), &repo, AgentId::Codex, dir, "codex-1").unwrap();
        assert_eq!(found.map(|s| s.id).as_deref(), Some("codex-1"));
        assert!(
            find_session(&adapters(ALL), &repo, AgentId::Codex, dir, "nope")
                .unwrap()
                .is_none()
        );

        let no_sessions = Capabilities {
            sessions: false,
            ..ALL
        };
        let err = find_session(
            &adapters(no_sessions),
            &repo,
            AgentId::Codex,
            dir,
            "codex-1",
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "codex does not support list sessions");

        let claude_only = self::repo(&[AgentId::Claude]);
        assert!(matches!(
            find_session(&adapters(ALL), &claude_only, AgentId::Codex, dir, "codex-1"),
            Err(TurnError::Refused(_))
        ));
    }

    #[test]
    fn sessions_merge_across_capable_agents_newest_first() {
        let repo = repo(&[AgentId::Claude, AgentId::Codex]);
        let ids = |adapters: &Adapters, limit| {
            list_sessions(adapters, &repo, Path::new("/repo"), limit)
                .into_iter()
                .map(|(agent, s)| (agent, s.id))
                .collect::<Vec<_>>()
        };

        let both = ids(&adapters(ALL), 4);
        assert_eq!(
            both,
            [
                (AgentId::Codex, "codex-0".to_string()),
                (AgentId::Claude, "claude-0".to_string()),
                (AgentId::Codex, "codex-1".to_string()),
                (AgentId::Claude, "claude-1".to_string()),
            ]
        );

        let no_sessions = Capabilities {
            sessions: false,
            ..ALL
        };
        let claude_only = ids(&adapters(no_sessions), 10);
        assert!(claude_only.iter().all(|(a, _)| *a == AgentId::Claude));
        assert_eq!(claude_only.len(), 3);
    }

    #[test]
    fn optional_methods_default_to_unsupported() {
        let adapters = adapters(ALL);
        let claude = adapters.get(AgentId::Claude).unwrap();
        assert!(matches!(
            claude.export_session("s1"),
            Err(AdapterError::Unsupported {
                op: Operation::ExportSession,
                ..
            })
        ));

        let bundle = SessionBundle {
            agent: AgentId::Codex,
            session_id: "s1".into(),
            source_cwd: "/old".into(),
            files: vec![BundleFile::new("a/b.jsonl", b"{}".to_vec()).unwrap()],
        };
        let err = import_session(&adapters, &bundle, Path::new("/new")).unwrap_err();
        assert_eq!(err.to_string(), "codex does not support import session");
    }

    #[test]
    fn bundle_paths_must_stay_inside_the_store() {
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "./a"] {
            assert!(
                matches!(
                    BundleFile::new(bad, Vec::new()),
                    Err(AdapterError::UnsafePath(_))
                ),
                "{bad:?}"
            );
        }
        let ok = BundleFile::new("proj/s1.jsonl", b"x".to_vec()).unwrap();
        assert_eq!(ok.path(), Path::new("proj/s1.jsonl"));
        assert_eq!(ok.contents(), b"x");
    }
}
