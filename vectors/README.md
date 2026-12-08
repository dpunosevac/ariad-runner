# Test vectors

JSON vectors for the protocol and crypto core. The Rust crates and the TypeScript crypto core in the apps must both pass the same files.

| File | Covers |
| --- | --- |
| `protocol-v2.json` | Protocol v2 frames and messages. `frames` must parse and re-serialize to the same JSON value, and each `message` must match its frame; `invalid_frames` and `invalid_messages` must be rejected; `mismatched_messages` must fail the frame/message check. Sealed bodies are placeholders, not real envelopes. |
| `envelope-v2.json` | Envelope encryption of sealed frame bodies. Every `sealed` frame must open with `keys` to its `message`, and its AAD must equal `aad` (hex); entries whose `source` is your language must re-seal byte for byte from `nonce`. Every `tampered` frame parses but must fail to open. `replay` steps run in order against one replay guard. |

Regenerate the envelope vectors from the sealed frames in `protocol-v2.json` with `REGEN_VECTORS=1 cargo test -p ariad-crypto --test vectors -- --ignored`; this keeps entries sealed by TypeScript. Refresh the TypeScript-sealed entry with `EMIT_TS_VECTOR=1 node --test test/crypto.test.ts` from `ts/`.
