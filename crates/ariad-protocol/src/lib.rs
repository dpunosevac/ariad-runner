//! Ariad protocol v2: frame and message types shared by the runner, the hosted
//! services and the apps.

mod agent;

pub use agent::{AgentId, UnknownAgent};

/// Value of the `v` field in every frame.
pub const PROTOCOL_VERSION: u8 = 2;
