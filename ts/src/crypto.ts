/**
 * Envelope encryption for sealed frame bodies: the TypeScript side of the
 * `ariad-crypto` crate. Both must pass `vectors/envelope-v2.json`.
 *
 * ```text
 * envelope = base64(0x02 || nonce[12] || AES-256-GCM(key, nonce, gzip(json), aad))
 * ```
 *
 * The AAD binds every clear routing field of the frame (see {@link aad}).
 * Receivers {@link open} a frame, drop it silently on any error, then pass its
 * id and timestamp to a {@link ReplayGuard} before acting on it.
 */
import { gcm } from "@noble/ciphers/aes.js";
import { randomBytes } from "@noble/ciphers/utils.js";
import { Gunzip, gzipSync } from "fflate";

import {
  type Address,
  checkMessage,
  type Frame,
  type JobRef,
  type Message,
  parseMessage,
  PROTOCOL_VERSION,
  type SealedFrame,
  validateFrame,
} from "./index.ts";

/** First byte of every envelope. */
export const ENVELOPE_VERSION = 2;
export const NONCE_LEN = 12;
export const KEY_LEN = 32;
const TAG_LEN = 16;
/** Upper bound on a message's JSON, sealed or opened. */
export const MAX_PLAINTEXT = 32 * 1024 * 1024;

export type OpenFailure = "not_sealed" | "unknown_key_version" | "malformed" | "decrypt" | "plaintext" | "mismatch";

/** Why a frame did not open. Receivers drop the frame and tell the sender nothing. */
export class OpenError extends Error {
  override name = "OpenError";
  readonly reason: OpenFailure;
  constructor(reason: OpenFailure) {
    super(`frame did not open: ${reason}`);
    this.reason = reason;
  }
}

export class SealError extends Error {
  override name = "SealError";
}

/**
 * The content key versions a device holds. New envelopes are sealed with the
 * highest version; older versions stay to open history sealed before a rotation.
 */
export class Keyring {
  readonly #keys = new Map<number, Uint8Array>();

  constructor(version: number, key: Uint8Array) {
    this.insert(version, key);
  }

  /** Adds or replaces the key for `version`. */
  insert(version: number, key: Uint8Array): void {
    if (!Number.isInteger(version) || version < 0 || version > 0xffffffff) throw new RangeError("bad key version");
    if (key.length !== KEY_LEN) throw new RangeError(`content key must be ${KEY_LEN} bytes`);
    this.#keys.set(version, Uint8Array.from(key));
  }

  get(version: number): Uint8Array | undefined {
    return this.#keys.get(version);
  }

  /** The version and key new envelopes are sealed with. */
  current(): [number, Uint8Array] {
    const version = Math.max(...this.#keys.keys());
    return [version, this.#keys.get(version)!];
  }

  versions(): number[] {
    return [...this.#keys.keys()].sort((a, b) => a - b);
  }
}

/** The clear fields of a frame about to be sealed. */
export interface Header {
  id: string;
  ts: number;
  org: string;
  from_device?: string;
  to: Address;
  job?: JobRef;
}

const utf8 = new TextEncoder();
const utf8Strict = new TextDecoder("utf-8", { fatal: true });

class Writer {
  #parts: number[] = [];
  u8(n: number): void {
    this.#parts.push(n & 0xff);
  }
  u16(n: number): void {
    this.#parts.push((n >>> 8) & 0xff, n & 0xff);
  }
  u32(n: number): void {
    this.#parts.push((n >>> 24) & 0xff, (n >>> 16) & 0xff, (n >>> 8) & 0xff, n & 0xff);
  }
  i64(n: number): void {
    if (!Number.isSafeInteger(n)) throw new RangeError("timestamp is not a safe integer");
    const b = new Uint8Array(8);
    new DataView(b.buffer).setBigInt64(0, BigInt(n));
    this.#parts.push(...b);
  }
  str(s: string): void {
    const b = utf8.encode(s);
    if (b.length > 0xffff) throw new RangeError("a header field is longer than 65535 bytes");
    this.u16(b.length);
    for (const x of b) this.#parts.push(x);
  }
  bytes(): Uint8Array {
    return Uint8Array.from(this.#parts);
  }
}

/**
 * The additional authenticated data of a sealed frame. Throws RangeError if a
 * string field is longer than 65535 bytes. Integers are big-endian; `str(s)`
 * is `u16(len) || utf8`; an optional field is `0x00` when absent and
 * `0x01 || value` when present:
 *
 * ```text
 * aad = u8(v = 2) || str(id) || i64(ts) || str(org) || opt(str(from_device))
 *    || to || opt(str(job.job) || opt(u32(job.turn))) || str(kind) || u32(key_version)
 * to  = 0x00 || str(id) device | 0x01 || str(id) runner | 0x02 org | 0x03 service
 * ```
 */
export function aad(frame: SealedFrame): Uint8Array {
  const w = new Writer();
  w.u8(PROTOCOL_VERSION);
  w.str(frame.id);
  w.i64(frame.ts);
  w.str(frame.org);
  if (frame.from_device === undefined) w.u8(0);
  else {
    w.u8(1);
    w.str(frame.from_device);
  }
  const to = frame.to;
  if (to === "org") w.u8(2);
  else if (to === "service") w.u8(3);
  else if ("device" in to) {
    w.u8(0);
    w.str(to.device);
  } else {
    w.u8(1);
    w.str(to.runner);
  }
  if (frame.job === undefined) w.u8(0);
  else {
    w.u8(1);
    w.str(frame.job.job);
    if (frame.job.turn === undefined) w.u8(0);
    else {
      w.u8(1);
      w.u32(frame.job.turn);
    }
  }
  w.str(frame.kind);
  w.u32(frame.key_version);
  return w.bytes();
}

/** Seals `msg` with the keyring's current key and returns the frame, ready to send. */
export function seal(keyring: Keyring, header: Header, msg: Message): SealedFrame {
  const [version, key] = keyring.current();
  return sealWithNonce(key, version, header, msg, randomBytes(NONCE_LEN));
}

/**
 * {@link seal} with a caller-chosen key and nonce. A nonce must never repeat
 * under the same key: only test vectors call this directly.
 */
export function sealWithNonce(
  key: Uint8Array,
  keyVersion: number,
  header: Header,
  msg: Message,
  nonce: Uint8Array,
): SealedFrame {
  if (nonce.length !== NONCE_LEN) throw new RangeError(`nonce must be ${NONCE_LEN} bytes`);
  const frame: SealedFrame = { v: PROTOCOL_VERSION, ...header, kind: msg.kind, key_version: keyVersion, body: "" };
  validateFrame(frame);
  checkMessage(frame, msg);
  const json = utf8.encode(JSON.stringify(msg));
  if (json.length > MAX_PLAINTEXT) throw new SealError(`message JSON is larger than ${MAX_PLAINTEXT} bytes`);
  const ct = gcm(key, nonce, aad(frame)).encrypt(gzipSync(json, { mtime: 0 }));
  const env = new Uint8Array(1 + NONCE_LEN + ct.length);
  env[0] = ENVELOPE_VERSION;
  env.set(nonce, 1);
  env.set(ct, 1 + NONCE_LEN);
  return { ...frame, body: base64Encode(env) };
}

/**
 * Opens a sealed frame with the key its `key_version` names and checks that
 * the message belongs in the frame. Throws {@link OpenError}. This does not
 * check for replays: pass the frame's id and timestamp to a
 * {@link ReplayGuard} next.
 */
export function open(keyring: Keyring, frame: Frame): Message {
  if (typeof frame.body !== "string" || !("key_version" in frame)) throw new OpenError("not_sealed");
  const sealed = frame as SealedFrame;
  const key = keyring.get(sealed.key_version);
  if (key === undefined) throw new OpenError("unknown_key_version");
  let env: Uint8Array;
  let ad: Uint8Array;
  try {
    env = base64Decode(sealed.body);
    ad = aad(sealed);
  } catch {
    throw new OpenError("malformed");
  }
  if (env.length < 1 + NONCE_LEN + TAG_LEN || env[0] !== ENVELOPE_VERSION) throw new OpenError("malformed");
  let compressed: Uint8Array;
  try {
    compressed = gcm(key, env.subarray(1, 1 + NONCE_LEN), ad).decrypt(env.subarray(1 + NONCE_LEN));
  } catch {
    throw new OpenError("decrypt");
  }
  let msg: Message;
  try {
    msg = parseMessage(JSON.parse(utf8Strict.decode(gunzip(compressed))));
  } catch {
    throw new OpenError("plaintext");
  }
  try {
    checkMessage(sealed, msg);
  } catch {
    throw new OpenError("mismatch");
  }
  return msg;
}

function gunzip(data: Uint8Array): Uint8Array {
  const chunks: Uint8Array[] = [];
  let total = 0;
  const g = new Gunzip((chunk) => {
    total += chunk.length;
    if (total > MAX_PLAINTEXT) throw new RangeError("plaintext too large");
    chunks.push(chunk);
  });
  g.push(data, true);
  const out = new Uint8Array(total);
  let off = 0;
  for (const c of chunks) {
    out.set(c, off);
    off += c.length;
  }
  return out;
}

function base64Encode(bytes: Uint8Array): string {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) {
    s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(s);
}

const BASE64 = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;

function base64Decode(s: string): Uint8Array {
  if (!BASE64.test(s)) throw new SyntaxError("not base64");
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export type Replay = "repeat" | "stale" | "future";

/**
 * Rejects frames whose message id was already accepted. An id is remembered
 * until its frame's timestamp falls out of the window, and frames older than
 * the window are rejected outright. Check only frames that opened: the id and
 * timestamp are authentic only after {@link open} succeeds.
 */
export class ReplayGuard {
  readonly #seen = new Map<string, number>();
  readonly maxAge: number;
  readonly maxSkew: number;

  /**
   * @param maxAge how old, in seconds, a frame may be
   * @param maxSkew how far ahead of the local clock a sender's clock may run
   */
  constructor(maxAge: number, maxSkew: number) {
    this.maxAge = maxAge;
    this.maxSkew = maxSkew;
  }

  /** Accepts and remembers `id`, or says why the frame is a replay. `now` is Unix seconds. */
  check(id: string, ts: number, now: number): Replay | undefined {
    const oldest = now - this.maxAge;
    for (const [k, t] of this.#seen) if (t < oldest) this.#seen.delete(k);
    if (ts < oldest) return "stale";
    if (ts > now + this.maxSkew) return "future";
    if (this.#seen.has(id)) return "repeat";
    this.#seen.set(id, ts);
    return undefined;
  }

  get size(): number {
    return this.#seen.size;
  }
}
