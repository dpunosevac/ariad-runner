# ariad-runner

The open-source half of Ariad: the runner that executes AI coding agents (Claude Code, Codex CLI) on your own machines, plus everything it needs to talk to the Ariad apps and services.

| Crate | What it is |
| --- | --- |
| `crates/ariad-runner` | The `ariad` CLI and daemon |
| `crates/ariad-protocol` | Protocol v2 frame and message types |
| `crates/ariad-crypto` | Envelope encryption, device keys, content key wrapping |

The hosted services and apps consume `ariad-protocol` from a git tag of this repo (`vX.Y.Z`), and later from crates.io.

## Build

```sh
cargo build --workspace
cargo test --workspace
```

## License

Apache-2.0, see [LICENSE](LICENSE).
