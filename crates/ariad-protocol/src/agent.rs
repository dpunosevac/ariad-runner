use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// The coding agent a job runs with.
///
/// The snake_case name (`claude`, `codex`) is the only spelling used on the
/// wire, in runner config and in stored records. New agents arrive as new
/// variants, so matches outside this crate need a wildcard arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AgentId {
    /// Claude Code.
    Claude,
    /// OpenAI Codex CLI.
    Codex,
}

impl AgentId {
    /// Every agent this protocol version knows, in a stable order.
    pub const ALL: &'static [AgentId] = &[AgentId::Claude, AgentId::Codex];

    /// The wire and config name.
    pub const fn as_str(self) -> &'static str {
        match self {
            AgentId::Claude => "claude",
            AgentId::Codex => "codex",
        }
    }
}

impl fmt::Display for AgentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A name that matches no [`AgentId`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownAgent(pub String);

impl fmt::Display for UnknownAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown agent `{}`", self.0)
    }
}

impl std::error::Error for UnknownAgent {}

impl FromStr for AgentId {
    type Err = UnknownAgent;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        AgentId::ALL
            .iter()
            .copied()
            .find(|a| a.as_str() == s)
            .ok_or_else(|| UnknownAgent(s.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serde_name_matches_as_str() {
        for &a in AgentId::ALL {
            let json = serde_json::to_string(&a).unwrap();
            assert_eq!(json, format!("\"{}\"", a.as_str()));
            assert_eq!(serde_json::from_str::<AgentId>(&json).unwrap(), a);
            assert_eq!(a.as_str().parse::<AgentId>().unwrap(), a);
            assert_eq!(a.to_string(), a.as_str());
        }
    }

    #[test]
    fn unknown_name_is_rejected() {
        assert!(serde_json::from_str::<AgentId>("\"gemini\"").is_err());
        assert!(serde_json::from_str::<AgentId>("\"Claude\"").is_err());
        assert_eq!(
            "gemini".parse::<AgentId>(),
            Err(UnknownAgent("gemini".into()))
        );
    }
}
