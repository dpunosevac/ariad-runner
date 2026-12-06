// TypeScript mirror of the ariad-protocol crate (crates/ariad-protocol).
// The two must accept and produce the same JSON: both are tested against
// vectors/protocol-v2.json at the repo root.

import { z } from "zod";

export const PROTOCOL_VERSION = 2;

const U8 = z.int().min(0).max(255);
const U32 = z.uint32();
const U64 = z.int().min(0);
/** Unix time in seconds. */
const Timestamp = z.int();

// ---------------------------------------------------------------- kinds

export const SEALED_KINDS = [
  // App -> runner.
  "run",
  "reply",
  "cancel",
  "fetch_result",
  "sessions",
  "adopt",
  "move_session",
  // Runner -> app.
  "status",
  "result",
  "session_list",
  "hello",
  // Runner -> runner.
  "session_bundle",
] as const;

export const CLEAR_KINDS = [
  // Gateway -> any.
  "presence",
  "ack",
  "error",
  // Device <-> job & session service.
  "sync",
  "sync_result",
  "upload",
] as const;

export const KINDS = [...SEALED_KINDS, ...CLEAR_KINDS] as const;

export const Kind = z.enum(KINDS);
export type Kind = z.infer<typeof Kind>;
export type SealedKind = (typeof SEALED_KINDS)[number];
export type ClearKind = (typeof CLEAR_KINDS)[number];

export function isSealedKind(kind: Kind): kind is SealedKind {
  return (SEALED_KINDS as readonly string[]).includes(kind);
}

/**
 * Who may send a kind. The frame only shows whether a device or the server
 * sent it; the gateway knows which kind of device is on each connection.
 */
export type Sender = "app" | "runner" | "device" | "server" | "any";

export function senderOf(kind: Kind): Sender {
  switch (kind) {
    case "run":
    case "reply":
    case "cancel":
    case "fetch_result":
    case "sessions":
    case "adopt":
    case "move_session":
      return "app";
    case "status":
    case "result":
    case "session_list":
    case "hello":
    case "session_bundle":
    case "upload":
      return "runner";
    case "sync":
      return "device";
    case "presence":
    case "error":
    case "sync_result":
      return "server";
    case "ack":
      return "any";
  }
}

// ---------------------------------------------------------------- addressing

/**
 * `{device}`: one app device (phone or web). `{runner}`: one runner.
 * `"org"`: every app device of the frame's organization. `"service"`: the
 * job & session service, reached through the gateway.
 */
export const Address = z.union([
  z.literal("org"),
  z.literal("service"),
  z.strictObject({ device: z.string() }),
  z.strictObject({ runner: z.string() }),
]);
export type Address = z.infer<typeof Address>;

export function accepts(kind: Kind, to: Address): boolean {
  const device = typeof to === "object" && "device" in to;
  const runner = typeof to === "object" && "runner" in to;
  switch (kind) {
    case "run":
    case "reply":
    case "cancel":
    case "fetch_result":
    case "sessions":
    case "adopt":
    case "move_session":
    case "session_bundle":
      return runner;
    case "status":
    case "result":
    case "session_list":
    case "hello":
    case "presence":
      return device || to === "org";
    case "error":
    case "sync_result":
      return device || runner;
    case "sync":
    case "upload":
      return to === "service";
    case "ack":
      return true;
  }
}

/**
 * Job and turn a request belongs to, in clear so the job & session service
 * can store the turn before the gateway acks it.
 */
export const JobRef = z.object({
  job: z.string(),
  turn: U32.optional(),
});
export type JobRef = z.infer<typeof JobRef>;

// ---------------------------------------------------------------- sealed messages

/** The coding agent a job runs with. Mirrors `AgentId` in the crate. */
export const AgentId = z.enum(["claude", "codex"]);
export type AgentId = z.infer<typeof AgentId>;

export const State = z.enum([
  "queued",
  "started",
  "needs_input",
  "done",
  "failed",
  "cancelled",
  "busy_rejected",
]);
export type State = z.infer<typeof State>;

/** Ciphertext bytes carried with a message: inline base64, or in object storage. */
export const Blob = z.discriminatedUnion("type", [
  z.object({ type: z.literal("inline"), data: z.string() }),
  z.object({
    type: z.literal("stored"),
    key: z.string(),
    size: U64,
    sha256: z.string(),
  }),
]);
export type Blob = z.infer<typeof Blob>;

export const Run = z.object({
  kind: z.literal("run"),
  job: z.string(),
  turn: U32,
  repo: z.string(),
  /** Absent means the repo's default agent. */
  agent: AgentId.optional(),
  prompt: z.string(),
});
export type Run = z.infer<typeof Run>;

export const Reply = z.object({
  kind: z.literal("reply"),
  job: z.string(),
  turn: U32,
  text: z.string(),
});
export type Reply = z.infer<typeof Reply>;

export const Cancel = z.object({
  kind: z.literal("cancel"),
  job: z.string(),
});
export type Cancel = z.infer<typeof Cancel>;

export const FetchResult = z.object({
  kind: z.literal("fetch_result"),
  job: z.string(),
  /** Absent means the latest turn. */
  turn: U32.optional(),
});
export type FetchResult = z.infer<typeof FetchResult>;

export const SessionsQuery = z.object({
  kind: z.literal("sessions"),
  repo: z.string().optional(),
  agent: AgentId.optional(),
  limit: U32.optional(),
});
export type SessionsQuery = z.infer<typeof SessionsQuery>;

export const Adopt = z.object({
  kind: z.literal("adopt"),
  job: z.string(),
  repo: z.string(),
  agent: AgentId,
  session_id: z.string(),
  fork: z.boolean(),
});
export type Adopt = z.infer<typeof Adopt>;

export const MoveSession = z.object({
  kind: z.literal("move_session"),
  job: z.string(),
  /** Device id of the target runner. */
  target: z.string(),
  /** Absent means the same repo id as the source. */
  target_repo: z.string().optional(),
  fork: z.boolean(),
  /** Paths, relative to the repo, left out of the files snapshot. */
  exclude: z.array(z.string()),
});
export type MoveSession = z.infer<typeof MoveSession>;

export const Status = z.object({
  kind: z.literal("status"),
  job: z.string(),
  repo: z.string(),
  agent: AgentId,
  state: State,
  turn: U32,
  session_id: z.string().optional(),
  summary: z.string().optional(),
  question: z.string().optional(),
  cost_usd: z.number().optional(),
  duration_s: z.number().optional(),
  error: z.string().optional(),
});
export type Status = z.infer<typeof Status>;

export const TurnResult = z.object({
  kind: z.literal("result"),
  job: z.string(),
  turn: U32,
  input: z.string(),
  result: z.string(),
  log_tail: z.string(),
});
export type TurnResult = z.infer<typeof TurnResult>;

export const SessionInfo = z.object({
  session_id: z.string(),
  agent: AgentId,
  repo: z.string(),
  updated: Timestamp,
  title: z.string(),
  last: z.string(),
  origin: z.enum(["terminal", "headless"]),
  dir: z.string().optional(),
  job: z.string().optional(),
});
export type SessionInfo = z.infer<typeof SessionInfo>;

export const SessionList = z.object({
  kind: z.literal("session_list"),
  sessions: z.array(SessionInfo),
});
export type SessionList = z.infer<typeof SessionList>;

export const Hello = z.object({
  kind: z.literal("hello"),
  version: z.string(),
  repos: z.array(z.object({ id: z.string(), agents: z.array(AgentId) })),
  busy_jobs: z.array(z.string()),
  battery: z.object({ pct: U8, charging: z.boolean() }).optional(),
  sleep_disabled: z.boolean().optional(),
});
export type Hello = z.infer<typeof Hello>;

export const Wip = z.discriminatedUnion("type", [
  z.object({ type: z.literal("branch"), name: z.string() }),
  z.object({ type: z.literal("patch"), patch: Blob }),
]);
export type Wip = z.infer<typeof Wip>;

export const Workspace = z.discriminatedUnion("type", [
  z.object({
    type: z.literal("git"),
    remote: z.string(),
    base_commit: z.string(),
    wip: Wip.optional(),
  }),
  z.object({
    type: z.literal("files"),
    files: z.array(z.object({ path: z.string(), sha256: z.string(), size: U64 })),
    snapshot: Blob,
  }),
  z.object({ type: z.literal("external"), links: z.array(z.string()) }),
]);
export type Workspace = z.infer<typeof Workspace>;

export const SessionBundle = z.object({
  kind: z.literal("session_bundle"),
  job: z.string(),
  agent: AgentId,
  session_id: z.string(),
  source_cwd: z.string(),
  target_repo: z.string(),
  fork: z.boolean(),
  transcript: Blob,
  workspace: z.array(Workspace),
});
export type SessionBundle = z.infer<typeof SessionBundle>;

/** Plaintext of a sealed frame body. */
export const Message = z.discriminatedUnion("kind", [
  Run,
  Reply,
  Cancel,
  FetchResult,
  SessionsQuery,
  Adopt,
  MoveSession,
  Status,
  TurnResult,
  SessionList,
  Hello,
  SessionBundle,
]);
export type Message = z.infer<typeof Message>;

// ---------------------------------------------------------------- clear bodies

export const Presence = z.object({
  devices: z.array(
    z.object({
      device: z.string(),
      online: z.boolean(),
      last_seen: Timestamp.optional(),
    }),
  ),
});
export type Presence = z.infer<typeof Presence>;

export const Ack = z.object({
  ref_id: z.string(),
  /** `stored` comes from the gateway, `received` from the recipient. */
  stage: z.enum(["stored", "received"]),
});
export type Ack = z.infer<typeof Ack>;

export const ErrorCode = z.enum([
  "invalid_frame",
  "unsupported_version",
  "unauthorized",
  "forbidden",
  "unknown_device",
  "limit_reached",
  "too_large",
  "internal",
]);
export type ErrorCode = z.infer<typeof ErrorCode>;

export const ErrorBody = z.object({
  ref_id: z.string().optional(),
  code: ErrorCode,
  message: z.string().optional(),
});
export type ErrorBody = z.infer<typeof ErrorBody>;

export const SyncRequest = z.object({
  /** Absent on a device's first sync. */
  cursor: z.string().optional(),
  limit: U32.optional(),
});
export type SyncRequest = z.infer<typeof SyncRequest>;

export interface SyncResult {
  frames: Frame[];
  cursor: string;
  more: boolean;
}

const SyncResultShape = z.object({
  frames: z.array(z.unknown()),
  cursor: z.string(),
  more: z.boolean(),
});

export const SealedBlob = z.object({
  key_version: U32,
  envelope: z.string(),
});
export type SealedBlob = z.infer<typeof SealedBlob>;

export const Upload = z.object({
  turns: z.array(
    z.object({
      job: z.string(),
      turn: U32,
      repo: z.string(),
      agent: AgentId,
      state: State,
      started_at: Timestamp.optional(),
      finished_at: Timestamp.optional(),
      duration_s: z.number().optional(),
      cost_usd: z.number().optional(),
      content: SealedBlob,
    }),
  ),
  sessions: z.array(
    z.object({
      session_id: z.string(),
      agent: AgentId,
      repo: z.string(),
      job: z.string().optional(),
      size: U64,
      transcript: Blob,
    }),
  ),
});
export type Upload = z.infer<typeof Upload>;

// ---------------------------------------------------------------- frame

const FrameHeader = z.object({
  v: z.literal(PROTOCOL_VERSION),
  id: z.string(),
  ts: Timestamp,
  org: z.string(),
  /** Absent on frames from the gateway or the job service. */
  from_device: z.string().optional(),
  to: Address,
  /** Set on run, reply and cancel; absent on every other kind. */
  job: JobRef.optional(),
  kind: Kind,
  key_version: U32.optional(),
  body: z.unknown(),
});

interface Header {
  v: typeof PROTOCOL_VERSION;
  id: string;
  ts: number;
  org: string;
  from_device?: string;
  to: Address;
  job?: JobRef;
}

/** A frame whose body is a sealed envelope (base64) around a {@link Message}. */
export type SealedFrame = Header & { kind: SealedKind; key_version: number; body: string };

interface ClearBodies {
  presence: Presence;
  ack: Ack;
  error: ErrorBody;
  sync: SyncRequest;
  sync_result: SyncResult;
  upload: Upload;
}

export type ClearFrame = {
  [K in ClearKind]: Header & { kind: K; body: ClearBodies[K] };
}[ClearKind];

export type Frame = SealedFrame | ClearFrame;

export class ProtocolError extends Error {
  override name = "ProtocolError";
}

const clearBody: { [K in Exclude<ClearKind, "sync_result">]: z.ZodType<ClearBodies[K]> } = {
  presence: Presence,
  ack: Ack,
  error: ErrorBody,
  sync: SyncRequest,
  upload: Upload,
};

function parseClearBody(kind: ClearKind, body: unknown): ClearBodies[ClearKind] {
  if (kind === "sync_result") {
    const r = SyncResultShape.safeParse(body);
    if (!r.success) throw new ProtocolError(`bad body for ${kind}: ${z.prettifyError(r.error)}`);
    return { ...r.data, frames: r.data.frames.map(parseFrame) };
  }
  const r = clearBody[kind].safeParse(body);
  if (!r.success) throw new ProtocolError(`bad body for ${kind}: ${z.prettifyError(r.error)}`);
  return r.data;
}

/**
 * Parses and validates a frame from its JSON value. Throws
 * {@link ProtocolError} on anything the Rust crate would reject.
 */
export function parseFrame(input: unknown): Frame {
  const h = FrameHeader.safeParse(input);
  if (!h.success) throw new ProtocolError(`bad frame: ${z.prettifyError(h.error)}`);
  const { body, ...head } = h.data;
  const { kind } = head;
  let frame: Frame;
  if (isSealedKind(kind)) {
    if (head.key_version === undefined) {
      throw new ProtocolError(`bad body for ${kind}: key_version missing`);
    }
    if (typeof body !== "string") {
      throw new ProtocolError(`bad body for ${kind}: sealed body must be a string`);
    }
    frame = { ...head, kind, key_version: head.key_version, body };
  } else {
    if (head.key_version !== undefined) {
      throw new ProtocolError(`bad body for ${kind}: key_version on a clear kind`);
    }
    frame = { ...head, body: parseClearBody(kind, body) } as ClearFrame;
  }
  validateFrame(frame);
  return frame;
}

/** Checks the rules that tie the routing fields to the kind. */
export function validateFrame(frame: Frame): void {
  const { kind } = frame;
  const sender = senderOf(kind);
  const fromOk =
    sender === "any" || (sender === "server" ? frame.from_device === undefined : frame.from_device !== undefined);
  if (!fromOk) throw new ProtocolError(`from_device not allowed or missing for ${kind}`);
  if (!accepts(kind, frame.to)) throw new ProtocolError(`${kind} cannot be sent to this address`);
  const job = frame.job;
  let jobOk: boolean;
  switch (kind) {
    case "run":
    case "reply":
      jobOk = job !== undefined && job.turn !== undefined;
      break;
    case "cancel":
      jobOk = job !== undefined && job.turn === undefined;
      break;
    default:
      jobOk = job === undefined;
  }
  if (!jobOk) throw new ProtocolError(`job field not allowed or missing for ${kind}`);
  if (frame.kind === "sync_result") frame.body.frames.forEach(validateFrame);
}

/** Parses the plaintext of a sealed body. */
export function parseMessage(input: unknown): Message {
  const r = Message.safeParse(input);
  if (!r.success) throw new ProtocolError(`bad message: ${z.prettifyError(r.error)}`);
  return r.data;
}

/**
 * Checks that an opened message belongs in its frame: same kind, and for
 * run, reply and cancel the same job and turn as the clear `job` field.
 * Receivers drop the frame if this throws.
 */
export function checkMessage(frame: Frame, msg: Message): void {
  if (!isSealedKind(frame.kind) || frame.kind !== msg.kind) {
    throw new ProtocolError("message does not match its frame");
  }
  let expected: JobRef | undefined;
  if (msg.kind === "run" || msg.kind === "reply") expected = { job: msg.job, turn: msg.turn };
  else if (msg.kind === "cancel") expected = { job: msg.job };
  const job = frame.job;
  const same =
    expected === undefined ? job === undefined : job?.job === expected.job && job.turn === expected.turn;
  if (!same) throw new ProtocolError("message does not match its frame");
}
