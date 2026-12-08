# Claude Code `-p --output-format json` fixtures

One folder per Claude Code version. Each `.json` file is the stdout of one
`claude -p --output-format json` run, recorded live with `--model haiku`; the
`credential_expires_at` field is removed.

| File | Run |
| --- | --- |
| `done.json` | New session, answer ends with `STATUS: DONE` |
| `error_max_turns.json` | `--max-turns 1` on a prompt that needs two tool calls; exits 1 |
| `resume.json` | Second turn of a session with `--resume` |
| `fork.json` | Third turn with `--resume <id> --fork-session` |

`resume.json` and `fork.json` show that `total_cost_usd` and `modelUsage` are
session totals (a fork includes the turns it copied), while `usage` covers
only the run.
