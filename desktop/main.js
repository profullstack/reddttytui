"use strict";
// ReddTTYtui desktop: runs the bundled `reddttytui serve` on loopback and shows
// its PWA in a locked-down BrowserWindow.

const { app, BrowserWindow, Menu, Tray, shell, nativeImage, screen, session } = require("electron");
const fs = require("node:fs");
const path = require("node:path");
const { resolveBinary, startServer } = require("./server");

const BG = "#05070a";
const RESTART_URL = "reddttytui-desktop://restart";
const SMOKE = process.env.REDDTTYTUI_DESKTOP_SMOKE === "1";

let win = null;
let tray = null;
let server = null;
let origin = null; // e.g. http://127.0.0.1:43123
let quitting = false;
let starting = null;

// ---- persisted state (window bounds, last port) ---------------------------

const statePath = () => path.join(app.getPath("userData"), "window-state.json");
function loadState() {
  try {
    return JSON.parse(fs.readFileSync(statePath(), "utf8"));
  } catch {
    return {};
  }
}
function saveState(patch) {
  const next = { ...loadState(), ...patch };
  try {
    fs.mkdirSync(path.dirname(statePath()), { recursive: true });
    fs.writeFileSync(statePath(), JSON.stringify(next, null, 2));
  } catch {
    /* best effort */
  }
}

function initialBounds() {
  const { bounds } = loadState();
  const fallback = { width: 1200, height: 820 };
  if (!bounds || !bounds.width || !bounds.height) return fallback;
  // Only reuse a position that is still on some display.
  const visible = screen.getAllDisplays().some(({ workArea: a }) =>
    bounds.x >= a.x - 50 && bounds.y >= a.y - 50 && bounds.x < a.x + a.width - 50 && bounds.y < a.y + a.height - 50,
  );
  return visible ? bounds : { width: bounds.width, height: bounds.height };
}

// ---- server lifecycle ------------------------------------------------------

function binaryPath() {
  return resolveBinary({ packaged: app.isPackaged, resourcesPath: process.resourcesPath, appDir: __dirname });
}

async function launchServer() {
  const binary = binaryPath();
  // Prefer the last port (first run: the documented default 8787) so the OAuth
  // redirect URI stays the same across launches; fall back to any free port.
  const last = Number(loadState().port) || 8787;
  try {
    return await startServer({ binary, port: last });
  } catch (err) {
    if (!last) throw err;
    return startServer({ binary, port: 0 });
  }
}

function boot() {
  if (starting) return starting;
  starting = (async () => {
    const old = server;
    server = null;
    origin = null;
    if (old) {
      // Let the old process release its port so the restart can reuse it.
      const gone = new Promise((r) => {
        if (old.child.exitCode !== null || old.child.signalCode !== null) r();
        else old.child.once("exit", r);
      });
      old.stop();
      await Promise.race([gone, new Promise((r) => setTimeout(r, 4000))]);
    }
    try {
      const handle = await launchServer();
      server = handle;
      origin = new URL(handle.url).origin;
      saveState({ port: handle.port });
      handle.onExit((code, signal) => {
        if (quitting || server !== handle) return;
        server = null;
        showError(`The reddttytui server stopped (${signal || `exit code ${code}`}).`, handle.tail());
      });
      if (win) await win.loadURL(handle.url);
      if (SMOKE) {
        console.log(`SMOKE ok ${handle.url} title=${win ? win.webContents.getTitle() : ""}`);
        shutdown(0);
      }
    } catch (err) {
      if (SMOKE) {
        console.error(`SMOKE fail ${err.message}\n${err.tail || ""}`);
        shutdown(1);
      }
      showError(err.message, err.tail || "");
    } finally {
      starting = null;
    }
  })();
  return starting;
}

function showError(message, tail) {
  if (!win) return;
  win.loadFile(path.join(__dirname, "error.html"), { query: { message, tail: tail || "" } });
  showWindow();
}

function reload() {
  if (!win) return createWindow();
  if (server && origin) win.webContents.reload();
  else boot();
}

// ---- window ----------------------------------------------------------------

function isAppUrl(raw) {
  try {
    return origin !== null && new URL(raw).origin === origin;
  } catch {
    return false;
  }
}

function openOutside(raw) {
  try {
    const u = new URL(raw);
    if (u.protocol === "http:" || u.protocol === "https:" || u.protocol === "mailto:") shell.openExternal(raw);
  } catch {
    /* ignore malformed */
  }
}

function guardNavigation(event, url) {
  if (url === RESTART_URL) {
    event.preventDefault();
    boot();
    return;
  }
  if (isAppUrl(url)) return;
  if (url.startsWith("file:") && url.includes("error.html")) return;
  event.preventDefault();
  // Loopback URLs on another port are local tools (e.g. the CLI OAuth
  // listener); everything else goes to the system browser.
  openOutside(url);
}

function createWindow() {
  const bounds = initialBounds();
  win = new BrowserWindow({
    ...bounds,
    minWidth: 420,
    minHeight: 560,
    show: false,
    backgroundColor: BG,
    title: "ReddTTYtui",
    icon: iconPath("icon.png"),
    autoHideMenuBar: process.platform !== "darwin",
    webPreferences: {
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      webSecurity: true,
      spellcheck: true,
    },
  });
  if (loadState().maximized) win.maximize();

  const wc = win.webContents;
  wc.setWindowOpenHandler(({ url }) => {
    openOutside(url); // target=_blank, window.open(authorize_url): system browser
    return { action: "deny" };
  });
  wc.on("will-navigate", guardNavigation);
  wc.on("will-redirect", guardNavigation);
  wc.on("will-attach-webview", (e) => e.preventDefault());
  wc.on("render-process-gone", (_e, details) => {
    if (!quitting) showError(`The window crashed (${details.reason}).`, server ? server.tail() : "");
  });

  win.once("ready-to-show", () => {
    if (!SMOKE) win.show();
  });
  const remember = () => {
    if (!win || win.isDestroyed()) return;
    if (win.isMaximized() || win.isFullScreen()) saveState({ maximized: win.isMaximized() });
    else saveState({ bounds: win.getBounds(), maximized: false });
  };
  win.on("resize", debounce(remember, 400));
  win.on("move", debounce(remember, 400));
  win.on("close", remember);
  win.on("closed", () => {
    win = null;
  });

  win.loadFile(path.join(__dirname, "loading.html"));
  if (server && origin) win.loadURL(server.url);
  else boot();
}

function showWindow() {
  if (!win) return createWindow();
  if (win.isMinimized()) win.restore();
  win.show();
  win.focus();
}

// ---- menus and tray --------------------------------------------------------

function iconPath(name) {
  return path.join(__dirname, "icons", name);
}

function buildMenu() {
  const isMac = process.platform === "darwin";
  const template = [
    ...(isMac ? [{ role: "appMenu" }] : []),
    { label: "File", submenu: [isMac ? { role: "close" } : { role: "quit" }] },
    { role: "editMenu" },
    {
      label: "View",
      submenu: [
        { label: "Reload", accelerator: "CmdOrCtrl+R", click: reload },
        { label: "Restart Server", accelerator: "CmdOrCtrl+Shift+R", click: () => boot() },
        { role: "toggleDevTools" },
        { type: "separator" },
        { role: "resetZoom" },
        { role: "zoomIn" },
        { role: "zoomOut" },
        { type: "separator" },
        { role: "togglefullscreen" },
      ],
    },
    { role: "windowMenu" },
    {
      role: "help",
      submenu: [
        { label: "Project on GitHub", click: () => shell.openExternal("https://github.com/profullstack/reddttytui") },
        { label: "Open in Browser", click: () => origin && shell.openExternal(`${origin}/`) },
      ],
    },
  ];
  Menu.setApplicationMenu(Menu.buildFromTemplate(template));
}

function buildTray() {
  const file = iconPath(process.platform === "darwin" ? "trayTemplate.png" : "tray.png");
  if (!fs.existsSync(file)) return;
  const image = nativeImage.createFromPath(file);
  if (process.platform === "darwin") image.setTemplateImage(true);
  tray = new Tray(image);
  tray.setToolTip("ReddTTYtui");
  tray.setContextMenu(
    Menu.buildFromTemplate([
      { label: "Show", click: showWindow },
      { label: "Reload", click: reload },
      { type: "separator" },
      { label: "Quit", click: () => app.quit() },
    ]),
  );
  tray.on("click", showWindow);
}

// ---- app -------------------------------------------------------------------

/** Exit now (app.exit skips before-quit), taking the server down with us. */
function shutdown(code) {
  quitting = true;
  if (server) server.stop();
  app.exit(code);
}

function debounce(fn, ms) {
  let t;
  return () => {
    clearTimeout(t);
    t = setTimeout(fn, ms);
  };
}

if (!SMOKE && !app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on("second-instance", showWindow);

  // Nothing in the app may create webviews or extra windows with Node.
  app.on("web-contents-created", (_e, contents) => {
    contents.on("will-attach-webview", (e) => e.preventDefault());
  });

  app.whenReady().then(() => {
    session.defaultSession.setPermissionRequestHandler((_wc, permission, cb) => {
      cb(["clipboard-sanitized-write", "fullscreen"].includes(permission));
    });
    buildMenu();
    if (!SMOKE) buildTray();
    createWindow();
    app.on("activate", showWindow);
  });

  app.on("before-quit", () => {
    quitting = true;
    if (server) server.stop();
  });
  app.on("will-quit", () => {
    if (server) server.stop();
  });
  app.on("window-all-closed", () => {
    if (process.platform !== "darwin") app.quit();
  });
  for (const sig of ["SIGINT", "SIGTERM"]) {
    process.on(sig, () => shutdown(0));
  }
}


