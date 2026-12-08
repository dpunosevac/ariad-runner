//! OpenAI Codex CLI, driven through `codex exec --json`.
//!
//! Each run prints one JSON event per line: `thread.started` carries the
//! session id, `item.completed` carries messages, commands and file changes,
//! and the run ends with `turn.completed` (with token usage) or `turn.failed`.
//!
//! Codex reads its prompt from stdin when stdin is not a terminal and the
//! prompt is absent or `-`, and appends piped stdin to a given prompt, so the
//! runner must spawn it with stdin closed or null.
//!
//! Authentication is whatever `codex login` saved; this adapter passes no
//! keys or credentials.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitStatus;

use ariad_protocol::AgentId;
use serde::Deserialize;

use crate::adapter::{
    AdapterError, AgentAdapter, Capabilities, Invocation, JobSpec, TurnOutcome, TurnState, Usage,
    UsageScope,
};

/// Sandbox used unless the repo's `args` choose one.
const DEFAULT_SANDBOX: &str = "workspace-write";

/// Arguments that set the sandbox; Codex rejects a second sandbox flag, so
/// the adapter's default is left out when the repo config passes one of these.
const SANDBOX_FLAGS: &[&str] = &[
    "--sandbox",
    "--approve-for-me",
    "--not-so-yolo",
    "--dangerously-bypass-approvals-and-sandbox",
    "--yolo",
];

pub struct CodexAdapter {
    program: PathBuf,
}

impl CodexAdapter {
    /// `program` is the `codex` binary, by path or by name on `PATH`.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        CodexAdapter {
            program: program.into(),
        }
    }

    /// `codex exec` with the shared flags and repo args, then `subcommand`,
    /// then the prompt. Flags must precede the subcommand: `--sandbox` is not
    /// accepted after `resume` or `fork`.
    fn invocation(&self, job: &JobSpec, subcommand: &[&str]) -> Result<Invocation, AdapterError> {
        if job.prompt == "-" {
            return Err(AdapterError::Other(
                "codex reads a prompt of `-` from stdin; send different text".into(),
            ));
        }
        let mut args: Vec<OsString> = vec!["exec".into(), "--json".into()];
        // Ariad's repo config is the list of folders the user allows, so
        // Codex's own trusted-git-repo check is redundant and would refuse
        // plain folders.
        args.push("--skip-git-repo-check".into());
        if !chooses_sandbox(&job.args) {
            args.extend(["--sandbox".into(), DEFAULT_SANDBOX.into()]);
        }
        if let Some(text) = &job.instructions {
            args.push("-c".into());
            args.push(format!("developer_instructions={}", toml_string(text)).into());
        }
        args.extend(job.args.iter().map(Into::into));
        args.extend(subcommand.iter().map(Into::into));
        args.push("--".into());
        args.push(job.prompt.clone().into());
        Ok(Invocation {
            program: self.program.clone(),
            args,
            cwd: job.cwd.clone(),
            env: Vec::new(),
        })
    }
}

impl Default for CodexAdapter {
    fn default() -> Self {
        CodexAdapter::new("codex")
    }
}

impl AgentAdapter for CodexAdapter {
    fn id(&self) -> AgentId {
        AgentId::Codex
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume: true,
            fork: true,
            sessions: false,
            cost: true,
            needs_input: false,
        }
    }

    fn start(&self, job: &JobSpec) -> Result<Invocation, AdapterError> {
        self.invocation(job, &[])
    }

    fn resume(&self, job: &JobSpec, session: &str, fork: bool) -> Result<Invocation, AdapterError> {
        // The id is a positional before `--`, so it must not read as a flag.
        if session.is_empty() || session.starts_with('-') || session.chars().any(char::is_control) {
            return Err(AdapterError::InvalidSessionId(session.to_owned()));
        }
        let verb = if fork { "fork" } else { "resume" };
        self.invocation(job, &[verb, session])
    }

    fn parse(&self, stdout: &[u8], exit: ExitStatus) -> TurnOutcome {
        let mut session_id = None;
        let mut text = String::new();
        let mut usage = Usage::default();
        let mut completed = false;
        let mut failure = None;
        let mut last_error = None;

        for line in stdout.split(|&b| b == b'\n') {
            let line = line.trim_ascii();
            if line.is_empty() {
                continue;
            }
            let Ok(event) = serde_json::from_slice::<Event>(line) else {
                continue;
            };
            match event {
                Event::ThreadStarted { thread_id } => {
                    session_id.get_or_insert(thread_id);
                }
                Event::ItemCompleted {
                    item: Item::AgentMessage { text: t },
                } => text = t,
                Event::TurnCompleted { usage: u } => {
                    completed = true;
                    usage = Usage {
                        cost_usd: None,
                        input_tokens: u.input_tokens.and_then(|n| u64::try_from(n).ok()),
                        output_tokens: u.output_tokens.and_then(|n| u64::try_from(n).ok()),
                        scope: UsageScope::Session,
                    };
                }
                Event::TurnFailed { error } => failure = Some(error.message),
                Event::Error { message } => last_error = Some(message),
                Event::ItemCompleted { .. } | Event::Other => {}
            }
        }

        let (state, error) = match (failure, completed) {
            (Some(message), _) => (TurnState::Failed, Some(message)),
            (None, true) if exit.success() => (TurnState::Done, None),
            (None, true) => (
                TurnState::Failed,
                Some(format!("codex exited with {exit} after the turn completed")),
            ),
            (None, false) => (
                TurnState::Failed,
                Some(last_error.unwrap_or_else(|| {
                    format!("codex exited with {exit} before the turn finished")
                })),
            ),
        };
        TurnOutcome {
            text,
            session_id,
            state,
            usage,
            error,
        }
    }
}

/// The subset of `codex exec --json` events the adapter reads.
#[derive(Deserialize)]
#[serde(tag = "type")]
enum Event {
    #[serde(rename = "thread.started")]
    ThreadStarted { thread_id: String },
    #[serde(rename = "item.completed")]
    ItemCompleted { item: Item },
    #[serde(rename = "turn.completed")]
    TurnCompleted { usage: EventUsage },
    #[serde(rename = "turn.failed")]
    TurnFailed { error: EventError },
    #[serde(rename = "error")]
    Error { message: String },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Item {
    AgentMessage {
        text: String,
    },
    #[serde(other)]
    Other,
}

/// Codex reports the thread's running total, seeded from the saved session
/// on resume and fork.
#[derive(Deserialize)]
struct EventUsage {
    #[serde(default)]
    input_tokens: Option<i64>,
    #[serde(default)]
    output_tokens: Option<i64>,
}

#[derive(Deserialize)]
struct EventError {
    message: String,
}

fn chooses_sandbox(args: &[String]) -> bool {
    args.iter().any(|a| {
        let name = a.split_once('=').map_or(a.as_str(), |(n, _)| n);
        SANDBOX_FLAGS.contains(&name) || (a.starts_with("-s") && !a.starts_with("--"))
    })
}

/// `s` as a TOML basic string, the value syntax `codex -c key=value` parses.
fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(all(test, unix))]
mod tests {
    use std::collections::BTreeMap;
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;

    use super::*;
    use crate::adapter::Adapters;
    use crate::config::RepoConfig;
    use crate::turn::{Resume, TurnRequest, prepare};

    const COMPLETED: &[u8] = include_bytes!("../tests/fixtures/codex/v0.174.0/completed.jsonl");
    const FAILED: &[u8] = include_bytes!("../tests/fixtures/codex/v0.174.0/turn_failed.jsonl");
    const STREAM_ERROR: &[u8] =
        include_bytes!("../tests/fixtures/codex/v0.174.0/stream_error.jsonl");

    fn job(prompt: &str, args: &[&str], instructions: Option<&str>) -> JobSpec {
        JobSpec {
            job_id: "j1".into(),
            agent: AgentId::Codex,
            cwd: "/repo".into(),
            prompt: prompt.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            instructions: instructions.map(Into::into),
        }
    }

    fn argv(inv: &Invocation) -> Vec<String> {
        std::iter::once(inv.program.to_string_lossy().into_owned())
            .chain(inv.args.iter().map(|a| a.to_string_lossy().into_owned()))
            .collect()
    }

    const BASE: [&str; 6] = [
        "codex",
        "exec",
        "--json",
        "--skip-git-repo-check",
        "--sandbox",
        "workspace-write",
    ];

    fn ok() -> ExitStatus {
        ExitStatus::from_raw(0)
    }

    fn exit1() -> ExitStatus {
        ExitStatus::from_raw(1 << 8)
    }

    #[test]
    fn start_runs_exec_json_in_a_workspace_write_sandbox() {
        let inv = CodexAdapter::default()
            .start(&job("fix it", &[], None))
            .unwrap();
        assert_eq!(argv(&inv), [&BASE[..], &["--", "fix it"]].concat());
        assert_eq!(inv.cwd, Path::new("/repo"));
        assert!(inv.env.is_empty());
    }

    #[test]
    fn resume_and_fork_put_flags_before_the_subcommand() {
        let a = CodexAdapter::new("/opt/codex");
        let j = job("--help me", &["-m", "o4"], None);
        let tail = |verb| ["-m", "o4", verb, "s-1", "--", "--help me"];

        let inv = a.resume(&j, "s-1", false).unwrap();
        assert_eq!(argv(&inv)[0], "/opt/codex");
        assert_eq!(argv(&inv)[1..], [&BASE[1..], &tail("resume")[..]].concat());

        let inv = a.resume(&j, "s-1", true).unwrap();
        assert_eq!(argv(&inv)[1..], [&BASE[1..], &tail("fork")[..]].concat());
    }

    #[test]
    fn repo_sandbox_choice_replaces_the_default() {
        let a = CodexAdapter::default();
        for args in [
            &["--sandbox", "read-only"][..],
            &["--sandbox=danger-full-access"],
            &["-s", "read-only"],
            &["-sread-only"],
            &["--yolo"],
            &["--dangerously-bypass-approvals-and-sandbox"],
            &["--approve-for-me"],
        ] {
            let argv = argv(&a.start(&job("x", args, None)).unwrap());
            assert_eq!(
                argv.iter().filter(|a| *a == "workspace-write").count(),
                0,
                "{args:?}"
            );
            assert_eq!(argv[4..4 + args.len()], *args);
        }
    }

    #[test]
    fn instructions_become_a_developer_instructions_override() {
        let text = "Say \"STATUS: done\"\nback\\slash\ttab \u{1} é";
        let inv = CodexAdapter::default()
            .start(&job("x", &[], Some(text)))
            .unwrap();
        let argv = argv(&inv);
        let i = argv.iter().position(|a| a == "-c").unwrap();
        let value = argv[i + 1].strip_prefix("developer_instructions=").unwrap();
        let parsed: toml::Table = toml::from_str(&format!("v = {value}")).unwrap();
        assert_eq!(parsed["v"].as_str(), Some(text));
        assert_eq!(argv[argv.len() - 2..], ["--", "x"]);
    }

    #[test]
    fn unusable_session_ids_and_stdin_prompt_are_refused() {
        let a = CodexAdapter::default();
        for bad in ["", "-x", "--last", "a\nb"] {
            assert!(
                matches!(
                    a.resume(&job("x", &[], None), bad, false),
                    Err(AdapterError::InvalidSessionId(_))
                ),
                "{bad:?}"
            );
        }
        assert!(matches!(
            a.start(&job("-", &[], None)),
            Err(AdapterError::Other(_))
        ));
    }

    #[test]
    fn completed_run_reports_last_message_session_and_usage() {
        let out = CodexAdapter::default().parse(COMPLETED, ok());
        assert_eq!(out.state, TurnState::Done);
        assert_eq!(
            out.session_id.as_deref(),
            Some("0199a213-81c0-7800-8aa1-bbab2a035a53")
        );
        assert_eq!(
            out.text,
            "Renamed `run` to `start` and updated both callers."
        );
        assert_eq!(
            out.usage,
            Usage {
                cost_usd: None,
                input_tokens: Some(24763),
                output_tokens: Some(122),
                scope: UsageScope::Session,
            }
        );
        assert_eq!(out.error, None);
    }

    #[test]
    fn failed_turn_keeps_the_session_and_reason() {
        let out = CodexAdapter::default().parse(FAILED, exit1());
        assert_eq!(out.state, TurnState::Failed);
        assert_eq!(
            out.session_id.as_deref(),
            Some("0199a213-81c0-7800-8aa1-bbab2a035a53")
        );
        assert_eq!(out.error.as_deref(), Some("model request failed"));
    }

    #[test]
    fn run_without_turn_end_reports_last_error_or_exit() {
        let out = CodexAdapter::default().parse(STREAM_ERROR, exit1());
        assert_eq!(out.state, TurnState::Failed);
        assert_eq!(out.error.as_deref(), Some("authentication required"));

        let out = CodexAdapter::default().parse(b"not json\n", exit1());
        assert_eq!(out.state, TurnState::Failed);
        assert_eq!(out.session_id, None);
        assert!(out.error.unwrap().contains("before the turn finished"));
    }

    #[test]
    fn nonzero_exit_after_completed_turn_is_a_failure() {
        let out = CodexAdapter::default().parse(COMPLETED, exit1());
        assert_eq!(out.state, TurnState::Failed);
        assert_eq!(out.session_id.as_deref().map(str::len), Some(36));
        assert!(out.error.unwrap().contains("after the turn completed"));
    }

    #[test]
    fn routes_through_the_runner_with_repo_args() {
        let mut adapters = Adapters::new();
        adapters.register(Box::new(CodexAdapter::default()));
        let args = BTreeMap::from([(AgentId::Codex, vec!["-m".to_string(), "o4".to_string()])]);
        let repo = RepoConfig::new("/repo", vec![AgentId::Codex], args).unwrap();
        let req = TurnRequest {
            job_id: "j1".into(),
            agent: None,
            prompt: "go".into(),
            cwd: "/repo".into(),
            resume: Some(Resume {
                session_id: "s1".into(),
                fork: true,
            }),
            instructions: None,
        };
        let t = prepare(&adapters, &repo, req).unwrap();
        assert_eq!(
            argv(&t.invocation)[BASE.len()..],
            ["-m", "o4", "fork", "s1", "--", "go"]
        );
        assert_eq!(t.finish(COMPLETED, ok()).state, TurnState::Done);
    }
}
