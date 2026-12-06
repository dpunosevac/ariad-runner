# ariad-protocol

Protocol v2 frame and message types. The TypeScript mirror is in [`ts/`](../../ts), and both are tested against [`vectors/protocol-v2.json`](../../vectors/protocol-v2.json).

## Frame

```
{ v: 2, id, ts, org, from_device?, to, job?, kind, key_version?, body }
```

| Field | Meaning |
| --- | --- |
| `v` | Always `2`. Any other value is rejected. |
| `id` | 128 random bits, lowercase hex. Receivers reject repeats. |
| `ts` | Unix seconds. |
| `org` | Organization id. |
| `from_device` | Sending device. Absent on frames from the gateway or the job & session service. |
| `to` | `{"device": id}` (one app device), `{"runner": id}` (one runner), `"org"` (every app device of the org) or `"service"` (the job & session service). |
| `job` | `{job, turn?}` in clear, so the job & session service can store a turn before the gateway acks it. Required on `run` and `reply` (with `turn`) and on `cancel` (without `turn`), absent on every other kind. |
| `kind` | One of the kinds below. |
| `key_version` | Content key version of a sealed body. Present exactly when the body is sealed. |
| `body` | Sealed kinds: the base64 envelope from the crypto core, whose plaintext is the message JSON. Clear kinds: the body object. |

## Kinds

| Direction | Kind | Body | Sent to |
| --- | --- | --- | --- |
| App → runner | `run`, `reply`, `cancel`, `fetch_result`, `sessions`, `adopt`, `move_session` | sealed | runner |
| Runner → app | `status`, `result`, `session_list`, `hello` | sealed | device or org |
| Runner → runner | `session_bundle` | sealed | runner |
| Gateway → any | `presence` | clear | device or org |
| Gateway or recipient → any | `ack` (`stored` from the gateway, `received` from the recipient) | clear | any |
| Gateway → device | `error` | clear | device or runner |
| Device → job & session service | `sync`, `upload` (runners only) | clear, `upload` holds sealed blobs | service |
| Job & session service → device | `sync_result` (stored frames after the cursor) | clear | device or runner |

The plaintext of a sealed body repeats `kind`. After opening it, receivers call `Frame::check_message` (`checkMessage` in TypeScript), which checks the kind and, for `run`, `reply` and `cancel`, the job and turn against the clear `job` field, and drop the frame if it fails.

On the wire, optional fields are omitted when absent; lists and booleans are always present.

## Changing the protocol

Change the Rust types, the TypeScript mirror and the vectors in the same commit. A change that old peers cannot read bumps `v`.
