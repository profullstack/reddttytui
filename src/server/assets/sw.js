// ReddTTYtui service worker.
//
// BUILD is replaced by the server with a hash of this build's app files, so
// every release ships a new worker byte-for-byte. A new worker installs at
// once (skipWaiting), takes over open pages (clients.claim), and deletes
// every cache from older builds. The page reloads itself when that happens.
//
// The app shell (page, app.js, core.js, pair.js, style.css, manifest) is network-first:
// the network copy wins whenever the server answers, and the cached copy is
// only an offline fallback. Media and fonts are cache-first. API responses
// for the public archive are kept only as an offline fallback; requests that
// carry a paired account are never cached.
const BUILD = "__BUILD__";
const SHELL = "reddttytui-shell-" + BUILD;
const DATA = "reddttytui-data-" + BUILD;
const MEDIA = "reddttytui-media-v1";
const FONTS = "reddttytui-fonts-v1";
const SHELL_FILES = ["./", "app.js", "core.js", "pair.js", "style.css", "manifest.webmanifest", "icon.svg", "icon-192.png", "icon-512.png"];
const MAX_MEDIA = 300;
const MAX_DATA = 200;
const PAIRED_HEADER = "x-reddtty-account";

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches.open(SHELL)
      .then((c) => c.addAll(SHELL_FILES.map((f) => new Request(f, { cache: "reload" }))))
      .catch(() => { /* offline install: the network-first shell still works */ })
      .then(() => self.skipWaiting())
  );
});

self.addEventListener("activate", (event) => {
  const keep = [SHELL, DATA, MEDIA, FONTS];
  event.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k.startsWith("reddttytui-") && !keep.includes(k)).map((k) => caches.delete(k))))
      .then(() => self.clients.claim())
  );
});

self.addEventListener("message", (event) => {
  if (event.data === "skipWaiting") self.skipWaiting();
});

async function trim(cacheName, max) {
  const cache = await caches.open(cacheName);
  const keys = await cache.keys();
  for (let i = 0; i < keys.length - max; i++) await cache.delete(keys[i]);
}

async function networkFirst(request, cacheName, key = request, max = 0) {
  const cache = await caches.open(cacheName);
  try {
    // The server marks the shell `no-cache`, so this always revalidates.
    const response = await fetch(request);
    if (response.ok && response.type === "basic") {
      await cache.put(key, response.clone());
      if (max) trim(cacheName, max);
    }
    return response;
  } catch (error) {
    const cached = await cache.match(key, { ignoreSearch: cacheName === SHELL });
    if (cached) return cached;
    throw error;
  }
}

async function cacheFirst(request, cacheName, max) {
  const cache = await caches.open(cacheName);
  const cached = await cache.match(request);
  if (cached) return cached;
  const response = await fetch(request);
  if (response.ok || response.type === "opaque") {
    cache.put(request, response.clone());
    if (max) trim(cacheName, max);
  }
  return response;
}

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin === self.location.origin) {
    const path = url.pathname.slice(new URL(self.registration.scope).pathname.length);
    if (path.startsWith("api/media")) return event.respondWith(cacheFirst(request, MEDIA, MAX_MEDIA));
    if (path.startsWith("api/")) {
      // Personal, login and status responses go straight to the network.
      if (request.headers.has(PAIRED_HEADER) || path.startsWith("api/login") || path.startsWith("api/health")) return;
      return event.respondWith(networkFirst(request, DATA, request, MAX_DATA));
    }
    if (request.mode === "navigate") return event.respondWith(networkFirst(request, SHELL, "./"));
    if (path === "fonts/nerd-openicon.woff2") return event.respondWith(cacheFirst(request, FONTS));
    return event.respondWith(networkFirst(request, SHELL));
  }
  if (url.hostname === "fonts.googleapis.com" || url.hostname === "fonts.gstatic.com" || url.hostname === "raw.githubusercontent.com") {
    event.respondWith(cacheFirst(request, FONTS));
  }
});
