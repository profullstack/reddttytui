"use strict";
// Proves the main-process server logic against the real binary:
// spawn `reddttytui serve --port 0`, parse the URL from stderr, get 200 from
// /api/health, serve the PWA, and stop the child. Build the binary first:
//   cargo build --release

const test = require("node:test");
const assert = require("node:assert/strict");
const http = require("node:http");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { resolveBinary, parseServeUrl, isLoopbackUrl, startServer } = require("../server");

function get(url) {
  return new Promise((resolve, reject) => {
    http
      .get(url, (res) => {
        let body = "";
        res.setEncoding("utf8");
        res.on("data", (c) => (body += c));
        res.on("end", () => resolve({ status: res.statusCode, body }));
      })
      .on("error", reject);
  });
}

test("parseServeUrl reads the serve banner and drops the token fragment", () => {
  assert.equal(parseServeUrl("ReddTTYtui 0.2 · anon\nOpen http://127.0.0.1:43123/\nAPI: ..."), "http://127.0.0.1:43123/");
  assert.equal(parseServeUrl("Open http://[::1]:9000/#token=abc"), "http://[::1]:9000/");
  assert.equal(parseServeUrl("nothing here"), null);
});

test("isLoopbackUrl", () => {
  assert.ok(isLoopbackUrl("http://127.0.0.1:1/"));
  assert.ok(isLoopbackUrl("http://localhost:5/x"));
  assert.ok(isLoopbackUrl("http://[::1]:5/"));
  assert.ok(!isLoopbackUrl("https://www.reddit.com/"));
  assert.ok(!isLoopbackUrl("http://10.0.0.1:80/"));
});

test("missing binary rejects with a clear error", async () => {
  await assert.rejects(startServer({ binary: path.join(os.tmpdir(), "no-such-reddttytui") }), /not found/);
});

const binary = resolveBinary();
test("spawns serve on a free port and gets 200 from /api/health", { skip: !fs.existsSync(binary) && `no binary at ${binary}` }, async () => {
  // Isolated config dir so the test never touches a real account.
  const home = fs.mkdtempSync(path.join(__dirname, ".home-"));
  const env = { HOME: home, XDG_CONFIG_HOME: path.join(home, ".config"), APPDATA: home, LOCALAPPDATA: home };
  const server = await startServer({ binary, port: 0, extraArgs: ["--demo"], env });
  try {
    assert.match(server.url, /^http:\/\/127\.0\.0\.1:\d+\/$/);
    assert.ok(server.port > 0);
    const health = await get(new URL("api/health", server.url));
    assert.equal(health.status, 200);
    assert.equal(typeof JSON.parse(health.body), "object");
    const page = await get(server.url);
    assert.equal(page.status, 200);
    assert.match(page.body, /<html/i);
  } finally {
    const exited = new Promise((r) => server.child.once("exit", r));
    server.stop();
    await exited;
    fs.rmSync(home, { recursive: true, force: true });
  }
});
