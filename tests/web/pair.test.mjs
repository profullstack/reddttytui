// Web app pairing code against the shared test vector (Rust checks the same
// vector in src/pairing.rs). Run: node --test tests/web
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const root = new URL("../../", import.meta.url);
const vector = JSON.parse(readFileSync(new URL("fixtures/pair-vector.json", root), "utf8"));

// Load pair.js the way a browser does: a plain script on the global object.
const sandbox = { crypto: globalThis.crypto, atob, btoa, TextEncoder, TextDecoder, Uint8Array };
sandbox.globalThis = sandbox;
vm.runInNewContext(readFileSync(fileURLToPath(new URL("src/server/assets/pair.js", root)), "utf8"), sandbox);
const { RTPair } = sandbox;

test("decrypts the Rust test vector to the same account", async () => {
  const account = await RTPair.open(vector.payload);
  assert.deepEqual({ ...account }, vector.account);
});

test("header matches the Rust header byte for byte", async () => {
  const account = await RTPair.open(vector.payload);
  assert.equal(RTPair.header(account), vector.header);
  assert.equal(RTPair.HEADER.toLowerCase(), "x-reddtty-account");
});

test("tampered, truncated and foreign links are refused", async () => {
  const parts = vector.payload.split(".");
  const flipped = RTPair.fromB64u(parts[3]);
  flipped[0] ^= 1;
  const tampered = [parts[0], parts[1], parts[2], RTPair.toB64u(flipped)].join(".");
  await assert.rejects(RTPair.open(tampered), /damaged/);
  await assert.rejects(RTPair.open(parts.slice(0, 3).join(".")), /not a ReddTTYtui pairing link/);
  await assert.rejects(RTPair.open("v2." + parts.slice(1).join(".")), /not a ReddTTYtui pairing link/);
  await assert.rejects(RTPair.open(vector.payload.slice(0, -4)), /damaged/);
});

test("ids and labels", () => {
  assert.equal(RTPair.id(vector.account), "session-fixture");
  assert.equal(RTPair.label(vector.account), vector.account.label);
  assert.equal(RTPair.label({ kind: "oauth", username: "bob" }), "u/bob · Reddit OAuth");
});
