use std::collections::{BTreeSet, HashSet};

use ariad_protocol::Timestamp;

/// Why a frame was rejected as a replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Replay {
    #[error("message id already seen")]
    Repeat,
    #[error("timestamp is older than the replay window")]
    Stale,
    #[error("timestamp is too far in the future")]
    Future,
}

/// Rejects frames whose message id was already accepted.
///
/// An id is remembered until its frame's timestamp falls out of the window,
/// and frames older than the window are rejected outright, so memory stays
/// bounded by the traffic of one window. Frames delivered late by the job &
/// session service must still fall inside `max_age`.
///
/// Check only frames that opened: the id and timestamp are bound into the
/// envelope's AAD, so they are authentic only after [`crate::open`] succeeds.
#[derive(Debug, Clone)]
pub struct ReplayGuard {
    max_age: i64,
    max_skew: i64,
    seen: HashSet<String>,
    by_ts: BTreeSet<(Timestamp, String)>,
}

impl ReplayGuard {
    /// `max_age`: how old, in seconds, a frame may be. `max_skew`: how far
    /// ahead of the local clock a sender's clock may run.
    pub fn new(max_age: i64, max_skew: i64) -> ReplayGuard {
        ReplayGuard {
            max_age,
            max_skew,
            seen: HashSet::new(),
            by_ts: BTreeSet::new(),
        }
    }

    /// Accepts and remembers `id`, or says why the frame is a replay. `now` is
    /// the local Unix time in seconds.
    pub fn check(&mut self, id: &str, ts: Timestamp, now: Timestamp) -> Result<(), Replay> {
        let oldest = now.saturating_sub(self.max_age);
        while let Some((t, _)) = self.by_ts.first() {
            if *t >= oldest {
                break;
            }
            let (_, old) = self.by_ts.pop_first().expect("first exists");
            self.seen.remove(&old);
        }
        if ts < oldest {
            return Err(Replay::Stale);
        }
        if ts > now.saturating_add(self.max_skew) {
            return Err(Replay::Future);
        }
        if !self.seen.insert(id.to_owned()) {
            return Err(Replay::Repeat);
        }
        self.by_ts.insert((ts, id.to_owned()));
        Ok(())
    }

    /// Number of ids currently remembered.
    pub fn len(&self) -> usize {
        self.seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_and_pruning() {
        let mut g = ReplayGuard::new(600, 60);
        assert_eq!(g.check("a", 1000, 1000), Ok(()));
        assert_eq!(g.check("a", 1000, 1000), Err(Replay::Repeat));
        assert_eq!(g.check("b", 399, 1000), Err(Replay::Stale));
        assert_eq!(g.check("b", 400, 1000), Ok(()));
        assert_eq!(g.check("c", 1061, 1000), Err(Replay::Future));
        assert_eq!(g.check("c", 1060, 1000), Ok(()));
        assert_eq!(g.len(), 3);
        // At now = 1599, "a" (ts 1000) is still inside the window, "b" is not.
        assert_eq!(g.check("d", 1599, 1599), Ok(()));
        assert_eq!(g.len(), 3);
        assert_eq!(g.check("a", 1000, 1599), Err(Replay::Repeat));
        // Once "a" ages out it is forgotten, and its frame is stale anyway.
        assert_eq!(g.check("a", 1000, 1700), Err(Replay::Stale));
        assert_eq!(g.len(), 1);
    }

    #[test]
    fn rejected_frames_are_not_remembered() {
        let mut g = ReplayGuard::new(600, 60);
        assert_eq!(g.check("a", 5000, 1000), Err(Replay::Future));
        assert!(g.is_empty());
        assert_eq!(g.check("a", 1000, 1000), Ok(()));
    }
}
