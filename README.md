# ariad-runner

The open-source half of Ariad: the runner that executes AI coding agents (Claude Code, Codex CLI) on your own machines, plus everything it needs to talk to the Ariad apps and services.

| Crate | What it is |
| --- | --- |
| `crates/ariad-runner` | The `ariad` CLI and daemon |
| `crates/ariad-protocol` | Protocol v2 frame and message types |
| `crates/ariad-crypto` | Envelope encryption, device keys, content key wrapping |
| `ts` | `@ariad/protocol`: TypeScript mirror of `ariad-protocol` for the apps, and of the `ariad-crypto` envelope as `@ariad/protocol/crypto` |
| `vectors` | JSON vectors both languages must pass |

The hosted services and apps consume `ariad-protocol` and `@ariad/protocol` from a git tag of this repo (`vX.Y.Z`), and later from crates.io and npm:

```toml
ariad-protocol = { git = "https://github.com/dpunosevac/ariad-runner", tag = "vX.Y.Z" }
```

```sh
pnpm add 'github:dpunosevac/ariad-runner#vX.Y.Z&path:/ts'
```

`@ariad/protocol` ships TypeScript source, so it must go through the consumer's compiler or bundler (tsc, Metro); Node will not strip types inside `node_modules`.

## Build

```sh
cargo build --workspace
cargo test --workspace
(cd ts && pnpm install && pnpm typecheck && pnpm test)
```

## License

Apache-2.0, see [LICENSE](LICENSE).
