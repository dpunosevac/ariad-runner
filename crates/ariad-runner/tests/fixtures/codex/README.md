# Codex `exec --json` fixtures

One folder per Codex CLI version. Each `.jsonl` file is the stdout of one
`codex exec --json` run.

The `v0.174.0` files are hand-written against that release's event schema
(`codex-rs/exec/src/exec_events.rs` at tag `rust-v0.174.0`), not recorded from
a live run. Replace them with recorded output when one is available.
