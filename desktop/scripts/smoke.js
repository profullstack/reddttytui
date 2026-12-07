"use strict";
// Headless end-to-end check of the Electron main process: launches the app
// with REDDTTYTUI_DESKTOP_SMOKE=1, which loads the server URL in the window and
// exits 0 once it has (1 on failure). Linux uses Chromium's headless Ozone
// backend, so no display or Xvfb is needed.
//   node scripts/smoke.js [path/to/app-executable]

const { spawnSync } = require("node:child_process");
const path = require("node:path");

const exe = process.argv[2] || require("electron");
const args = process.argv[2] ? [] : [path.join(__dirname, "..")];
if (process.platform === "linux") args.push("--ozone-platform=headless", "--no-sandbox", "--disable-gpu");

const r = spawnSync(exe, args, {
  env: { ...process.env, REDDTTYTUI_DESKTOP_SMOKE: "1", ELECTRON_ENABLE_LOGGING: "0" },
  encoding: "utf8",
  timeout: 60000,
});
const out = `${r.stdout || ""}${r.stderr || ""}`;
const m = /SMOKE (ok|fail)[^\n]*/.exec(out);
const line = m ? m[0] : null;
console.log(line || out.slice(-4000));
process.exit(r.status === 0 && line && line.startsWith("SMOKE ok") ? 0 : 1);
