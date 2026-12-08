//! Claude Code, run headless as `claude -p --output-format json`.
//!
//! A turn ends with one JSON result object on stdout. The adapter reads the
//! final message, session id, cost and token counts from it, and the turn's
//! state from a `STATUS:` line the job's instructions ask Claude to end with.
//!
//! Cost and token counts are the session's running totals
//! ([`UsageScope::Session`]): `total_cost_usd` and `modelUsage` include every
//! earlier turn of a resumed session, and for a fork the turns it copied.
//! Sessions live in Claude Code's own store, one JSONL transcript per session
//! under a folder named after the session's working directory.

mod sessions;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use ariad_protocol::AgentId;
use serde::Deserialize;

use std::collections::BTreeMap;

use crate::adapter::{
    AdapterError, AgentAdapter, Capabilities, Invocation, JobSpec, SessionInfo, TurnOutcome,
    TurnState, Usage, UsageScope,
};

/// The environment variable Claude Code reads a long-lived token from
/// (`claude setup-token`). The adapter sets it from [`JobSpec::secret`].
pub const TOKEN_ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";

#[derive(Clone, Debug)]
pub struct ClaudeAdapter {
    program: PathBuf,
    store: PathBuf,
}

impl ClaudeAdapter {
    /// `program` is the `claude` binary. `store` is Claude Code's session
    /// store, normally [`ClaudeAdapter::default_store`].
    pub fn new(program: impl Into<PathBuf>, store: impl Into<PathBuf>) -> Self {
        ClaudeAdapter {
            program: program.into(),
            store: store.into(),
        }
    }

    /// `$HOME/.claude/projects`; `None` when `HOME` is unset or empty.
    pub fn default_store() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
        Some(PathBuf::from(home).join(".claude").join("projects"))
    }

    /// The prompt goes last, after `--`, so a prompt that starts with `-` is
    /// never read as a flag; options from `job.args` come before it.
    fn invocation(&self, job: &JobSpec, resume: Option<(&str, bool)>) -> Invocation {
        let mut args: Vec<OsString> = vec!["-p".into(), "--output-format".into(), "json".into()];
        if let Some((session, fork)) = resume {
            args.extend(["--resume".into(), session.into()]);
            if fork {
                args.push("--fork-session".into());
            }
        }
        if let Some(text) = job.instructions.as_deref().filter(|t| !t.trim().is_empty()) {
            args.extend(["--append-system-prompt".into(), text.into()]);
        }
        args.extend(job.args.iter().map(OsString::from));
        args.extend(["--".into(), job.prompt.as_str().into()]);
        Invocation {
            program: self.program.clone(),
            args,
            cwd: job.cwd.clone(),
            env: job
                .secret
                .iter()
                .map(|s| (TOKEN_ENV.into(), s.expose().into()))
                .collect(),
        }
    }
}

impl AgentAdapter for ClaudeAdapter {
    fn id(&self) -> AgentId {
        AgentId::Claude
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume: true,
            fork: true,
            sessions: true,
            cost: true,
            needs_input: true,
        }
    }

    fn start(&self, job: &JobSpec) -> Result<Invocation, AdapterError> {
        Ok(self.invocation(job, None))
    }

    fn resume(&self, job: &JobSpec, session: &str, fork: bool) -> Result<Invocation, AdapterError> {
        if !sessions::valid_id(session) {
            return Err(AdapterError::InvalidSessionId(session.to_owned()));
        }
        Ok(self.invocation(job, Some((session, fork))))
    }

    /// `usage.input_tokens` counts all input, cached or not, across models.
    fn parse(&self, stdout: &[u8], exit: ExitStatus) -> TurnOutcome {
        let stdout = String::from_utf8_lossy(stdout);
        let Some(out) = ResultMessage::find(&stdout) else {
            return TurnOutcome::failed(if exit.success() {
                "could not read claude output".to_owned()
            } else {
                format!("claude ended with {exit} and printed no result")
            });
        };
        let (marker, text) = split_status(out.result.as_deref().unwrap_or(""));
        let error = if out.is_error {
            Some(out.error_message())
        } else if !exit.success() {
            Some(format!("claude ended with {exit}"))
        } else {
            None
        };
        let state = match error {
            Some(_) => TurnState::Failed,
            None => marker.unwrap_or(TurnState::Done),
        };
        TurnOutcome {
            text,
            session_id: out.session_id.clone().filter(|s| !s.is_empty()),
            state,
            usage: out.usage(),
            error,
        }
    }

    /// Only sessions whose transcript records a working directory inside
    /// `repo` are listed; `repo` must be absolute.
    fn list_sessions(&self, repo: &Path, limit: usize) -> Vec<SessionInfo> {
        sessions::list(&self.store, repo, limit)
    }

    fn find_session(&self, repo: &Path, id: &str) -> Option<SessionInfo> {
        sessions::find(&self.store, repo, id)
    }
}

/// The fields read from the `result` object `claude -p --output-format json`
/// prints. Unknown fields are ignored, missing ones are `None`.
#[derive(Debug, Default, Deserialize)]
struct ResultMessage {
    result: Option<String>,
    session_id: Option<String>,
    #[serde(default)]
    is_error: bool,
    subtype: Option<String>,
    #[serde(default)]
    errors: Vec<serde_json::Value>,
    total_cost_usd: Option<f64>,
    #[serde(rename = "modelUsage")]
    model_usage: Option<BTreeMap<String, ModelUsage>>,
}

/// Session totals for one model. The result's `usage` object covers only
/// this run, so it is not read: its scope would not match the cost's.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ModelUsage {
    input_tokens: u64,
    cache_creation_input_tokens: u64,
    cache_read_input_tokens: u64,
    output_tokens: u64,
}

impl ResultMessage {
    /// The whole output as one object, or else the last line that is one:
    /// wrappers and hooks can print log lines before the result.
    fn find(stdout: &str) -> Option<Self> {
        serde_json::from_str(stdout.trim()).ok().or_else(|| {
            stdout
                .lines()
                .rev()
                .map(str::trim)
                .filter(|l| l.starts_with('{'))
                .find_map(|l| serde_json::from_str(l).ok())
        })
    }

    fn error_message(&self) -> String {
        let errors: Vec<&str> = self.errors.iter().filter_map(|e| e.as_str()).collect();
        if !errors.is_empty() {
            return errors.join("; ");
        }
        match self.subtype.as_deref() {
            Some(s) if s != "success" => format!("claude reported {s}"),
            _ => "claude reported an error".to_owned(),
        }
    }

    fn usage(&self) -> Usage {
        let sum = |count: fn(&ModelUsage) -> u64| {
            let models = self.model_usage.as_ref().filter(|m| !m.is_empty())?;
            Some(models.values().map(count).sum())
        };
        Usage {
            cost_usd: self.total_cost_usd,
            input_tokens: sum(|m| {
                m.input_tokens + m.cache_creation_input_tokens + m.cache_read_input_tokens
            }),
            output_tokens: sum(|m| m.output_tokens),
            scope: UsageScope::Session,
        }
    }
}

/// The state a line names when it is a `STATUS:` marker, allowing the
/// Markdown emphasis models tend to wrap it in.
fn status_marker(line: &str) -> Option<TurnState> {
    let decoration = |c| matches!(c, '*' | '`' | '_');
    let rest = line
        .trim()
        .trim_matches(decoration)
        .trim()
        .strip_prefix("STATUS:")?;
    match rest
        .trim()
        .trim_matches(|c| decoration(c) || c == '.')
        .trim()
    {
        "DONE" => Some(TurnState::Done),
        "NEEDS_INPUT" => Some(TurnState::NeedsInput),
        "FAILED" => Some(TurnState::Failed),
        _ => None,
    }
}

/// The last `STATUS:` marker in `result`, and the text without that line.
fn split_status(result: &str) -> (Option<TurnState>, String) {
    let lines: Vec<&str> = result.lines().collect();
    match lines.iter().rposition(|l| status_marker(l).is_some()) {
        Some(i) => {
            let rest = [&lines[..i], &lines[i + 1..]].concat();
            (status_marker(lines[i]), rest.join("\n").trim().to_owned())
        }
        None => (None, result.trim().to_owned()),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;
    use crate::secrets::Secret;

    const DONE: &str = include_str!("../tests/fixtures/claude/v2.1.339/done.json");
    const MAX_TURNS: &str = include_str!("../tests/fixtures/claude/v2.1.339/error_max_turns.json");
    const RESUME: &str = include_str!("../tests/fixtures/claude/v2.1.339/resume.json");
    const FORK: &str = include_str!("../tests/fixtures/claude/v2.1.339/fork.json");

    fn ok() -> ExitStatus {
        ExitStatus::from_raw(0)
    }

    fn exit1() -> ExitStatus {
        ExitStatus::from_raw(1 << 8)
    }

    fn adapter() -> ClaudeAdapter {
        ClaudeAdapter::new("/bin/claude", "/nonexistent")
    }

    fn job() -> JobSpec {
        JobSpec {
            job_id: "j1".into(),
            agent: AgentId::Claude,
            cwd: "/repo".into(),
            prompt: "-fix it".into(),
            args: vec!["--model".into(), "opus".into()],
            instructions: None,
            secret: None,
        }
    }

    fn argv(inv: &Invocation) -> Vec<String> {
        inv.args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    const SID: &str = "0b4f5f31-1f03-4836-b128-4e408c5abec5";

    #[test]
    fn start_puts_the_prompt_after_all_options() {
        let inv = adapter().start(&job()).unwrap();
        assert_eq!(inv.program, Path::new("/bin/claude"));
        assert_eq!(inv.cwd, Path::new("/repo"));
        assert_eq!(
            argv(&inv),
            [
                "-p",
                "--output-format",
                "json",
                "--model",
                "opus",
                "--",
                "-fix it"
            ]
        );
        assert!(inv.env.is_empty());
    }

    #[test]
    fn resume_fork_instructions_and_token() {
        let job = JobSpec {
            instructions: Some("End with STATUS.".into()),
            secret: Some(Secret::new("tok-1").unwrap()),
            args: Vec::new(),
            ..job()
        };
        let inv = adapter().resume(&job, SID, false).unwrap();
        assert_eq!(
            argv(&inv),
            [
                "-p",
                "--output-format",
                "json",
                "--resume",
                SID,
                "--append-system-prompt",
                "End with STATUS.",
                "--",
                "-fix it"
            ]
        );
        assert_eq!(inv.env, [(TOKEN_ENV.into(), "tok-1".into())]);

        let inv = adapter().resume(&job, SID, true).unwrap();
        assert_eq!(argv(&inv)[3..6], ["--resume", SID, "--fork-session"]);
    }

    #[test]
    fn blank_instructions_are_not_passed() {
        let job = JobSpec {
            instructions: Some("  \n".into()),
            ..job()
        };
        let inv = adapter().start(&job).unwrap();
        assert!(!argv(&inv).contains(&"--append-system-prompt".to_string()));
    }

    #[test]
    fn resume_rejects_ids_that_are_not_session_ids() {
        for bad in ["", "../../etc/passwd", "abc", &format!("{SID}x")] {
            assert!(
                matches!(
                    adapter().resume(&job(), bad, false),
                    Err(AdapterError::InvalidSessionId(_))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn parses_a_real_successful_turn() {
        let out = adapter().parse(DONE.as_bytes(), ok());
        assert_eq!(out.state, TurnState::Done);
        assert_eq!(out.text, "hi");
        assert_eq!(
            out.session_id.as_deref(),
            Some("ac650524-ccbb-4e42-969e-3a9d5de58683")
        );
        assert_eq!(out.error, None);
        assert_eq!(
            out.usage,
            Usage {
                cost_usd: Some(0.00380767),
                input_tokens: Some(2 + 18525 + 9597),
                output_tokens: Some(13),
                scope: UsageScope::Session,
            }
        );
    }

    #[test]
    fn resumed_and_forked_turns_report_session_totals() {
        let first = adapter().parse(RESUME.as_bytes(), ok());
        assert_eq!(first.text, "two");
        assert_eq!(
            first.session_id.as_deref(),
            Some("9729d5fc-0b9e-41ba-81b7-47547fe0c6be")
        );
        assert_eq!(
            first.usage,
            Usage {
                cost_usd: Some(0.00633461),
                input_tokens: Some(4 + 25861 + 30363),
                output_tokens: Some(6),
                scope: UsageScope::Session,
            }
        );

        let fork = adapter().parse(FORK.as_bytes(), ok());
        assert_eq!(fork.text, "three");
        assert_ne!(fork.session_id, first.session_id);
        assert_eq!(fork.usage.cost_usd, Some(0.00665778));
        assert_eq!(fork.usage.output_tokens, Some(9));
    }

    #[test]
    fn parses_a_real_turn_limit_failure() {
        let out = adapter().parse(MAX_TURNS.as_bytes(), exit1());
        assert_eq!(out.state, TurnState::Failed);
        assert_eq!(
            out.error.as_deref(),
            Some("Reached maximum number of turns (1)")
        );
        assert_eq!(
            out.session_id.as_deref(),
            Some("7c7c6d21-c8a9-4698-be4a-0381b95b0f3f")
        );
        assert_eq!(out.text, "");
        assert!(out.usage.cost_usd.is_some());
    }

    #[test]
    fn status_marker_sets_the_state_and_is_removed() {
        let result = |text: &str| {
            serde_json::json!({"type": "result", "result": text, "session_id": SID}).to_string()
        };
        let out = adapter().parse(
            result("Which env?\n\n**STATUS: NEEDS_INPUT**\n").as_bytes(),
            ok(),
        );
        assert_eq!(
            (out.state, out.text.as_str()),
            (TurnState::NeedsInput, "Which env?")
        );

        let out = adapter().parse(result("tests fail\nSTATUS: FAILED.").as_bytes(), ok());
        assert_eq!((out.state, out.error), (TurnState::Failed, None));

        let out = adapter().parse(result("answered\nno marker").as_bytes(), ok());
        assert_eq!(
            (out.state, out.text.as_str()),
            (TurnState::Done, "answered\nno marker")
        );
    }

    #[test]
    fn split_status_takes_the_last_marker_only() {
        assert_eq!(
            split_status("STATUS: DONE\nx\n`STATUS: FAILED`"),
            (Some(TurnState::Failed), "STATUS: DONE\nx".into())
        );
        assert_eq!(
            split_status("STATUS: MAYBE"),
            (None, "STATUS: MAYBE".into())
        );
        assert_eq!(split_status("  "), (None, String::new()));
    }

    #[test]
    fn unreadable_or_failed_runs_become_failed_outcomes() {
        let out = adapter().parse(b"", exit1());
        assert_eq!(out.state, TurnState::Failed);
        assert!(out.error.unwrap().contains("printed no result"));

        let out = adapter().parse(b"garbage", ok());
        assert_eq!(out.error.as_deref(), Some("could not read claude output"));

        let out = adapter().parse(
            br#"{"result":"partial\nSTATUS: DONE","session_id":"s"}"#,
            exit1(),
        );
        assert_eq!(out.state, TurnState::Failed);
        assert_eq!(out.text, "partial");
        assert_eq!(out.session_id.as_deref(), Some("s"));

        let out = adapter().parse(
            br#"{"is_error":true,"subtype":"error_during_execution"}"#,
            ok(),
        );
        assert_eq!(
            out.error.as_deref(),
            Some("claude reported error_during_execution")
        );
    }

    #[test]
    fn log_lines_before_the_result_are_skipped() {
        let stdout = format!("warn: hook ran\n{{not json\n{}", DONE.trim());
        let out = adapter().parse(stdout.as_bytes(), ok());
        assert_eq!(out.state, TurnState::Done);
        assert_eq!(out.text, "hi");
    }

    #[test]
    fn missing_usage_reports_none() {
        let out = adapter().parse(br#"{"result":"x"}"#, ok());
        assert_eq!(
            out.usage,
            Usage {
                scope: UsageScope::Session,
                ..Usage::default()
            }
        );
        assert_eq!(out.session_id, None);
    }
}
