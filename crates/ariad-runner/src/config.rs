//! Per-repo runner settings.
//!
//! ```toml
//! [repos]
//! api = { path = "~/code/api", agents = ["claude", "codex"], args = { claude = ["--model", "opus"] } }
//! ```
//!
//! The first entry of `agents` is the repo's default; a job may pick any other
//! listed agent, and an agent that is not listed is refused. `args` are extra
//! CLI arguments per agent, since flags differ between agents.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ariad_protocol::AgentId;
use serde::Deserialize;

/// Repos by id. The id is the label the apps show and send in `run`.
pub type Repos = BTreeMap<String, RepoConfig>;

/// One repo's settings, validated on load.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawRepoConfig")]
pub struct RepoConfig {
    path: PathBuf,
    agents: Vec<AgentId>,
    args: BTreeMap<AgentId, Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRepoConfig {
    path: PathBuf,
    agents: Vec<AgentId>,
    #[serde(default)]
    args: BTreeMap<AgentId, Vec<String>>,
}

impl TryFrom<RawRepoConfig> for RepoConfig {
    type Error = ConfigError;

    fn try_from(raw: RawRepoConfig) -> Result<Self, Self::Error> {
        RepoConfig::new(raw.path, raw.agents, raw.args)
    }
}

impl RepoConfig {
    /// Fails when `agents` is empty or repeats an agent, or when `args` names
    /// an agent missing from `agents`.
    pub fn new(
        path: impl Into<PathBuf>,
        agents: Vec<AgentId>,
        args: BTreeMap<AgentId, Vec<String>>,
    ) -> Result<Self, ConfigError> {
        if agents.is_empty() {
            return Err(ConfigError::NoAgents);
        }
        for (i, a) in agents.iter().enumerate() {
            if agents[..i].contains(a) {
                return Err(ConfigError::DuplicateAgent(*a));
            }
        }
        if let Some(a) = args.keys().find(|a| !agents.contains(a)) {
            return Err(ConfigError::ArgsForUnlistedAgent(*a));
        }
        Ok(RepoConfig {
            path: path.into(),
            agents,
            args,
        })
    }

    /// The repo folder as written in the config; `~` is not expanded here.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Allowed agents, default first. Never empty.
    pub fn agents(&self) -> &[AgentId] {
        &self.agents
    }

    pub fn default_agent(&self) -> AgentId {
        self.agents[0]
    }

    /// The agent a job runs with: the requested one if listed, else the
    /// default when none was requested.
    pub fn resolve_agent(&self, requested: Option<AgentId>) -> Result<AgentId, AgentRefused> {
        match requested {
            None => Ok(self.default_agent()),
            Some(a) if self.agents.contains(&a) => Ok(a),
            Some(a) => Err(AgentRefused {
                agent: a,
                allowed: self.agents.clone(),
            }),
        }
    }

    /// Extra CLI arguments for `agent`; empty when none are configured.
    pub fn args_for(&self, agent: AgentId) -> &[String] {
        self.args.get(&agent).map_or(&[], Vec::as_slice)
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("`agents` must list at least one agent")]
    NoAgents,
    #[error("`agents` lists {0} more than once")]
    DuplicateAgent(AgentId),
    #[error("`args` has an entry for {0}, which is not in `agents`")]
    ArgsForUnlistedAgent(AgentId),
}

/// A job asked for an agent its repo does not allow.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("agent {agent} is not enabled for this repo (allowed: {})", list(.allowed))]
pub struct AgentRefused {
    pub agent: AgentId,
    pub allowed: Vec<AgentId>,
}

fn list(agents: &[AgentId]) -> String {
    agents
        .iter()
        .map(|a| a.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct File {
        repos: Repos,
    }

    fn parse(toml_text: &str) -> Result<Repos, toml::de::Error> {
        toml::from_str::<File>(toml_text).map(|f| f.repos)
    }

    #[test]
    fn spec_example_parses() {
        let repos = parse(
            r#"
            [repos]
            api = { path = "~/code/api", agents = ["claude", "codex"], args = { codex = ["--model", "o4"] } }
            web = { path = "/srv/web", agents = ["codex"] }
            "#,
        )
        .unwrap();

        let api = &repos["api"];
        assert_eq!(api.path(), std::path::Path::new("~/code/api"));
        assert_eq!(api.agents(), [AgentId::Claude, AgentId::Codex]);
        assert_eq!(api.default_agent(), AgentId::Claude);
        assert_eq!(api.args_for(AgentId::Codex), ["--model", "o4"]);
        assert!(api.args_for(AgentId::Claude).is_empty());

        assert_eq!(repos["web"].default_agent(), AgentId::Codex);
    }

    #[test]
    fn first_agent_is_default_and_unlisted_is_refused() {
        let repo = RepoConfig::new("/r", vec![AgentId::Codex], BTreeMap::new()).unwrap();
        assert_eq!(repo.resolve_agent(None), Ok(AgentId::Codex));
        assert_eq!(repo.resolve_agent(Some(AgentId::Codex)), Ok(AgentId::Codex));
        let err = repo.resolve_agent(Some(AgentId::Claude)).unwrap_err();
        assert_eq!(err.agent, AgentId::Claude);
        assert_eq!(
            err.to_string(),
            "agent claude is not enabled for this repo (allowed: codex)"
        );
    }

    #[test]
    fn invalid_configs_are_rejected() {
        let cases = [
            (
                r#"path = "/r"
                agents = []"#,
                "at least one agent",
            ),
            (
                r#"path = "/r"
                agents = ["claude", "claude"]"#,
                "more than once",
            ),
            (
                r#"path = "/r"
                agents = ["claude"]
                args = { codex = ["-x"] }"#,
                "not in `agents`",
            ),
            (
                r#"path = "/r"
                agents = ["gemini"]"#,
                "gemini",
            ),
            (r#"path = "/r""#, "agents"),
            (
                r#"path = "/r"
                agents = ["claude"]
                agent = "codex""#,
                "unknown field",
            ),
        ];
        for (body, expected) in cases {
            let err = parse(&format!("[repos.x]\n{body}"))
                .unwrap_err()
                .to_string();
            assert!(err.contains(expected), "{body:?}: {err}");
        }
    }
}
