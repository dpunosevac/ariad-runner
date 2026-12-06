import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { checkMessage, KINDS, parseFrame, parseMessage, type Kind } from "../src/index.ts";

interface Named {
  name: string;
  frame?: unknown;
  message?: unknown;
}

const vectors = JSON.parse(
  readFileSync(join(import.meta.dirname, "../../vectors/protocol-v2.json"), "utf8"),
) as Record<"frames" | "invalid_frames" | "invalid_messages" | "mismatched_messages", Named[]>;

const wire = (x: unknown): unknown => JSON.parse(JSON.stringify(x));

test("frames round trip", () => {
  const kinds = new Set<Kind>();
  for (const e of vectors.frames) {
    const frame = parseFrame(e.frame);
    assert.deepEqual(wire(frame), e.frame, `${e.name}: frame round trip`);
    kinds.add(frame.kind);
    if (e.message !== undefined) {
      const msg = parseMessage(e.message);
      assert.deepEqual(wire(msg), e.message, `${e.name}: message round trip`);
      checkMessage(frame, msg);
    } else {
      assert.equal(typeof frame.body, "object", `${e.name}: sealed frame without its message`);
    }
  }
  for (const k of KINDS) assert.ok(kinds.has(k), `no vector for kind ${k}`);
});

test("invalid frames are rejected", () => {
  for (const e of vectors.invalid_frames) {
    assert.throws(() => parseFrame(e.frame), { name: "ProtocolError" }, e.name);
  }
});

test("invalid messages are rejected", () => {
  for (const e of vectors.invalid_messages) {
    assert.throws(() => parseMessage(e.message), { name: "ProtocolError" }, e.name);
  }
});

test("mismatched messages fail check", () => {
  for (const e of vectors.mismatched_messages) {
    const frame = parseFrame(e.frame);
    const msg = parseMessage(e.message);
    assert.throws(() => checkMessage(frame, msg), { name: "ProtocolError" }, e.name);
  }
});
