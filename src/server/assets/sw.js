// ReddTTYtui service worker: cached shell, network-first API, cache-first media.
const SHELL = "reddttytui-shell-v1";
const DATA = "reddttytui-data-v1";
const MEDIA = "reddttytui-media-v1";
const FONTS = "reddttytui-fonts-v1";
const SHELL_FILES = ["./", "app.js", "style.css", "manifest.webmanifest", "icon.svg", "icon-192.png", "icon-512.png", "fonts/nerd-openicon.woff2"];
const MAX_MEDIA = 300;

self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(SHELL).then((c) => c.addAll(SHELL_FILES)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  const keep = [SHELL, DATA, MEDIA, FONTS];
  event.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => !keep.includes(k)).map((k) => caches.delete(k))))
      .then(() => self.clients.claim())
  );
});

async function trim(cacheName, max) {
  const cache = await caches.open(cacheName);
  const keys = await cache.keys();
  for (let i = 0; i < keys.length - max; i++) await cache.delete(keys[i]);
}

async function networkFirst(request, cacheName) {
  const cache = await caches.open(cacheName);
  try {
    const response = await fetch(request);
    if (response.ok) cache.put(request, response.clone());
    return response;
  } catch (error) {
    const cached = await cache.match(request);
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

async function staleWhileRevalidate(request) {
  const cache = await caches.open(SHELL);
  const cached = await cache.match(request, { ignoreSearch: true });
  const network = fetch(request)
    .then((response) => { if (response.ok) cache.put(request, response.clone()); return response; })
    .catch(() => cached);
  return cached || network;
}

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin === self.location.origin) {
    const path = url.pathname.slice(new URL(self.registration.scope).pathname.length);
    if (path.startsWith("api/media")) return event.respondWith(cacheFirst(request, MEDIA, MAX_MEDIA));
    if (path.startsWith("api/login") || path.startsWith("api/health")) return;
    if (path.startsWith("api/")) return event.respondWith(networkFirst(request, DATA));
    if (request.mode === "navigate") return event.respondWith(staleWhileRevalidate(new Request("./", { credentials: "same-origin" })));
    return event.respondWith(staleWhileRevalidate(request));
  }
  if (url.hostname === "fonts.googleapis.com" || url.hostname === "fonts.gstatic.com" || url.hostname === "raw.githubusercontent.com") {
    event.respondWith(cacheFirst(request, FONTS));
  }
});
