//! Per-agent credentials, such as a long-lived Claude Code token.
//!
//! The runner reads an agent's secret for every turn, so a stored or removed
//! secret applies to the next job without a restart. Adapters receive it in
//! [`JobSpec::secret`](crate::adapter::JobSpec::secret) and decide how the
//! agent gets it (usually an environment variable); they never read a store.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;

use ariad_protocol::AgentId;

/// A credential for one agent. `Debug` never prints the value.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Trims surrounding whitespace; fails when nothing is left or the value
    /// contains whitespace, which a pasted token never does.
    pub fn new(value: &str) -> Result<Self, SecretError> {
        let value = value.trim();
        if value.is_empty() || value.chars().any(char::is_whitespace) {
            return Err(SecretError::Invalid);
        }
        Ok(Secret(value.to_owned()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Where the runner keeps agent secrets, one per agent.
pub trait SecretStore: Send + Sync {
    /// `Ok(None)` when no secret is stored for `agent`.
    fn get(&self, agent: AgentId) -> Result<Option<Secret>, SecretError>;

    /// Stores `secret` for `agent`, replacing any earlier one.
    fn set(&self, agent: AgentId, secret: &Secret) -> Result<(), SecretError>;

    /// Removes the secret for `agent`; `Ok(false)` when none was stored.
    fn remove(&self, agent: AgentId) -> Result<bool, SecretError>;
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("secret is empty or contains whitespace")]
    Invalid,
    #[error("this platform has no secret store")]
    Unsupported,
    #[error("secret store: {0}")]
    Store(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// A store that holds nothing: agents run with their own login.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoSecrets;

impl SecretStore for NoSecrets {
    fn get(&self, _: AgentId) -> Result<Option<Secret>, SecretError> {
        Ok(None)
    }

    fn set(&self, _: AgentId, _: &Secret) -> Result<(), SecretError> {
        Err(SecretError::Unsupported)
    }

    fn remove(&self, _: AgentId) -> Result<bool, SecretError> {
        Ok(false)
    }
}

/// A store in process memory, lost on exit.
#[derive(Debug, Default)]
pub struct MemorySecrets(Mutex<BTreeMap<AgentId, Secret>>);

impl SecretStore for MemorySecrets {
    fn get(&self, agent: AgentId) -> Result<Option<Secret>, SecretError> {
        Ok(self.lock().get(&agent).cloned())
    }

    fn set(&self, agent: AgentId, secret: &Secret) -> Result<(), SecretError> {
        self.lock().insert(agent, secret.clone());
        Ok(())
    }

    fn remove(&self, agent: AgentId) -> Result<bool, SecretError> {
        Ok(self.lock().remove(&agent).is_some())
    }
}

impl MemorySecrets {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<AgentId, Secret>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// This machine's secret store: the login Keychain on macOS. Other platforms
/// have none yet, so agents there use their own login.
pub fn os_store() -> Box<dyn SecretStore> {
    #[cfg(target_os = "macos")]
    {
        Box::new(Keychain::default())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Box::new(NoSecrets)
    }
}

#[cfg(target_os = "macos")]
pub use keychain::Keychain;

#[cfg(target_os = "macos")]
mod keychain {
    use std::io::Write;
    use std::process::{Command, Output, Stdio};

    use ariad_protocol::AgentId;

    use super::{Secret, SecretError, SecretStore};

    const SECURITY: &str = "/usr/bin/security";
    /// `security` exits with this when the item does not exist (errSecItemNotFound).
    const NOT_FOUND: i32 = 44;

    /// Generic passwords in the login Keychain, one per agent, under one service.
    #[derive(Clone, Debug)]
    pub struct Keychain {
        service: String,
    }

    impl Default for Keychain {
        fn default() -> Self {
            Keychain::new("ariad")
        }
    }

    impl Keychain {
        /// `service` must not contain whitespace: it is written into a
        /// `security -i` command line.
        pub fn new(service: impl Into<String>) -> Self {
            let service = service.into();
            assert!(
                !service.is_empty() && !service.chars().any(char::is_whitespace),
                "Keychain service must be one word"
            );
            Keychain { service }
        }

        fn account(agent: AgentId) -> String {
            format!("agent-token.{agent}")
        }
    }

    impl SecretStore for Keychain {
        fn get(&self, agent: AgentId) -> Result<Option<Secret>, SecretError> {
            let out = Command::new(SECURITY)
                .args(["find-generic-password", "-s", &self.service, "-a"])
                .arg(Self::account(agent))
                .arg("-w")
                .stdin(Stdio::null())
                .output()?;
            if out.status.code() == Some(NOT_FOUND) {
                return Ok(None);
            }
            check(&out)?;
            let value = String::from_utf8(out.stdout)
                .map_err(|_| SecretError::Store("stored secret is not UTF-8".into()))?;
            Secret::new(&value).map(Some)
        }

        /// The value goes to `security -i` on stdin, so it never appears in a
        /// process argument list; hex (`-X`) keeps it one word.
        fn set(&self, agent: AgentId, secret: &Secret) -> Result<(), SecretError> {
            let mut child = Command::new(SECURITY)
                .arg("-i")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()?;
            let mut stdin = child.stdin.take().expect("piped stdin");
            writeln!(
                stdin,
                "add-generic-password -U -s {} -a {} -X {}",
                self.service,
                Self::account(agent),
                hex(secret.expose().as_bytes())
            )?;
            drop(stdin);
            let out = child.wait_with_output()?;
            check(&out)
        }

        fn remove(&self, agent: AgentId) -> Result<bool, SecretError> {
            let out = Command::new(SECURITY)
                .args(["delete-generic-password", "-s", &self.service, "-a"])
                .arg(Self::account(agent))
                .stdin(Stdio::null())
                .output()?;
            if out.status.code() == Some(NOT_FOUND) {
                return Ok(false);
            }
            check(&out)?;
            Ok(true)
        }
    }

    fn check(out: &Output) -> Result<(), SecretError> {
        if out.status.success() {
            return Ok(());
        }
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(SecretError::Store(if msg.is_empty() {
            format!("{SECURITY} exited with {}", out.status)
        } else {
            msg
        }))
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn hex_encodes_lowercase() {
            assert_eq!(hex(b"\x00\xffAz"), "00ff417a");
        }

        #[test]
        fn missing_item_reads_as_none() {
            let kc = Keychain::new("ariad-test-missing-0f3c9a");
            assert!(kc.get(AgentId::Claude).unwrap().is_none());
            assert!(!kc.remove(AgentId::Claude).unwrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_is_trimmed_validated_and_redacted() {
        let s = Secret::new("  sk-abc\n").unwrap();
        assert_eq!(s.expose(), "sk-abc");
        assert_eq!(format!("{s:?}"), "Secret(..)");
        for bad in ["", "  \n", "a b", "a\tb"] {
            assert!(
                matches!(Secret::new(bad), Err(SecretError::Invalid)),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn memory_store_keeps_one_secret_per_agent() {
        let store = MemorySecrets::default();
        let a = Secret::new("a").unwrap();
        store.set(AgentId::Claude, &a).unwrap();
        assert_eq!(store.get(AgentId::Claude).unwrap(), Some(a));
        assert_eq!(store.get(AgentId::Codex).unwrap(), None);
        assert!(store.remove(AgentId::Claude).unwrap());
        assert!(!store.remove(AgentId::Claude).unwrap());
    }
}
