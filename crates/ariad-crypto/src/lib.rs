//! Ariad crypto core: message envelope, device identity keys and org content
//! key wrapping. Shared test vectors live in `vectors/` at the repo root.
//!
//! # Envelope
//!
//! A sealed frame body is the JSON of a [`Message`](ariad_protocol::Message),
//! gzip-compressed, then encrypted with AES-256-GCM under the organization
//! content key named by the frame's `key_version`:
//!
//! ```text
//! envelope = base64(0x02 || nonce[12] || AES-256-GCM(key, nonce, gzip(json), aad))
//! ```
//!
//! The AAD binds every clear routing field of the frame (see [`aad`]), so a
//! gateway that changes the id, timestamp, org, sender, recipient, job, kind
//! or key version makes the envelope fail to open.
//!
//! Receivers [`open`] a frame, drop it silently on any error, then pass its id
//! and timestamp to a [`ReplayGuard`] before acting on it.

mod envelope;
mod key;
mod replay;

pub use envelope::{
    ENVELOPE_VERSION, Header, MAX_PLAINTEXT, NONCE_LEN, OpenError, SealError, aad, open, seal,
    seal_with_nonce,
};
pub use key::{ContentKey, KEY_LEN, Keyring};
pub use replay::{Replay, ReplayGuard};
