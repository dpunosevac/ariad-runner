import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { bytesToHex, hexToBytes } from "@noble/ciphers/utils.js";

import {
  aad,
  Keyring,
  open,
  OpenError,
  ReplayGuard,
  seal,
  sealWithNonce,
  type Header,
  type Replay,
} from "../src/crypto.ts";
import { parseFrame, parseMessage, SEALED_KINDS, type Message, type SealedFrame } from "../src/index.ts";

interface Sealed {
  name: string;
  source: string;
  nonce: string;
  aad: string;
  message: unknown;
  frame: unknown;
}

interface Vectors {
  description: string;
  keys: Record<string, string>;
  current_key_version: number;
  sealed: Sealed[];
  tampered: { name: string; frame: unknown }[];
  replay: {
    max_age: number;
    max_skew: number;
    steps: { id: string; ts: number; now: number; result: "ok" | Replay }[];
  };
}

const PATH = join(import.meta.dirname, "../../vectors/envelope-v2.json");
const vectors = JSON.parse(readFileSync(PATH, "utf8")) as Vectors;

function keyring(): Keyring {
  const entries = Object.entries(vectors.keys);
  const [[v0, k0], ...rest] = entries as [[string, string], ...[string, string][]];
  const ring = new Keyring(Number(v0), hexToBytes(k0));
  for (const [v, k] of rest) ring.insert(Number(v), hexToBytes(k));
  return ring;
}

const sealedFrame = (x: unknown): SealedFrame => parseFrame(x) as SealedFrame;
const wire = (x: unknown): unknown => JSON.parse(JSON.stringify(x));

function header(f: SealedFrame): Header {
  const { id, ts, org, from_device, to, job } = f;
  return { id, ts, org, from_device, to, job };
}

test("sealed vectors open", () => {
  const ring = keyring();
  assert.equal(ring.current()[0], vectors.current_key_version);
  const kinds = new Set<string>();
  const versions = new Set<number>();
  for (const e of vectors.sealed) {
    const f = sealedFrame(e.frame);
    assert.equal(bytesToHex(aad(f)), e.aad, `${e.name}: aad`);
    assert.deepEqual(wire(open(ring, f)), e.message, `${e.name}: open`);
    kinds.add(f.kind);
    versions.add(f.key_version);
  }
  for (const k of SEALED_KINDS) assert.ok(kinds.has(k), `no sealed vector for kind ${k}`);
  assert.ok(versions.size > 1, "vectors must cover an older key version");
});

test("ts sealed vectors are reproducible", () => {
  const ring = keyring();
  const own = vectors.sealed.filter((e) => e.source === "ts");
  assert.ok(own.length > 0, "no ts-sealed vector");
  for (const e of own) {
    const f = sealedFrame(e.frame);
    const out = sealWithNonce(ring.get(f.key_version)!, f.key_version, header(f), parseMessage(e.message), hexToBytes(e.nonce));
    assert.deepEqual(wire(out), e.frame, e.name);
  }
});

test("tampered vectors do not open", () => {
  const ring = keyring();
  for (const e of vectors.tampered) {
    const f = parseFrame(e.frame);
    assert.throws(() => open(ring, f), OpenError, e.name);
  }
});

test("replay steps", () => {
  const r = vectors.replay;
  const g = new ReplayGuard(r.max_age, r.max_skew);
  r.steps.forEach((s, i) => {
    assert.equal(g.check(s.id, s.ts, s.now) ?? "ok", s.result, `replay step ${i}`);
  });
});

test("round trip of a large message", () => {
  const ring = keyring();
  const src = vectors.sealed.find((e) => e.name === "reply")!;
  const msg = { ...(src.message as Message & { kind: "reply" }), text: "x".repeat(200_000) + " ✓" };
  const f = seal(ring, header(sealedFrame(src.frame)), msg);
  assert.equal(f.key_version, vectors.current_key_version);
  assert.deepEqual(open(ring, parseFrame(wire(f))), msg);
  assert.notEqual(seal(ring, header(f), msg).body, f.body, "nonces differ");
});

test("unknown key version", () => {
  const f = sealedFrame(vectors.sealed[0]!.frame);
  const ring = new Keyring(9, new Uint8Array(32));
  assert.throws(() => open(ring, f), (e: unknown) => e instanceof OpenError && e.reason === "unknown_key_version");
});

// Appends a TS-sealed vector that the Rust tests must open:
// EMIT_TS_VECTOR=1 node --test test/crypto.test.ts
if (process.env.EMIT_TS_VECTOR) {
  const ring = keyring();
  const src = vectors.sealed.find((e) => e.name === "status done")!;
  const msg = parseMessage({ ...(src.message as object), summary: "Gotovo ✓, 完成" });
  const nonce = Uint8Array.from({ length: 12 }, (_, i) => 0xa0 + i);
  const [version, key] = ring.current();
  const frame = sealWithNonce(key, version, header(sealedFrame(src.frame)), msg, nonce);
  vectors.sealed = vectors.sealed.filter((e) => e.source !== "ts");
  vectors.sealed.push({
    name: "status sealed by ts",
    source: "ts",
    nonce: bytesToHex(nonce),
    aad: bytesToHex(aad(frame)),
    message: wire(msg),
    frame: wire(frame),
  });
  writeFileSync(PATH, JSON.stringify(vectors, null, 2) + "\n");
}
