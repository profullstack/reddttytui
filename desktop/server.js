"use strict";
// Spawns `reddttytui serve` on a loopback port, finds the URL it prints on
// stderr and waits until /api/health answers. Plain Node (no Electron
// imports) so it can be tested with `node --test`.

const { spawn, execFile } = require("node:child_process");
const http = require("node:http");
const fs = require("node:fs");
const path = require("node:path");

const BIN_NAME = process.platform === "win32" ? "reddttytui.exe" : "reddttytui";
const URL_RE = /Open (http:\/\/[^\s#]+)/;
const TAIL_LINES = 60;

/** Where the Rust binary lives: packaged resources, env override, or the cargo build. */
function resolveBinary({ packaged = false, resourcesPath = "", appDir = __dirname } = {}) {
  if (process.env.REDDTTYTUI_BIN) return process.env.REDDTTYTUI_BIN;
  if (packaged) return path.join(resourcesPath, "bin", BIN_NAME);
  const candidates = [
    path.join(appDir, "..", "target", "release", BIN_NAME),
    path.join(appDir, "..", "target", "debug", BIN_NAME),
  ];
  return candidates.find((p) => fs.existsSync(p)) || candidates[0];
}

/** Pull `http://host:port/` out of a serve log line (any #token fragment is dropped). */
function parseServeUrl(text) {
  const m = URL_RE.exec(text);
  if (!m) return null;
  const url = new URL(m[1]);
  return `${url.protocol}//${url.host}/`;
}

function isLoopbackUrl(raw) {
  try {
    const u = new URL(raw);
    const h = u.hostname.replace(/^\[|\]$/g, "");
    return u.protocol === "http:" && (h === "127.0.0.1" || h === "localhost" || h === "::1");
  } catch {
    return false;
  }
}

function getStatus(url, timeoutMs) {
  return new Promise((resolve) => {
    const req = http.get(url, { timeout: timeoutMs }, (res) => {
      res.resume();
      resolve(res.statusCode);
    });
    req.on("timeout", () => req.destroy());
    req.on("error", () => resolve(0));
  });
}

/** Poll `<base>api/health` until it returns 200 or the deadline passes. */
async function waitForHealth(base, { timeoutMs = 20000, intervalMs = 150, isDead = () => false } = {}) {
  const deadline = Date.now() + timeoutMs;
  const url = new URL("api/health", base).toString();
  while (Date.now() < deadline) {
    if (isDead()) throw new Error("server exited before it became healthy");
    if ((await getStatus(url, 2000)) === 200) return true;
    await new Promise((r) => setTimeout(r, intervalMs));
  }
  throw new Error(`no 200 from ${url} within ${timeoutMs} ms`);
}

/** Kill a child and, on Windows, its whole process tree. */
function killChild(child) {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  if (process.platform === "win32" && child.pid) {
    execFile("taskkill", ["/pid", String(child.pid), "/T", "/F"], () => {});
  } else {
    child.kill("SIGTERM");
    const t = setTimeout(() => {
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
    }, 3000);
    t.unref();
  }
}

/**
 * Start the server. Resolves with a handle once /api/health is 200:
 *   { url, port, child, tail(), stop(), onExit(cb) }
 * Rejects (with err.tail) if the binary is missing, exits, or never gets healthy.
 */
function startServer({ binary, port = 0, host = "127.0.0.1", extraArgs = [], env = {}, timeoutMs = 20000 } = {}) {
  return new Promise((resolve, reject) => {
    const lines = [];
    const push = (chunk) => {
      for (const line of chunk.split(/\r?\n/)) if (line.trim()) lines.push(line);
      while (lines.length > TAIL_LINES) lines.shift();
    };
    const tail = () => lines.join("\n");
    const fail = (err) => {
      err.tail = tail();
      reject(err);
    };

    if (!binary || !fs.existsSync(binary)) {
      return fail(new Error(`reddttytui binary not found at ${binary}`));
    }

    const args = ["serve", "--host", host, "--port", String(port), ...extraArgs];
    let child;
    try {
      child = spawn(binary, args, {
        env: { ...process.env, ...env },
        stdio: ["ignore", "pipe", "pipe"],
        windowsHide: true,
      });
    } catch (err) {
      return fail(err);
    }

    let settled = false;
    let url = null;
    let exited = false;
    const exitListeners = [];
    const handle = {
      child,
      get url() {
        return url;
      },
      get port() {
        return url ? Number(new URL(url).port) : 0;
      },
      tail,
      stop: () => killChild(child),
      onExit: (cb) => exitListeners.push(cb),
    };

    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", push);
    child.stderr.on("data", (chunk) => {
      push(chunk);
      if (url) return;
      const found = parseServeUrl(tail());
      if (!found) return;
      url = found;
      waitForHealth(url, { timeoutMs, isDead: () => exited }).then(
        () => {
          settled = true;
          resolve(handle);
        },
        (err) => {
          if (settled) return;
          settled = true;
          killChild(child);
          fail(err);
        },
      );
    });
    child.on("error", (err) => {
      if (settled) return;
      settled = true;
      fail(err);
    });
    child.on("exit", (code, signal) => {
      exited = true;
      if (!settled) {
        settled = true;
        fail(new Error(`reddttytui serve exited (${signal || `code ${code}`}) during startup`));
        return;
      }
      for (const cb of exitListeners) cb(code, signal);
    });

    const timer = setTimeout(() => {
      if (settled || url) return;
      settled = true;
      killChild(child);
      fail(new Error(`reddttytui serve printed no URL within ${timeoutMs} ms`));
    }, timeoutMs);
    timer.unref();
  });
}

module.exports = { BIN_NAME, resolveBinary, parseServeUrl, isLoopbackUrl, waitForHealth, startServer, killChild };
