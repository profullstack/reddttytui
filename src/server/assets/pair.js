// ReddTTYtui pairing helpers: open a link made by `reddttytui pair` and build
// the per-request account header. No DOM here, so tests can run it in Node.
//
// Link: <web app>/#/pair/v1.<key>.<nonce>.<ciphertext>, all base64url.
// AES-256-GCM, 96-bit nonce, associated data "reddttytui-pair-v1". The key
// rides in the URL fragment, which browsers never send to a server.
"use strict";
(function (root) {
  const AAD = "reddttytui-pair-v1";
  const KINDS = ["session", "oauth"];
  const HEADER = "X-Reddtty-Account";

  function fromB64u(s) {
    if (typeof s !== "string" || !/^[A-Za-z0-9_-]+$/.test(s)) throw new Error("bad base64url");
    const bin = atob(s.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((s.length + 3) % 4));
    return Uint8Array.from(bin, (c) => c.charCodeAt(0));
  }

  function toB64u(bytes) {
    let bin = "";
    for (const b of bytes) bin += String.fromCharCode(b);
    return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }

  // Decrypt a payload into the account object exactly as the CLI wrote it.
  async function open(payload) {
    const parts = String(payload || "").trim().split(".");
    if (parts.length !== 4 || parts[0] !== "v1") throw new Error("This is not a ReddTTYtui pairing link.");
    if (!root.crypto || !root.crypto.subtle) throw new Error("This browser cannot decrypt pairing links here (it needs HTTPS).");
    let account;
    try {
      const key = await root.crypto.subtle.importKey("raw", fromB64u(parts[1]), { name: "AES-GCM" }, false, ["decrypt"]);
      const plain = await root.crypto.subtle.decrypt(
        { name: "AES-GCM", iv: fromB64u(parts[2]), additionalData: new TextEncoder().encode(AAD) },
        key,
        fromB64u(parts[3]),
      );
      account = JSON.parse(new TextDecoder().decode(plain));
    } catch {
      throw new Error("This pairing link is damaged or incomplete. Run `reddttytui pair` again and copy the whole link.");
    }
    if (!account || account.v !== 1 || !KINDS.includes(account.kind)) {
      throw new Error("This pairing link holds an account kind the web app cannot use.");
    }
    return account;
  }

  // Header value: base64url of the account JSON, unchanged from the link.
  function header(account) {
    return toB64u(new TextEncoder().encode(JSON.stringify(account)));
  }

  // Stable local id, so pairing the same account twice replaces it.
  function id(account) {
    const who = String(account.username || account.client_id || "account").toLowerCase().replace(/[^a-z0-9_-]/g, "");
    return account.kind + "-" + who;
  }

  function label(account) {
    if (account.label) return account.label;
    const who = account.username ? "u/" + account.username : "Reddit";
    return who + " · " + (account.kind === "oauth" ? "Reddit OAuth" : "Old Reddit");
  }

  // ---- device pairing (reddttytui pair -> code) ---------------------------
  // ECDH P-256, then HKDF-SHA256 (salt CONTEXT, info CONTEXT ":" code), then
  // AES-256-GCM with CONTEXT as associated data. Mirrors src/device_pair.rs.
  const CONTEXT = "reddttytui-pair-v2";
  const enc = (s) => new TextEncoder().encode(s);

  async function deviceKeys() {
    if (!root.crypto || !root.crypto.subtle) throw new Error("Pairing needs HTTPS and a current browser.");
    const pair = await root.crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, false, ["deriveBits"]);
    const raw = new Uint8Array(await root.crypto.subtle.exportKey("raw", pair.publicKey));
    return { pair, publicKey: toB64u(raw) };
  }

  async function deviceOpen(pair, userCode, sealed) {
    const subtle = root.crypto.subtle;
    let account;
    try {
      const cli = await subtle.importKey("raw", fromB64u(sealed.cli_key), { name: "ECDH", namedCurve: "P-256" }, false, []);
      const bits = await subtle.deriveBits({ name: "ECDH", public: cli }, pair.privateKey, 256);
      const hk = await subtle.importKey("raw", bits, "HKDF", false, ["deriveKey"]);
      const key = await subtle.deriveKey(
        { name: "HKDF", hash: "SHA-256", salt: enc(CONTEXT), info: enc(CONTEXT + ":" + userCode) },
        hk,
        { name: "AES-GCM", length: 256 },
        false,
        ["decrypt"],
      );
      const plain = await subtle.decrypt(
        { name: "AES-GCM", iv: fromB64u(sealed.nonce), additionalData: enc(CONTEXT) },
        key,
        fromB64u(sealed.ciphertext),
      );
      account = JSON.parse(new TextDecoder().decode(plain));
    } catch {
      throw new Error("The account could not be decrypted. Run `reddttytui pair` again.");
    }
    if (!account || account.v !== 1 || !KINDS.includes(account.kind)) {
      throw new Error("The terminal sent an account kind the web app cannot use.");
    }
    return account;
  }

  // XXXX-XXXX from whatever was typed or pasted.
  function normalizeCode(raw) {
    const s = String(raw || "").toUpperCase().replace(/[^A-Z0-9]/g, "");
    return /^[BCDFGHJKLMNPQRSTVWXZ]{8}$/.test(s) ? s.slice(0, 4) + "-" + s.slice(4) : null;
  }

  root.RTPair = { AAD, HEADER, open, header, id, label, fromB64u, toB64u, CONTEXT, deviceKeys, deviceOpen, normalizeCode };
})(typeof globalThis !== "undefined" ? globalThis : self);
