// ReddTTYtui PWA. Vanilla JS, no build step. Talks to the same-origin /api.
// Pure logic (key map, markdown, library, filters, routes) lives in core.js.
"use strict";

const C = window.RTCore;

// OpenIcon Nerd Symbols codepoints (openicon.json, field tui.nerd). Only
// glyphs present in fonts/nerd-openicon.woff2.
const ICONS = {
  home: 0xf06a1, search: 0xf0349, user: 0xf0013, users: 0xf000f, settings: 0xf0493,
  chat: 0xf0ede, up: 0xf005d, back: 0xf004d, image: 0xf0976, refresh: 0xf0450,
  close: 0xf0156, down: 0xf0140, right: 0xf0142, left: 0xf0141, moon: 0xf0594, sun: 0xf05a8,
  external: 0xf03cc, login: 0xf0342, trash: 0xf0a7a, key: 0xf0dd6, globe: 0xf059f,
  zap: 0xf140c, sparkles: 0xf0674, trophy: 0xf053a, rocket: 0xf14df, debate: 0xf12ca,
  check: 0xf012c, add: 0xf0415, minus: 0xf0374, play: 0xf040a, pin: 0xf0931, terminal: 0xf018d,
  reddit: 0xf044d, offline: 0xf05aa, star: 0xf04d2, link: 0xf0339, menu: 0xf035c,
  bookmark: 0xf00c3, more: 0xf01d8, copy: 0xf018f, info: 0xf02fd, mute: 0xf0581, undo: 0xf054c,
  history: 0xf02da, share: 0xf0496, help: 0xf0625, keyboard: 0xf0625, filter: 0xf0233,
};
const SORT_ICON = { best: "star", hot: "zap", new: "sparkles", top: "trophy", rising: "rocket", controversial: "debate", old: "history" };
const SORTS = {
  home: ["best", "hot", "new", "top", "rising", "controversial"],
  popular: ["hot", "new", "top"],
  sub: ["hot", "new", "top", "rising", "controversial"],
  search: ["best", "hot", "new", "top", "controversial"],
};
const COMMENT_SORTS = ["best", "top", "new", "controversial", "old"];
const RANGES = ["hour", "day", "week", "month", "year", "all"];
const RANGE_LABEL = { hour: "Past hour", day: "Today", week: "This week", month: "This month", year: "This year", all: "All time" };
// The terminal app's suggested communities, for a sidebar with no account.
const SUGGESTED = ["rust", "linux", "programming", "technology", "opensource", "unixporn", "webdev", "machinelearning", "askscience", "gaming"];
// The public archive only orders by new and top. A paired account reads
// Reddit; Old Reddit HTML has no "best" home feed.
function sortsFor(kind) {
  if (kind === "saved") return [];
  if (!PUBLIC) return SORTS[kind];
  const acct = sendingAccount();
  if (!acct) return ["new", "top"];
  if (acct.account.kind === "session" && kind === "home") return SORTS.home.filter((s) => s !== "best");
  return SORTS[kind];
}
// Set at boot from /api/health: the shared read-only instance.
let PUBLIC = false;
const RELEASES = "https://github.com/profullstack/reddttytui/releases/latest";

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];
const view = $("#view");
const sortsBar = $("#sorts");
const store = {
  get: (k, d) => { try { const v = localStorage.getItem("rt." + k); return v === null ? d : JSON.parse(v); } catch { return d; } },
  set: (k, v) => { try { localStorage.setItem("rt." + k, JSON.stringify(v)); } catch { /* private mode */ } },
};
const memoryStore = () => { const m = new Map(); return { getItem: (k) => (m.has(k) ? m.get(k) : null), setItem: (k, v) => m.set(k, v) }; };
const lib = C.createLibrary((() => { try { return window.localStorage || memoryStore(); } catch { return memoryStore(); } })());
// Another tab changed the library: drop the cached copy.
addEventListener("storage", (e) => { if (!e.key || e.key.startsWith("rt.")) lib.reload(); });

// ---- recovery ------------------------------------------------------------------
// If the app fails to start (for example a stale copy from an older release),
// offer a one-tap reset instead of leaving a blank page.
async function resetApp() {
  try {
    const regs = (navigator.serviceWorker && navigator.serviceWorker.getRegistrations) ? await navigator.serviceWorker.getRegistrations() : [];
    await Promise.all(regs.map((r) => r.unregister()));
    const keys = await caches.keys();
    await Promise.all(keys.filter((k) => k.startsWith("reddttytui-")).map((k) => caches.delete(k)));
  } catch { /* nothing cached */ }
  location.reload();
}
function showRecovery(reason) {
  const main = document.getElementById("view");
  if (!main || main.children.length) return;
  main.innerHTML = `<div class="error">The app did not start (${String(reason || "unknown error").replace(/[&<>"']/g, "")}).<br><button class="btn" data-reset type="button">Reload the latest version</button></div>`;
}
addEventListener("error", (e) => showRecovery(e.message));
setTimeout(() => showRecovery("timed out"), 15000);
document.addEventListener("click", (e) => { if (e.target.closest && e.target.closest("[data-reset]")) resetApp(); });

const icon = (name) => `<span class="oi" aria-hidden="true">${String.fromCodePoint(ICONS[name] || ICONS.right)}</span>`;
const { esc, fmt } = C;
function when(ts) {
  if (!ts) return "";
  if (settings.timestamps === "absolute") return new Date(ts * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  return C.ago(ts);
}
const fullDate = (ts) => (ts ? new Date(ts * 1000).toLocaleString() : "");

// ---- auth token (non-loopback servers) -------------------------------------
(function captureToken() {
  const m = location.hash.match(/[#&?]token=([A-Za-z0-9._~-]+)/);
  if (m) {
    store.set("token", m[1]);
    history.replaceState(null, "", location.pathname + location.search + "#/");
  }
})();
const token = () => store.get("token", "");

// ---- paired accounts (public instance) ----------------------------------------
// `reddttytui pair` prints <web app>/#/pair/<payload>. The account it holds is
// kept in this browser's localStorage only and sent with each API call in the
// X-Reddtty-Account header, over HTTPS, for that request only.
let pendingPair = null;
function takePairFromHash() {
  const m = location.hash.match(/^#\/pair\/([A-Za-z0-9._-]+)/);
  if (!location.hash.startsWith("#/pair/")) return null;
  // Out of the address bar at once: not in history, bookmarks or screenshots.
  history.replaceState(null, "", location.pathname + location.search + "#/");
  return m ? m[1] : "";
}
pendingPair = takePairFromHash();
const paired = {
  list: () => store.get("paired", []),
  activeId: () => store.get("pairedActive", ""),
  active() { const id = this.activeId(); return id ? this.list().find((p) => p.id === id) || null : null; },
  use(id) { store.set("pairedActive", id || ""); },
  add(account) {
    const id = RTPair.id(account);
    const list = this.list().filter((p) => p.id !== id);
    list.push({ id, label: RTPair.label(account), addedAt: Date.now(), account });
    store.set("paired", list);
    this.use(id);
  },
  remove(id) {
    store.set("paired", this.list().filter((p) => p.id !== id));
    if (this.activeId() === id) this.use("");
  },
};
const secureOrigin = () => location.protocol === "https:" || ["localhost", "127.0.0.1", "[::1]"].includes(location.hostname);
// The paired account for API calls, only on the public instance over HTTPS.
const sendingAccount = () => (PUBLIC && secureOrigin() && window.RTPair ? paired.active() : null);

async function api(path, opts = {}) {
  const headers = { Accept: "application/json", ...(opts.body ? { "Content-Type": "application/json" } : {}) };
  if (token()) headers.Authorization = "Bearer " + token();
  const acct = sendingAccount();
  if (acct) headers[RTPair.HEADER] = RTPair.header(acct.account);
  let res;
  try {
    res = await fetch("api/" + path, { ...opts, headers, body: opts.body ? JSON.stringify(opts.body) : undefined, ...(acct ? { cache: "no-store" } : {}) });
  } catch {
    throw new Error(navigator.onLine === false ? "You are offline, and this page is not saved on this device." : "Could not reach the server.");
  }
  let data = null;
  try { data = await res.json(); } catch { /* empty */ }
  if (!res.ok) throw new Error((data && data.error) || `HTTP ${res.status}`);
  return data;
}

function media(url) {
  if (!url) return "";
  if (url.startsWith("data:")) return url;
  let u = "api/media?url=" + encodeURIComponent(url);
  if (token()) u += "&token=" + encodeURIComponent(token());
  return u;
}

function toast(msg, err = false) {
  const t = $("#toast");
  t.textContent = msg;
  t.className = "toast" + (err ? " err" : "");
  t.hidden = false;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { t.hidden = true; }, err ? 5000 : 2600);
}

async function copy(text, what = "Link") {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Older browsers and plain-HTTP servers: a hidden textarea.
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.cssText = "position:fixed;opacity:0;top:0;left:0";
    document.body.append(ta);
    ta.select();
    let ok = false;
    try { ok = document.execCommand("copy"); } catch { /* no clipboard */ }
    ta.remove();
    if (!ok) { toast(text, false); return; }
  }
  toast(`${what} copied`);
}
const openTab = (url) => { if (url) window.open(url, "_blank", "noopener,noreferrer"); };

// ---- settings ----------------------------------------------------------------
const settings = {
  theme: store.get("theme", "dark"),
  images: store.get("images", true),
  blurNsfw: store.get("blurNsfw", true),
  openEmoji: store.get("openEmoji", true),
  timestamps: store.get("timestamps", "relative"),
  sidebar: store.get("sidebar", true),
};
function themeId() {
  if (settings.theme === "system") return matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
  return C.THEMES.some(([id]) => id === settings.theme) ? settings.theme : "dark";
}
function applySettings() {
  const root = document.documentElement;
  const theme = themeId();
  root.dataset.theme = theme;
  root.classList.toggle("no-openemoji", !settings.openEmoji);
  document.body && document.body.classList.toggle("side-hidden", !settings.sidebar);
  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.content = getComputedStyle(root).getPropertyValue("--bg").trim() || (C.LIGHT_THEMES.includes(theme) ? "#f7f7f8" : "#0b0b0f");
}
function saveSetting(k, v) { settings[k] = v; store.set(k, v); applySettings(); }
applySettings();
matchMedia("(prefers-color-scheme: light)").addEventListener?.("change", applySettings);

// ---- routing -----------------------------------------------------------------
const parseRoute = () => C.parseRoute(location.hash);
const feedHash = (r, extra = {}) => {
  const base = r.feed === "popular" ? "#/popular" : r.feed === "sub" ? `#/r/${encodeURIComponent(r.sub)}` : r.name === "search" ? "#/search" : "#/";
  const q = new URLSearchParams(r.q);
  for (const [k, v] of Object.entries(extra)) { if (v == null || v === "") q.delete(k); else q.set(k, v); }
  const s = q.toString();
  return base + (s ? "?" + s : "");
};

let generation = 0;
let current = { route: { name: "feed", feed: "home", q: new URLSearchParams() } };
async function route() {
  if (location.hash.startsWith("#/pair/")) await openPairLink(takePairFromHash());
  const r = parseRoute();
  const gen = ++generation;
  current = { route: r, hash: location.hash || "#/" };
  document.querySelectorAll(".bottom a").forEach((a) => {
    const n = a.dataset.nav;
    a.classList.toggle("on", (n === "home" && r.name === "feed" && r.feed === "home") || (n === "popular" && r.feed === "popular") || n === r.name);
  });
  if (r.name !== "feed" && r.name !== "search") sortsBar.innerHTML = "";
  closeDrawer();
  updateScope();
  renderSide();
  if (r.name === "post") window.scrollTo(0, 0);
  try {
    if (r.name === "feed") await renderFeed(r, gen);
    else if (r.name === "search") await renderSearch(r, gen);
    else if (r.name === "saved") await renderSaved(r, gen);
    else if (r.name === "groups") await renderGroups(r, gen);
    else if (r.name === "post") await renderPost(r, gen);
    else if (r.name === "accounts") await renderAccounts(r);
    else if (r.name === "pair") await renderPair(r, gen);
    else if (r.name === "settings") await renderSettings();
  } catch (e) {
    if (gen === generation) view.innerHTML = errorBox(e.message, true);
  }
}
const errorBox = (msg, retry) => `<div class="error"><p>${esc(msg)}</p>${navigator.onLine === false ? `<p class="hint">You are offline. Bookmarked posts are in <a href="#/saved">Saved</a>.</p>` : ""}${retry ? `<button class="btn" data-retry type="button">${icon("refresh")} Retry</button>` : ""}</div>`;
const scrollMemory = new Map();
addEventListener("scroll", () => { scrollMemory.set(location.hash || "#/", scrollY); }, { passive: true });
addEventListener("hashchange", route);
// CSP forbids inline handlers, so buttons in rendered HTML are delegated here.
view.addEventListener("click", (e) => {
  if (e.target.closest("[data-retry]")) refresh();
  else if (e.target.closest("[data-back]")) goBack();
});
function goBack() {
  if (history.length > 1 && document.referrer !== location.href) history.back();
  else location.hash = "#/";
}
function refresh() {
  feedCache.delete(current.hash);
  if (current.route.name === "post") { postCache.delete(current.route.id); commentCache.delete(current.route.id); }
  scrollMemory.delete(current.hash);
  route();
}

// ---- sidebar -----------------------------------------------------------------
let subscriptions = null;
// Only signed-in Reddit accounts have subscriptions; skip the request otherwise.
async function loadSubscriptions(accounts) {
  // On the public instance only a paired account has subscriptions.
  if (subscriptions || (PUBLIC && !sendingAccount())) return;
  if (!PUBLIC) {
    const active = accounts && (accounts.find((a) => a.active) || accounts[0]);
    if (!active || active.kind === "demo" || active.kind === "redlib") return;
  }
  try { subscriptions = (await api("subscriptions")).subscriptions || []; } catch { subscriptions = []; }
  renderSide();
}
function renderSide() {
  const side = $("#side");
  const r = current.route;
  const active = (href) => (current.hash === href || (href === "#/" && r.name === "feed" && r.feed === "home") ? " on" : "");
  const nav = (href, ic, label, extra = "") => `<a class="side-item${active(href)}" href="${href}">${icon(ic)}<span>${esc(label)}</span>${extra}</a>`;
  const subLink = (name) => {
    const on = r.feed === "sub" && r.sub.toLowerCase() === name.toLowerCase() ? " on" : "";
    return `<a class="side-item sub${on}" href="#/r/${encodeURIComponent(name)}" data-sub="${esc(name)}"><span class="r">r/</span><span>${esc(name)}</span></a>`;
  };
  const favs = lib.favorites();
  const subs = subscriptions && subscriptions.length ? subscriptions : null;
  const saved = lib.bookmarks().length;
  side.innerHTML = `<div class="side-head">NAVIGATION</div>
    ${nav("#/", "home", "Home")}${nav("#/popular", "zap", "Popular")}${nav("#/saved", "bookmark", "Saved", saved ? `<small>${saved}</small>` : "")}${nav("#/search", "search", "Search")}${nav("#/groups", "users", "Join groups")}
    <div class="side-head">${icon("star")} FAVORITES</div>
    ${favs.length ? favs.map(subLink).join("") : `<p class="side-hint">Press <kbd>f</kbd> or tap ${icon("star")} on a community to add it.</p>`}
    <div class="side-head">${subs ? "SUBSCRIPTIONS" : "COMMUNITIES"}</div>
    ${(subs || SUGGESTED).map(subLink).join("")}
    <p class="side-foot"><kbd>h</kbd> hide · <kbd>?</kbd> help</p>`;
}
function openDrawer() {
  document.body.classList.add("side-open");
  $("#side-scrim").hidden = false;
  $("#menu-btn").setAttribute("aria-expanded", "true");
}
function closeDrawer() {
  document.body.classList.remove("side-open");
  $("#side-scrim").hidden = true;
  $("#menu-btn").setAttribute("aria-expanded", "false");
}
const wide = () => matchMedia("(min-width: 1100px)").matches;
function toggleSidebar() {
  if (wide()) { saveSetting("sidebar", !settings.sidebar); toast(settings.sidebar ? "Sidebar shown" : "Sidebar hidden"); }
  else if (document.body.classList.contains("side-open")) closeDrawer();
  else openDrawer();
}
$("#menu-btn").addEventListener("click", () => { if (wide()) toggleSidebar(); else if (document.body.classList.contains("side-open")) closeDrawer(); else openDrawer(); });
$("#side-scrim").addEventListener("click", closeDrawer);
$("#side").addEventListener("click", (e) => { if (e.target.closest("a")) closeDrawer(); });

// ---- feed --------------------------------------------------------------------
function sortBar(r, kind, title, sort) {
  const options = sortsFor(kind);
  const t = r.q.get("t") || (kind === "search" ? "all" : "day");
  sortsBar.innerHTML =
    `<span class="title">${esc(title)}</span>` +
    options.map((s) => `<a href="${feedHash(r, { sort: s, after: null })}" class="${s === sort ? "on" : ""}">${icon(SORT_ICON[s])}${s}</a>`).join("") +
    (sort === "top" ? `<select aria-label="Time range">${RANGES.map((x) => `<option value="${x}" ${x === t ? "selected" : ""}>${RANGE_LABEL[x]}</option>`).join("")}</select>` : "");
  const sel = $("select", sortsBar);
  if (sel) sel.onchange = () => { location.hash = feedHash(r, { t: sel.value }); };
}

function postPreview(p) {
  const c = p.content || {};
  const hide = settings.blurNsfw && (p.nsfw || p.spoiler);
  const wrap = (inner, badge = "") => `<div class="preview${hide ? " blur" : ""}" data-view="0">${inner}${badge}</div>`;
  if (!settings.images) return p.thumbnail ? `<img class="thumb" loading="lazy" alt="" src="${esc(media(p.thumbnail))}">` : "";
  if (c.kind === "image") return wrap(`<img loading="lazy" decoding="async" alt="" src="${esc(media(c.url))}">`);
  if (c.kind === "gallery" && c.items && c.items.length) return wrap(`<img loading="lazy" decoding="async" alt="" src="${esc(media(c.items[0].url))}">`, `<span class="badge">${icon("image")} ${c.items.length}</span>`);
  if (c.kind === "video" && (c.thumbnail || p.thumbnail)) return wrap(`<img loading="lazy" alt="" src="${esc(media(c.thumbnail || p.thumbnail))}">`, `<span class="play">${icon("play")}</span>${c.duration ? `<span class="badge">${C.duration(c.duration)}</span>` : ""}`);
  if (c.kind === "link" && (c.thumbnail || p.thumbnail)) return `<img class="thumb" loading="lazy" alt="" src="${esc(media(c.thumbnail || p.thumbnail))}">`;
  return "";
}

function tags(p) {
  return (p.stickied ? `<span class="tag pin">${icon("pin")}pinned</span>` : "") +
    (p.nsfw ? `<span class="tag nsfw">nsfw</span>` : "") +
    (p.spoiler ? `<span class="tag spoiler">spoiler</span>` : "") +
    (p.flair ? `<span class="flair">${esc(p.flair)}</span>` : "");
}

function card(p) {
  const domain = C.domainOf(p);
  const read = lib.isRead(p.id);
  const saved = lib.isBookmarked(p.id);
  const c = p.content || {};
  const text = p.is_self || c.kind === "text" ? C.excerpt(p.body, 260) : "";
  return `<article class="card${read ? " read" : ""}" tabindex="-1" data-id="${esc(p.id)}" data-sub="${esc(p.subreddit)}" aria-label="${esc(p.title)}">
    <div class="meta"><a class="sub" href="#/r/${encodeURIComponent(p.subreddit)}">r/${esc(p.subreddit)}</a><span>u/${esc(p.author)}</span><span title="${esc(fullDate(p.created_utc))}">${when(p.created_utc)}</span>${tags(p)}<span class="marks">${saved ? `<span class="mark saved" title="Bookmarked">${icon("bookmark")}</span>` : ""}${read ? "" : `<span class="mark unread" title="Unread">●</span>`}</span></div>
    <h2><a class="title-link" href="#/post/${encodeURIComponent(p.id)}">${esc(p.title)}</a></h2>
    ${text ? `<p class="excerpt">${esc(text)}</p>` : ""}
    ${postPreview(p)}
    <div class="stats"><span class="score">${icon("up")} ${fmt(p.score)}</span><span>${icon("chat")} ${fmt(p.num_comments)}</span>${domain && !domain.startsWith("self.") ? `<span class="domain">${esc(domain)}</span>` : ""}</div>
  </article>`;
}

const postCache = new Map();
const commentCache = new Map();
// Feed pages by hash, so Back returns to the same list, position and
// selection without a refetch, the way the terminal app keeps its feed.
const feedCache = new Map();
const FEED_TTL = 10 * 60 * 1000;

function openPost(id) {
  lib.markRead(id);
  location.hash = "#/post/" + encodeURIComponent(id);
}
view.addEventListener("click", (ev) => {
  const el = ev.target.closest(".card");
  if (!el || !view.contains(el)) return;
  const pv = ev.target.closest(".preview.blur");
  if (pv) { pv.classList.remove("blur"); ev.preventDefault(); return; }
  if (ev.target.closest("a.title-link")) { ev.preventDefault(); openPost(el.dataset.id); return; }
  if (ev.target.closest("a, button")) return;
  if (ev.target.closest(".preview[data-view]") && C.images(postCache.get(el.dataset.id) || {}).length) { openViewer(postCache.get(el.dataset.id), 0); return; }
  openPost(el.dataset.id);
});

// The list in view: posts in order, cards in the DOM, and the selection.
let feed = null;
function cards() { return feed ? $$(".card", feed.list) : []; }
function selectedCard() { return feed && feed.sel >= 0 ? cards()[feed.sel] || null : null; }
function selectedPost() {
  if (current.route.name === "post") return postCache.get(current.route.id) || null;
  const el = selectedCard();
  return el ? postCache.get(el.dataset.id) || null : null;
}
function select(i, scroll = true) {
  const all = cards();
  if (!all.length) return;
  i = Math.max(0, Math.min(all.length - 1, i));
  const prev = selectedCard();
  if (prev) { prev.classList.remove("sel"); prev.removeAttribute("aria-current"); }
  feed.sel = i;
  const el = all[i];
  el.classList.add("sel");
  el.setAttribute("aria-current", "true");
  if (feed.cacheKey && feedCache.get(feed.cacheKey)) feedCache.get(feed.cacheKey).selId = el.dataset.id;
  if (scroll) {
    el.focus({ preventScroll: true });
    el.scrollIntoView({ block: "nearest" });
  }
}
// The card nearest the top third of the viewport (after paging or scrolling).
function cardInView() {
  const y = innerHeight / 3;
  const all = cards();
  let best = 0, dist = Infinity;
  all.forEach((el, i) => { const r = el.getBoundingClientRect(); const d = r.top <= y && r.bottom >= y ? 0 : Math.min(Math.abs(r.top - y), Math.abs(r.bottom - y)); if (d < dist) { dist = d; best = i; } });
  return best;
}

// The first card not hidden under the sticky header: where j starts.
function firstVisible() {
  const top = (document.querySelector('.sorts') || document.querySelector('.top')).getBoundingClientRect().bottom + 4;
  const i = cards().findIndex((el) => el.getBoundingClientRect().bottom > top + 40);
  return i < 0 ? 0 : i;
}

async function pagedList(gen, key, fetchPage, header = "", opts = {}) {
  const cached = feedCache.get(key);
  const fromCache = !!cached && (cached.local || Date.now() - cached.at < FEED_TTL);
  let page;
  let posts;
  if (fromCache) {
    ({ page, posts } = cached);
  } else {
    view.innerHTML = header + skeleton();
    page = await fetchPage(null);
    if (gen !== generation) return;
    posts = page.posts.slice();
    feedCache.set(key, { page, posts, at: Date.now(), selId: null });
  }
  const entry = feedCache.get(key);
  page.posts.forEach((p) => postCache.set(p.id, p));
  posts.forEach((p) => postCache.set(p.id, p));
  const list = document.createElement("div");
  list.className = "list";
  const status = document.createElement("div");
  status.className = "more-status";
  status.setAttribute("aria-live", "polite");
  const sentinel = document.createElement("div");
  sentinel.className = "sentinel";
  view.innerHTML = header;
  view.append(list, status, sentinel);
  const me = { list, status, sel: -1, cacheKey: key, posts, retry: null };
  feed = me;
  let hiddenCount = 0;
  const draw = (items, append) => {
    const shown = items.filter((p) => !lib.hides(p));
    hiddenCount += items.length - shown.length;
    if (!append) list.innerHTML = "";
    list.insertAdjacentHTML("beforeend", shown.map(card).join(""));
  };
  const setStatus = () => {
    const end = !(page.has_more && page.after) && list.children.length;
    status.textContent = [hiddenCount ? `${hiddenCount} hidden by filters` : "", end ? "end" : ""].filter(Boolean).join(" · ");
  };
  me.redraw = () => {
    const keepId = selectedCard() && selectedCard().dataset.id;
    hiddenCount = 0;
    draw(posts, false);
    setStatus();
    if (!list.children.length) list.innerHTML = `<div class="empty">Every post here is hidden by your filters. <a href="#/settings">Edit filters</a></div>`;
    const i = keepId ? cards().findIndex((c) => c.dataset.id === keepId) : -1;
    if (i >= 0) select(i, false);
  };
  if (!posts.length) { view.innerHTML = header + `<div class="empty">${opts.empty || "Nothing here."}</div>`; feed = null; return; }
  draw(posts, false);
  setStatus();
  if (!list.children.length) list.innerHTML = `<div class="empty">Every post here is hidden by your filters. <a href="#/settings">Edit filters</a></div>`;
  // Back to a cached list: same position and the same selected post.
  if (fromCache) {
    const y = scrollMemory.get(key);
    requestAnimationFrame(() => window.scrollTo(0, y || 0));
    const i = entry.selId ? cards().findIndex((c) => c.dataset.id === entry.selId) : -1;
    if (i >= 0) select(i, false);
  } else window.scrollTo(0, 0);
  if (!fetchPage) return;
  let busy = false;
  const more = async () => {
    if (busy || me.retry || !page.has_more || !page.after || gen !== generation) return;
    busy = true;
    status.innerHTML = `<span class="spinner"></span>`;
    try {
      const next = await fetchPage(page.after);
      if (gen !== generation) return;
      page = next;
      next.posts.forEach((p) => postCache.set(p.id, p));
      posts.push(...next.posts);
      Object.assign(entry, { page: next, at: Date.now() });
      draw(next.posts, true);
      setStatus();
    } catch (e) {
      if (gen !== generation) return;
      status.innerHTML = `${esc(e.message)} · <button class="linkish" type="button" data-more-retry>Retry (R)</button>`;
      me.retry = () => { me.retry = null; more(); };
      $("[data-more-retry]", status).onclick = me.retry;
    } finally { busy = false; }
  };
  const io = new IntersectionObserver((entries) => {
    if (gen !== generation) { io.disconnect(); return; }
    if (entries.some((e) => e.isIntersecting)) more();
  }, { rootMargin: "1200px" });
  io.observe(sentinel);
}
const skeleton = () => `<div class="list skeleton" aria-busy="true" aria-label="Loading">${'<div class="ghost"><div class="bar w30"></div><div class="bar w80"></div><div class="bar w60"></div></div>'.repeat(4)}</div>`;

async function renderFeed(r, gen) {
  const kind = r.feed;
  const options = sortsFor(kind);
  const sort = options.includes(r.q.get("sort")) ? r.q.get("sort") : options[0];
  const title = kind === "home" ? "Home" : kind === "popular" ? "Popular" : "r/" + r.sub;
  sortBar(r, kind, title, sort);
  $("#go-input").value = "";
  const sub = kind === "home" ? "home" : kind === "popular" ? "popular" : r.sub;
  const t = r.q.get("t") || "day";
  const header = kind === "sub" ? subHeader(r.sub) : "";
  await pagedList(gen, current.hash, (after) => {
    const qs = new URLSearchParams({ sub, sort, limit: "25" });
    if (sort === "top") qs.set("t", t);
    if (after) qs.set("after", after);
    return api("feed?" + qs);
  }, header);
  if (kind === "sub" && gen === generation) fillSubHeader(r.sub, gen);
}

// The community header on r/ pages: the terminal app's ABOUT pane.
const subInfoCache = new Map();
function subHeader(name) {
  const fav = lib.isFavorite(name);
  return `<section class="subhead" data-sub="${esc(name)}">
    <div class="subhead-main"><h1>r/${esc(name)}</h1><p class="subhead-title"></p><p class="subhead-stats"></p></div>
    <div class="subhead-actions">
      <button class="btn${fav ? " on" : ""}" type="button" data-fav="${esc(name)}" aria-pressed="${fav}">${icon("star")} ${fav ? "Favorite" : "Add favorite"}</button>
      <button class="icon-btn" type="button" data-info="${esc(name)}" aria-label="Community info (i)" title="Community info (i)">${icon("info")}</button>
      <button class="icon-btn" type="button" data-search-in="${esc(name)}" aria-label="Search r/${esc(name)} (/)" title="Search r/${esc(name)} (/)">${icon("search")}</button>
    </div></section>`;
}
async function subInfo(name) {
  const key = name.toLowerCase();
  if (!subInfoCache.has(key)) subInfoCache.set(key, api("subreddit/" + encodeURIComponent(name)).catch((e) => { subInfoCache.delete(key); throw e; }));
  return subInfoCache.get(key);
}
async function fillSubHeader(name, gen) {
  try {
    const s = await subInfo(name);
    if (gen !== generation) return;
    const head = $(".subhead", view);
    if (!head) return;
    $(".subhead-title", head).textContent = s.title && s.title !== s.name ? s.title : "";
    $(".subhead-stats", head).textContent = [s.subscribers ? fmt(s.subscribers) + " members" : "", s.active_users ? fmt(s.active_users) + " online" : "", s.over18 ? "NSFW" : ""].filter(Boolean).join(" · ");
  } catch { /* the archive may not know the community: the header still works */ }
}
view.addEventListener("click", (e) => {
  const fav = e.target.closest("[data-fav]");
  if (fav) { toggleFavorite(fav.dataset.fav); return; }
  const info = e.target.closest("[data-info]");
  if (info) { openInfo(info.dataset.info); return; }
  const s = e.target.closest("[data-search-in]");
  if (s) focusGo("", s.dataset.searchIn);
});
function toggleFavorite(name) {
  const on = lib.toggleFavorite(name);
  if (on === null) return;
  toast(on ? `r/${name} added to favorites` : `r/${name} removed from favorites`);
  $$("[data-fav]").forEach((b) => { if (b.dataset.fav.toLowerCase() === name.toLowerCase()) { b.classList.toggle("on", on); b.setAttribute("aria-pressed", on); b.innerHTML = `${icon("star")} ${on ? "Favorite" : "Add favorite"}`; } });
  renderSide();
}

async function renderSearch(r, gen) {
  const q = r.q.get("q") || "";
  const sort = sortsFor("search").includes(r.q.get("sort")) ? r.q.get("sort") : sortsFor("search")[0];
  const sub = r.q.get("sub") || "";
  if (!q) {
    sortsBar.innerHTML = "";
    feed = null;
    view.innerHTML = `<div class="empty">${icon("search")} Type a search in the box above, or <code class="inline">r/name</code> to open a subreddit. In a community, <kbd>/</kbd> searches it and <kbd>Tab</kbd> switches to all of Reddit.</div>`;
    focusGo("", sub);
    return;
  }
  $("#go-input").value = q;
  sortBar(r, "search", "Search", sort);
  const scope = sub
    ? `<div class="scope">Searching <b>r/${esc(sub)}</b> · <a href="${feedHash(r, { sub: null, after: null })}">search all of Reddit</a></div>`
    : `<div class="scope">Searching all of Reddit for <b>${esc(q)}</b></div>`;
  await pagedList(gen, current.hash, (after) => {
    const qs = new URLSearchParams({ q, sort, limit: "25" });
    if (sub) qs.set("sub", sub);
    if (sort === "top") qs.set("t", r.q.get("t") || "all");
    if (after) qs.set("after", after);
    return api("search?" + qs);
  }, scope, { empty: `No posts match <b>${esc(q)}</b>${sub ? ` in r/${esc(sub)}` : ""}.` });
}

// ---- pit.world groups ----------------------------------------------------------
// Usenet-style newsgroups at social.<name>.pit.world: 10 suggestions, type to
// filter, join (a server subscription when the app runs locally with a groups
// account; otherwise a favorite on this device), open on its own site.
function groupHome(name) {
  // A group lives on the name it starts with; the first two labels are close
  // enough for a link (the site redirects within its own name).
  const parts = String(name).split(".");
  const host = parts.length > 2 ? parts.slice(0, 2).join(".") : name;
  const path = parts.length > 2 ? `g/${encodeURIComponent(name)}` : "";
  return `https://social.${host}.pit.world/${path}`;
}
async function renderGroups(r, gen) {
  const q = r.q.get("q") || "";
  sortsBar.innerHTML = `<span class="title">${icon("users")} Join groups</span><span class="sorts-hint">pit.world groups · Usenet-style, plain text</span>`;
  view.innerHTML = `<div class="groups">
    <input id="groups-q" class="groups-q" type="search" placeholder="Filter: alt.2600, astro, comp.lang…" value="${esc(q)}" autocomplete="off">
    <p class="side-hint" id="groups-hint">${q ? "Searching…" : "Suggestions. Type to search every name; a.b that does not exist yet is created when opened."}</p>
    <div id="groups-list" class="groups-list"></div>
  </div>`;
  const input = $("#groups-q");
  const list = $("#groups-list");
  let seq = 0;
  const load = async (text) => {
    const mine = ++seq;
    $("#groups-hint").textContent = text ? "Searching…" : "Suggestions. Type to search every name; a.b that does not exist yet is created when opened.";
    let groups = [];
    try { groups = (await api("groups?" + new URLSearchParams({ q: text, limit: "10" }))).groups || []; }
    catch (e) { if (mine === seq) list.innerHTML = `<p class="empty">${esc(e.message || String(e))}</p>`; return; }
    if (mine !== seq || gen !== generation) return;
    if (text) $("#groups-hint").textContent = groups.length ? "Matches" : "No groups match.";
    const favs = lib.favorites().map((f) => f.toLowerCase());
    list.innerHTML = groups.map((g) => {
      const on = g.joined || favs.includes(g.name.toLowerCase());
      const detail = [g.description, g.kind === "hierarchy" ? "all groups" : "", g.threads ? `${g.threads} threads` : ""].filter(Boolean).join(" · ");
      return `<div class="group-row">
        <a class="group-name" href="${esc(groupHome(g.name))}" target="_blank" rel="noopener noreferrer">${esc(g.name)}</a>
        <span class="group-detail">${esc(detail)}</span>
        <button class="btn group-join" data-group="${esc(g.name)}" data-kind="${esc(g.kind)}" data-on="${on ? 1 : 0}">${on ? "Joined" : "Join"}</button>
      </div>`;
    }).join("");
  };
  let timer = 0;
  input.addEventListener("input", () => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      history.replaceState(null, "", input.value ? `#/groups?q=${encodeURIComponent(input.value)}` : "#/groups");
      load(input.value.trim());
    }, 200);
  });
  list.addEventListener("click", async (event) => {
    const button = event.target.closest(".group-join");
    if (!button) return;
    const name = button.dataset.group;
    const on = button.dataset.on !== "1";
    // Locally, a group (not a whole hierarchy) joins on the server when a
    // groups account is signed in; otherwise it is a favorite here.
    if (!PUBLIC && button.dataset.kind === "group") {
      try {
        await api("groups/join", { method: "POST", body: { name, on } });
        button.dataset.on = on ? "1" : "0";
        button.textContent = on ? "Joined" : "Join";
        toast(on ? `Joined ${name}` : `Left ${name}`);
        return;
      } catch { /* no groups account: fall back to a favorite */ }
    }
    const isFav = lib.favorites().some((f) => f.toLowerCase() === name.toLowerCase());
    if (isFav === on) return;
    lib.toggleFavorite(name);
    button.dataset.on = on ? "1" : "0";
    button.textContent = on ? "Joined" : "Join";
    toast(on ? `${name} saved to favorites` : `${name} removed`);
    renderSide();
  });
  input.focus();
  await load(q);
}

async function renderSaved(r, gen) {
  sortsBar.innerHTML = `<span class="title">${icon("bookmark")} Saved</span><span class="sorts-hint">stored on this device · <kbd>d</kbd> removes</span>`;
  // Bookmarks have no network pages: one fixed page, newest first. The old
  // entry's selection survives so Back lands on the same bookmark.
  const posts = lib.bookmarks().map((s) => s.post);
  const old = feedCache.get(current.hash);
  feedCache.set(current.hash, { page: { posts, has_more: false, after: null }, posts: posts.slice(), at: Date.now(), selId: old ? old.selId : null, local: true });
  await pagedList(gen, current.hash, null, "", { empty: `No bookmarks yet. Press <kbd>b</kbd> on a post, or tap ${icon("bookmark")} Save in a post. Bookmarks stay on this device and work offline.` });
}

// ---- post + comments -----------------------------------------------------------
function postMedia(p) {
  const c = p.content || {};
  const hide = settings.blurNsfw && (p.nsfw || p.spoiler) ? " blur" : "";
  if (c.kind === "image") return `<div class="preview${hide}" data-view="0"><img alt="" src="${esc(media(c.url))}"></div>`;
  if (c.kind === "gallery" && c.items) {
    return `<div class="gallery${hide}">${c.items.map((i, n) => `<figure data-view="${n}"><img loading="lazy" alt="${esc(i.caption || "")}" src="${esc(media(i.url))}">${i.caption ? `<figcaption>${esc(i.caption)}</figcaption>` : ""}</figure>`).join("")}</div><p class="gallery-hint">${c.items.length} images · swipe, or tap to open the viewer (<kbd>v</kbd>)</p>`;
  }
  if (c.kind === "video") {
    const th = c.thumbnail || p.thumbnail;
    return (th ? `<a class="preview${hide}" href="${esc(c.url)}" target="_blank" rel="noopener noreferrer"><img alt="" src="${esc(media(th))}"><span class="play">${icon("play")}</span>${c.duration ? `<span class="badge">${C.duration(c.duration)}</span>` : ""}</a>` : "") +
      `<a class="linkout" href="${esc(c.url)}" target="_blank" rel="noopener noreferrer">${icon("play")}<span>${esc(c.url)}</span></a>`;
  }
  if (c.kind === "link") return `<a class="linkout" href="${esc(c.url)}" target="_blank" rel="noopener noreferrer">${icon("external")}<span>${esc(c.url)}</span></a>`;
  if (c.kind === "removed") return `<div class="notice">This post was removed.</div>`;
  return "";
}

function commentHtml(c, op, depth = 0) {
  const d = Math.min(depth, 7);
  if (c.is_more) {
    if (!c.more_children || !c.more_children.length) {
      // Reddit's "continue this thread": only the website can show it.
      const parent = (c.parent_id || "").replace(/^t1_/, "");
      return `<a class="more-link continue" data-depth="${d}" href="${esc(parent ? C.commentPermalink(current.post || {}, parent) : C.permalink(current.post || {}))}" target="_blank" rel="noopener noreferrer">${icon("external")} continue this thread on Reddit</a>`;
    }
    const n = c.more_count || c.more_children.length;
    return `<button class="more-link" type="button" data-depth="${d}" data-more="${esc(c.id)}" data-children="${esc(c.more_children.join(","))}">${icon("down")} load ${n} more ${n === 1 ? "reply" : "replies"}</button>`;
  }
  const kids = (c.replies || []).map((x) => commentHtml(x, op, depth + 1)).join("");
  const count = C.countReplies(c);
  const isOp = op && c.author && c.author.toLowerCase() === op.toLowerCase();
  const mod = c.distinguished && c.distinguished !== "null";
  const link = current.post ? C.commentPermalink(current.post, c) : "";
  return `<div class="comment d${d}${isOp ? " is-op" : ""}" data-id="${esc(c.id)}" data-author="${esc(c.author)}" data-depth="${d}">
    <div class="c-head" tabindex="-1" role="button" aria-expanded="true"><span class="toggle">${icon("down")}</span><span class="author${isOp ? " op" : ""}${mod ? " mod" : ""}">${c.deleted ? "[deleted]" : "u/" + esc(c.author)}</span>${isOp ? `<span class="tag op-tag">OP</span>` : ""}${mod ? `<span class="tag mod-tag">${esc(c.distinguished)}</span>` : ""}<span class="score">${icon("up")}${fmt(c.score)}</span><a class="age" href="${esc(link)}" target="_blank" rel="noopener noreferrer" title="${esc(fullDate(c.created_utc))} · open on Reddit">${when(c.created_utc)}</a><span class="hidden-count">${count ? `+${count} hidden` : ""}</span></div>
    <div class="c-body md">${c.removed ? "<p><em>[removed]</em></p>" : C.markdown(c.body)}</div>
    ${kids ? `<div class="replies">${kids}</div>` : ""}
  </div>`;
}

function postActions(p) {
  const saved = lib.isBookmarked(p.id);
  const read = lib.isRead(p.id);
  const imgs = C.images(p).length;
  return `<div class="actions" role="toolbar" aria-label="Post actions">
    <button class="act${saved ? " on" : ""}" type="button" data-act="bookmark" aria-pressed="${saved}" title="Bookmark (b)">${icon("bookmark")}<span>${saved ? "Saved" : "Save"}</span></button>
    <button class="act" type="button" data-act="toggleRead" title="Toggle read (m)">${icon("check")}<span>${read ? "Mark unread" : "Mark read"}</span></button>
    ${imgs ? `<button class="act" type="button" data-act="viewer" title="Image viewer (v)">${icon("image")}<span>View${imgs > 1 ? ` ${imgs}` : ""}</span></button>` : ""}
    <button class="act" type="button" data-act="openLink" title="Open link (o)">${icon("external")}<span>Open</span></button>
    <button class="act" type="button" data-act="copyLink" title="Copy permalink (y)">${icon("copy")}<span>Copy link</span></button>
    <button class="act" type="button" data-act="postMenu" aria-haspopup="dialog" title="More">${icon("more")}<span>More</span></button>
  </div>`;
}

async function renderPost(r, gen) {
  sortsBar.innerHTML = "";
  feed = null;
  const id = r.id;
  const csort = COMMENT_SORTS.includes(r.q.get("sort")) ? r.q.get("sort") : "best";
  // Opening a post marks it read, as in the terminal app.
  lib.markRead(id);
  let post = postCache.get(id) || (lib.bookmarks().find((s) => s.post.id === id) || {}).post;
  const head = (p) => `<button class="back" data-back type="button">${icon("back")} back <kbd>Esc</kbd></button>
    <article class="post" id="post-body">
      <div class="meta"><a class="sub" href="#/r/${encodeURIComponent(p.subreddit)}">r/${esc(p.subreddit)}</a><span>u/${esc(p.author)}</span><span title="${esc(fullDate(p.created_utc))}">${when(p.created_utc)}</span>${tags(p)}</div>
      <h1>${esc(p.title)}</h1>
      ${postMedia(p)}
      ${p.body ? `<div class="md">${C.markdown(p.body)}</div>` : ""}
      <div class="stats"><span class="score">${icon("up")} ${fmt(p.score)}</span><span>${icon("chat")} ${fmt(p.num_comments)}</span>${p.locked ? `<span>locked</span>` : ""}<a class="domain" href="${esc(C.permalink(p))}" target="_blank" rel="noopener noreferrer">${icon("reddit")} reddit</a></div>
      ${postActions(p)}
    </article>
    <div class="comments-head" id="comments-head"><h2>${icon("chat")} Comments</h2>
      <div class="c-tools">
        <button class="icon-btn" type="button" data-act="nextUnread" title="Next unread comment (n)" aria-label="Next unread comment">${icon("right")}</button>
        <button class="icon-btn" type="button" data-act="collapseAll" title="Collapse / expand all (z)" aria-label="Collapse or expand all">${icon("minus")}</button>
        <button class="icon-btn" type="button" data-act="opOnly" title="OP only (O)" aria-label="Only the original poster" aria-pressed="false">${icon("user")}</button>
        <select id="csort" aria-label="Comment sort (s)">${COMMENT_SORTS.map((s) => `<option value="${s}" ${s === csort ? "selected" : ""}>${s}</option>`).join("")}</select>
      </div>
    </div>
    <div id="comments" aria-live="polite"><div class="loading"><span class="spinner"></span></div></div>`;
  if (post) { current.post = post; view.innerHTML = head(post); }
  else view.innerHTML = `<div class="loading"><span class="spinner"></span></div>`;
  if (!post) {
    post = await api("post/" + encodeURIComponent(id));
    if (gen !== generation) return;
    postCache.set(id, post);
    current.post = post;
    view.innerHTML = head(post);
  }
  $("#csort").onchange = (e) => { location.hash = `#/post/${encodeURIComponent(id)}?sort=${e.target.value}`; };
  const box = $("#comments");
  current.comments = null;
  current.csel = null;
  try {
    const key = id + "|" + csort;
    const data = commentCache.get(key) || await api(`comments/${encodeURIComponent(id)}?sort=${encodeURIComponent(csort)}`);
    if (gen !== generation) return;
    commentCache.set(key, data);
    current.comments = data.comments;
    box.innerHTML = data.comments.length ? data.comments.map((c) => commentHtml(c, post.author)).join("") : `<div class="empty">No comments yet.</div>`;
    const target = r.q.get("c");
    if (target) { const row = $(`.comment[data-id="${CSS.escape(target)}"] > .c-head`, box); if (row) selectRow(row); }
  } catch (e) {
    box.innerHTML = errorBox(e.message, true);
  }
}
view.addEventListener("click", (e) => {
  const act = e.target.closest("[data-act]");
  if (act && view.contains(act)) { e.preventDefault(); run(act.dataset.act); return; }
  const more = e.target.closest(".more-link[data-more]");
  if (more) { loadMore(more); return; }
  const h = e.target.closest(".c-head");
  if (h && !e.target.closest("a")) { selectRow(h, false); toggleComment(h.parentElement); return; }
  const fig = e.target.closest("#post-body [data-view]");
  if (fig && current.post && !fig.classList.contains("blur") && !fig.closest(".blur") && !e.target.closest("a")) { openViewer(current.post, Number(fig.dataset.view) || 0); return; }
  const blur = e.target.closest("#post-body .blur");
  if (blur) { e.preventDefault(); blur.classList.remove("blur"); }
});
view.addEventListener("click", (e) => { const s = e.target.closest(".spoiler"); if (s) s.classList.add("shown"); });

function toggleComment(c, force) {
  if (!c) return;
  const on = c.classList.toggle("collapsed", force);
  const head = $(":scope > .c-head", c);
  if (head) head.setAttribute("aria-expanded", String(!on));
}
// Rows the keyboard walks: comment headers and load-more buttons in view.
const visible = (el) => (el.checkVisibility ? el.checkVisibility() : el.offsetParent !== null);
function rows() { return $$("#comments .c-head, #comments .more-link").filter(visible); }
function selectRow(row, scroll = true) {
  if (current.csel) current.csel.classList.remove("sel");
  current.csel = row;
  if (!row) return;
  row.classList.add("sel");
  if (scroll) {
    row.focus({ preventScroll: true });
    const r = row.getBoundingClientRect();
    const top = 120, bottom = innerHeight - 90;
    if (r.top < top || r.bottom > bottom) window.scrollBy({ top: r.top - innerHeight * 0.3 });
  }
}
function moveRow(delta) {
  const all = rows();
  if (!all.length) return;
  const i = current.csel ? all.indexOf(current.csel) : -1;
  if (i < 0) { selectRow(all[delta > 0 ? 0 : all.length - 1]); return; }
  selectRow(all[Math.max(0, Math.min(all.length - 1, i + delta))]);
}
const rowComment = (row) => (row && row.classList.contains("c-head") ? row.parentElement : null);

async function loadMore(btn) {
  if (btn.disabled || !current.post) return;
  btn.disabled = true;
  const label = btn.innerHTML;
  btn.innerHTML = `<span class="spinner"></span> loading more replies…`;
  try {
    const sort = COMMENT_SORTS.includes(current.route.q.get("sort")) ? current.route.q.get("sort") : "best";
    const data = await api(`more/${encodeURIComponent(current.post.id)}?children=${encodeURIComponent(btn.dataset.children)}&sort=${sort}`);
    const depth = Number(btn.dataset.depth) || 0;
    if (current.comments) C.replaceMore(current.comments, btn.dataset.more, data.comments);
    const tmp = document.createElement("div");
    tmp.innerHTML = data.comments.map((c) => commentHtml(c, current.post.author, depth)).join("");
    const first = tmp.firstElementChild;
    btn.replaceWith(...tmp.childNodes);
    if (first) selectRow(first.matches(".comment") ? $(":scope > .c-head", first) : first);
  } catch (e) {
    btn.disabled = false;
    btn.innerHTML = label;
    toast(PUBLIC && !sendingAccount() ? "The public archive cannot load more replies. Open the thread on Reddit." : e.message, true);
  }
}

// ---- image viewer ----------------------------------------------------------------
const viewer = { post: null, items: [], i: 0, zoom: 1 };
function openViewer(post, i = 0) {
  const items = C.images(post || {});
  if (!items.length) { toast("This post has no image."); return; }
  Object.assign(viewer, { post, items, i: Math.max(0, Math.min(items.length - 1, i)), zoom: 1 });
  const dlg = $("#viewer");
  dlg.innerHTML = `<div class="vw-top"><span class="vw-count"></span><span class="vw-title">${esc(post.title || "")}</span>
      <button class="icon-btn" type="button" data-vw="zoomOut" aria-label="Zoom out (-)">${icon("minus")}</button>
      <button class="icon-btn" type="button" data-vw="zoomIn" aria-label="Zoom in (+)">${icon("add")}</button>
      <button class="icon-btn" type="button" data-vw="openImage" aria-label="Open image (o)">${icon("external")}</button>
      <button class="icon-btn" type="button" data-vw="close" aria-label="Close (Esc)">${icon("close")}</button></div>
    <div class="vw-stage"><img alt=""></div>
    <button class="vw-nav prev" type="button" data-vw="prevImage" aria-label="Previous image">${icon("left")}</button>
    <button class="vw-nav next" type="button" data-vw="nextImage" aria-label="Next image">${icon("right")}</button>
    <p class="vw-caption"></p>
    <div class="vw-thumbs">${items.length > 1 ? items.map((it, n) => `<button type="button" data-vw-go="${n}" aria-label="Image ${n + 1}"><img loading="lazy" alt="" src="${esc(media(it.url))}"></button>`).join("") : ""}</div>`;
  drawViewer();
  if (!dlg.open) dlg.showModal();
}
function drawViewer() {
  const dlg = $("#viewer");
  const it = viewer.items[viewer.i];
  const img = $(".vw-stage img", dlg);
  img.src = media(it.url);
  img.alt = it.caption || "";
  img.style.width = viewer.zoom > 1 ? `${viewer.zoom * 100}%` : "";
  dlg.classList.toggle("zoomed", viewer.zoom > 1);
  $(".vw-count", dlg).textContent = viewer.items.length > 1 ? `${viewer.i + 1} / ${viewer.items.length}` : "";
  $(".vw-caption", dlg).textContent = it.caption || "";
  $$(".vw-thumbs button", dlg).forEach((b, n) => b.classList.toggle("on", n === viewer.i));
  $$(".vw-nav", dlg).forEach((b) => { b.hidden = viewer.items.length < 2; });
}
const viewerActions = {
  prevImage: () => { viewer.i = (viewer.i - 1 + viewer.items.length) % viewer.items.length; viewer.zoom = 1; drawViewer(); },
  nextImage: () => { viewer.i = (viewer.i + 1) % viewer.items.length; viewer.zoom = 1; drawViewer(); },
  firstImage: () => { viewer.i = 0; viewer.zoom = 1; drawViewer(); },
  lastImage: () => { viewer.i = viewer.items.length - 1; viewer.zoom = 1; drawViewer(); },
  zoomIn: () => { viewer.zoom = Math.min(4, viewer.zoom + 0.5); drawViewer(); },
  zoomOut: () => { viewer.zoom = Math.max(1, viewer.zoom - 0.5); drawViewer(); },
  zoomReset: () => { viewer.zoom = 1; drawViewer(); },
  panLeft: () => $("#viewer .vw-stage").scrollBy(-80, 0),
  panRight: () => $("#viewer .vw-stage").scrollBy(80, 0),
  panUp: () => $("#viewer .vw-stage").scrollBy(0, -80),
  panDown: () => $("#viewer .vw-stage").scrollBy(0, 80),
  openImage: () => openTab(viewer.items[viewer.i].url),
  copyImage: () => copy(viewer.items[viewer.i].url, "Image URL"),
  openReddit: () => openTab(C.permalink(viewer.post)),
  close: () => $("#viewer").close(),
};
$("#viewer").addEventListener("click", (e) => {
  const b = e.target.closest("[data-vw]");
  if (b) { viewerActions[b.dataset.vw](); return; }
  const g = e.target.closest("[data-vw-go]");
  if (g) { viewer.i = Number(g.dataset.vwGo); viewer.zoom = 1; drawViewer(); return; }
  if (e.target.id === "viewer" || e.target.classList.contains("vw-stage")) $("#viewer").close();
});
// Swipe left or right to change image (touch, not zoomed).
(function swipe() {
  let x0 = null, y0 = 0;
  const dlg = $("#viewer");
  dlg.addEventListener("pointerdown", (e) => { if (e.pointerType !== "mouse" && viewer.zoom === 1) { x0 = e.clientX; y0 = e.clientY; } });
  dlg.addEventListener("pointerup", (e) => {
    if (x0 === null) return;
    const dx = e.clientX - x0, dy = e.clientY - y0;
    x0 = null;
    if (Math.abs(dx) > 50 && Math.abs(dx) > Math.abs(dy) * 1.5 && viewer.items.length > 1) (dx < 0 ? viewerActions.nextImage : viewerActions.prevImage)();
  });
})();

// ---- community info --------------------------------------------------------------
async function openInfo(name) {
  if (!name) { toast("No community selected."); return; }
  const dlg = $("#modal");
  const fav = lib.isFavorite(name);
  dlg.innerHTML = `<div class="m-head"><h2>${icon("info")} r/${esc(name)}</h2><button class="icon-btn" type="button" data-close aria-label="Close">${icon("close")}</button></div>
    <div class="info-body"><div class="loading"><span class="spinner"></span></div></div>
    <div class="row m-actions">
      <a class="btn" href="#/r/${encodeURIComponent(name)}" data-close>${icon("right")} Open feed</a>
      <button class="btn${fav ? " on" : ""}" type="button" data-fav="${esc(name)}" aria-pressed="${fav}">${icon("star")} ${fav ? "Favorite" : "Add favorite"}</button>
      <button class="btn" type="button" data-search-in="${esc(name)}" data-close>${icon("search")} Search here</button>
      <a class="btn" href="https://www.reddit.com/r/${encodeURIComponent(name)}/" target="_blank" rel="noopener noreferrer">${icon("reddit")} Reddit</a>
    </div>`;
  modal.open("info");
  try {
    const s = await subInfo(name);
    if (!dlg.open) return;
    $(".info-body", dlg).innerHTML = `${s.title && s.title !== s.name ? `<p class="info-title">${esc(s.title)}</p>` : ""}
      <p class="info-stats">${[s.subscribers ? fmt(s.subscribers) + " members" : "", s.active_users ? fmt(s.active_users) + " online" : "", s.created_utc ? "since " + new Date(s.created_utc * 1000).getFullYear() : "", s.over18 ? "NSFW" : ""].filter(Boolean).join(" · ")}</p>
      ${s.description ? `<div class="md">${C.markdown(s.description)}</div>` : `<p class="hint">No description.</p>`}`;
  } catch (e) {
    if (dlg.open) $(".info-body", dlg).innerHTML = `<p class="hint">Community info is not available here (${esc(e.message)}).</p>`;
  }
}
$("#modal").addEventListener("click", (e) => {
  if (e.target.id === "modal") { modal.close(); return; }
  if (e.target.closest("[data-close]")) modal.close();
  const fav = e.target.closest("[data-fav]");
  if (fav) toggleFavorite(fav.dataset.fav);
  const s = e.target.closest("[data-search-in]");
  if (s) focusGo("", s.dataset.searchIn);
});

// ---- menus: sort, range, palette, post menu ------------------------------------------
// One <dialog id="modal"> serves every small menu; `modal.kind` says which.
const modal = {
  kind: null, items: [], i: 0, range: "day",
  open(kind) {
    this.kind = kind;
    const dlg = $("#modal");
    if (!dlg.open) dlg.showModal();
  },
  close() { const dlg = $("#modal"); if (dlg.open) dlg.close(); },
};
$("#modal").addEventListener("close", () => { modal.kind = null; });

function openSortMenu(rangeRow = false) {
  const r = current.route;
  const isPost = r.name === "post";
  if (!isPost && r.name !== "feed" && r.name !== "search") return;
  let options, cur;
  if (isPost) { options = COMMENT_SORTS; cur = COMMENT_SORTS.includes(r.q.get("sort")) ? r.q.get("sort") : "best"; }
  else {
    const kind = r.name === "search" ? "search" : r.feed;
    options = sortsFor(kind) || [];
    cur = options.includes(r.q.get("sort")) ? r.q.get("sort") : options[0];
  }
  if (!options.length) return;
  const hasRange = !isPost && options.includes("top");
  modal.items = options.map((s) => ({ sort: s })).concat(hasRange ? [{ range: true }] : []);
  modal.range = r.q.get("t") || (r.name === "search" ? "all" : "day");
  modal.i = rangeRow && hasRange ? modal.items.length - 1 : Math.max(0, options.indexOf(cur));
  modal.cur = cur;
  drawSortMenu();
  modal.open("sort");
}
function drawSortMenu() {
  const dlg = $("#modal");
  dlg.innerHTML = `<div class="m-head"><h2>${current.route.name === "post" ? "Comment sort" : "Sort"}</h2><button class="icon-btn" type="button" data-close aria-label="Close">${icon("close")}</button></div>
    <div class="m-list" role="listbox">${modal.items.map((it, n) => it.range
      ? `<div class="m-item range${n === modal.i ? " sel" : ""}" role="option" data-n="${n}"><span>Top time range</span><span class="range-ctl"><button type="button" data-range="-1" aria-label="Shorter range">${icon("left")}</button><b>${RANGE_LABEL[modal.range]}</b><button type="button" data-range="1" aria-label="Longer range">${icon("right")}</button></span></div>`
      : `<button class="m-item${n === modal.i ? " sel" : ""}${it.sort === modal.cur ? " cur" : ""}" type="button" role="option" data-n="${n}">${icon(SORT_ICON[it.sort])} ${it.sort}${it.sort === modal.cur ? " · current" : ""}</button>`).join("")}</div>
    <p class="m-foot"><kbd>j</kbd>/<kbd>k</kbd> move · <kbd>Enter</kbd> apply · <kbd>h</kbd>/<kbd>l</kbd> range · <kbd>Esc</kbd> close</p>`;
}
function applySort() {
  const it = modal.items[modal.i];
  const r = current.route;
  modal.close();
  if (r.name === "post") { location.hash = `#/post/${encodeURIComponent(r.id)}?sort=${it.sort}`; return; }
  if (it.range) { location.hash = feedHash(r, { sort: "top", t: modal.range, after: null }); return; }
  location.hash = feedHash(r, { sort: it.sort, t: it.sort === "top" ? modal.range : null, after: null });
}
function cycleRange(d) {
  const i = RANGES.indexOf(modal.range);
  modal.range = RANGES[(i + d + RANGES.length) % RANGES.length];
  drawSortMenu();
}
$("#modal").addEventListener("click", (e) => {
  if (modal.kind === "sort") {
    const rb = e.target.closest("[data-range]");
    if (rb) { const n = modal.items.findIndex((it) => it.range); modal.i = n; cycleRange(Number(rb.dataset.range)); return; }
    const it = e.target.closest(".m-item[data-n]");
    if (it && !it.classList.contains("range")) { modal.i = Number(it.dataset.n); applySort(); }
    else if (it) { modal.i = Number(it.dataset.n); applySort(); }
  } else if (modal.kind === "palette" || modal.kind === "postmenu") {
    const it = e.target.closest(".m-item[data-n]");
    if (it) { modal.i = Number(it.dataset.n); runMenuItem(); }
  }
});

function commands() {
  const r = current.route;
  const list = [
    { label: "Search posts", run: () => focusGo("", r.feed === "sub" ? r.sub : "") },
    { label: "Go to subreddit", run: () => run("goSub") },
    { label: "Home", run: () => { location.hash = "#/"; } },
    { label: "Popular", run: () => { location.hash = "#/popular"; } },
    { label: "Open bookmarks", run: () => { location.hash = "#/saved"; } },
    { label: "Refresh", run: refresh },
  ];
  if (r.name === "feed" || r.name === "search") {
    const kind = r.name === "search" ? "search" : r.feed;
    for (const s of sortsFor(kind)) list.push({ label: `Sort feed: ${s}`, run: () => { location.hash = feedHash(r, { sort: s, after: null }); } });
    if (sortsFor(kind).includes("top")) for (const t of RANGES) list.push({ label: `Top range: ${RANGE_LABEL[t]}`, run: () => { location.hash = feedHash(r, { sort: "top", t, after: null }); } });
  }
  if (r.name === "post") for (const s of COMMENT_SORTS) list.push({ label: `Sort comments: ${s}`, run: () => { location.hash = `#/post/${encodeURIComponent(r.id)}?sort=${s}`; } });
  list.push({ label: "Theme: next", run: () => run("theme") });
  for (const [id, label] of C.THEMES) list.push({ label: `Theme: ${label}`, run: () => { saveSetting("theme", id); toast(`Theme: ${label}`); } });
  list.push(
    { label: "Toggle read state", run: () => run("toggleRead") },
    { label: (lib.filters().hide_read ? "Show" : "Hide") + " read posts", run: () => { lib.setFilters({ ...lib.filters(), hide_read: !lib.filters().hide_read }); toast(lib.filters().hide_read ? "Hiding read posts" : "Showing read posts"); if (feed && feed.redraw) feed.redraw(); } },
    { label: "Show / hide sidebar", run: toggleSidebar },
    { label: "Local filters", run: () => { location.hash = "#/settings"; setTimeout(() => { const f = $("#filters"); if (f) f.scrollIntoView(); }, 50); } },
    { label: "Settings", run: () => { location.hash = "#/settings"; } },
    { label: "Keyboard help", run: () => openHelp() },
    { label: "Accounts", run: () => { location.hash = "#/accounts"; } },
  );
  for (const f of lib.favorites()) list.push({ label: `Favorite: r/${f}`, run: () => { location.hash = "#/r/" + encodeURIComponent(f); } });
  return list;
}
function openPalette() {
  const dlg = $("#modal");
  modal.all = commands();
  modal.i = 0;
  dlg.innerHTML = `<div class="m-head"><h2>Commands</h2><button class="icon-btn" type="button" data-close aria-label="Close">${icon("close")}</button></div>
    <input class="m-filter" type="search" placeholder="Type a command…" aria-label="Filter commands" autocomplete="off" spellcheck="false">
    <div class="m-list" role="listbox"></div>`;
  const input = $(".m-filter", dlg);
  const draw = () => {
    const q = input.value.trim().toLowerCase();
    modal.items = modal.all.filter((c) => !q || c.label.toLowerCase().includes(q));
    modal.i = Math.min(modal.i, Math.max(0, modal.items.length - 1));
    $(".m-list", dlg).innerHTML = modal.items.length ? modal.items.map((c, n) => `<button class="m-item${n === modal.i ? " sel" : ""}" type="button" role="option" data-n="${n}">${esc(c.label)}</button>`).join("") : `<p class="hint">No command matches.</p>`;
    const sel = $(".m-item.sel", dlg);
    if (sel) sel.scrollIntoView({ block: "nearest" });
  };
  input.addEventListener("input", () => { modal.i = 0; draw(); });
  input.addEventListener("keydown", (e) => {
    const a = C.resolveKey("palette", e);
    if (a === "down" || a === "up") { e.preventDefault(); modal.i = (modal.i + (a === "down" ? 1 : -1) + modal.items.length) % Math.max(1, modal.items.length); draw(); }
    else if (a === "apply") { e.preventDefault(); runMenuItem(); }
    else if (a === "close") { e.preventDefault(); modal.close(); }
  });
  draw();
  modal.open("palette");
  input.focus();
}
function runMenuItem() {
  const it = modal.items[modal.i];
  modal.close();
  if (it && it.run) it.run();
}

// The post menu: everything on the keyboard that has no button, for touch.
function openPostMenu() {
  const p = selectedPost();
  if (!p) return;
  const dlg = $("#modal");
  const domain = C.domainOf(p);
  modal.items = [
    { label: `Community info: r/${p.subreddit}`, ic: "info", run: () => openInfo(p.subreddit) },
    { label: lib.isFavorite(p.subreddit) ? `Remove r/${p.subreddit} from favorites` : `Add r/${p.subreddit} to favorites`, ic: "star", run: () => toggleFavorite(p.subreddit) },
    { label: "Open on Reddit", ic: "reddit", run: () => openTab(C.permalink(p)) },
    { label: `Open r/${p.subreddit} on Reddit`, ic: "external", run: () => openTab(`https://www.reddit.com/r/${encodeURIComponent(p.subreddit)}/`) },
    ...(C.images(p).length ? [{ label: "Copy image URL", ic: "image", run: () => copy(C.images(p)[0].url, "Image URL") }] : []),
    ...(navigator.share ? [{ label: "Share", ic: "share", run: () => navigator.share({ title: p.title, url: C.permalink(p) }).catch(() => {}) }] : []),
    { label: `Mute r/${p.subreddit}`, ic: "mute", run: () => quickMute("subreddit", p.subreddit) },
    { label: `Mute u/${p.author}`, ic: "mute", run: () => quickMute("author", p.author) },
    ...(!domain.startsWith("self.") ? [{ label: `Mute ${domain}`, ic: "mute", run: () => quickMute("domain", domain) }] : []),
  ];
  modal.i = 0;
  dlg.innerHTML = `<div class="m-head"><h2>${esc(p.title)}</h2><button class="icon-btn" type="button" data-close aria-label="Close">${icon("close")}</button></div>
    <div class="m-list" role="listbox">${modal.items.map((c, n) => `<button class="m-item${n === 0 ? " sel" : ""}" type="button" role="option" data-n="${n}">${icon(c.ic)} ${esc(c.label)}</button>`).join("")}</div>`;
  modal.open("postmenu");
}
function moveMenu(d) {
  if (!modal.items.length) return;
  modal.i = (modal.i + d + modal.items.length) % modal.items.length;
  $$("#modal .m-item").forEach((el) => el.classList.toggle("sel", Number(el.dataset.n) === modal.i));
  const sel = $("#modal .m-item.sel");
  if (sel) sel.scrollIntoView({ block: "nearest" });
}

// ---- help overlay ---------------------------------------------------------------
function helpContext() {
  const r = current.route;
  return r.name === "post" ? "post" : r.name === "saved" ? "saved" : r.name === "feed" || r.name === "search" ? "feed" : "other";
}
function openHelp() {
  const dlg = $("#help");
  dlg.innerHTML = `<div class="m-head"><h2>${icon("keyboard")} Keyboard shortcuts</h2><button class="icon-btn" type="button" data-close aria-label="Close">${icon("close")}</button></div>
    <input class="m-filter" type="search" placeholder="Filter shortcuts…" aria-label="Filter shortcuts" autocomplete="off" spellcheck="false">
    <div class="help-body"></div>
    <p class="m-foot">Same keys as the terminal app. Touch works everywhere too. <kbd>Esc</kbd> or <kbd>?</kbd> closes.</p>`;
  const input = $(".m-filter", dlg);
  const draw = () => {
    const sections = C.helpSections(helpContext(), input.value);
    $(".help-body", dlg).innerHTML = sections.length ? sections.map((s) => `<section><h3>${esc(s.title)}</h3><dl>${s.entries.map((e) => `<dt>${e.keys.split(" / ").map((k) => `<kbd>${esc(k)}</kbd>`).join(" / ")}</dt><dd>${esc(e.desc)}</dd>`).join("")}</dl></section>`).join("") : `<p class="hint">No shortcut matches.</p>`;
  };
  input.addEventListener("input", draw);
  input.addEventListener("keydown", (e) => {
    if (e.key === "Escape") { e.preventDefault(); if (input.value) { input.value = ""; draw(); } else dlg.close(); }
  });
  draw();
  dlg.showModal();
  dlg.querySelector(".help-body").focus?.();
}
$("#help").addEventListener("click", (e) => { if (e.target.id === "help" || e.target.closest("[data-close]")) $("#help").close(); });
$("#help-btn").addEventListener("click", openHelp);

// ---- the go box (search and subreddit jump) ----------------------------------------
let scope = "";
let scopeOn = true;
function updateScope() {
  const r = current.route;
  scope = r.feed === "sub" ? r.sub : r.name === "search" ? r.q.get("sub") || "" : "";
  scopeOn = true;
  drawScope();
}
function drawScope() {
  const b = $("#go-scope");
  const focused = document.activeElement === $("#go-input");
  b.hidden = !scope || !focused;
  b.textContent = scopeOn ? `in r/${scope}` : "all of Reddit";
  b.setAttribute("aria-pressed", String(scopeOn));
  $("#go-input").placeholder = scope && scopeOn ? `Search r/${scope}…` : "r/subreddit or search…";
}
function focusGo(value = "", inSub = "") {
  const input = $("#go-input");
  if (inSub) { scope = inSub; scopeOn = true; }
  input.value = value;
  input.focus();
  input.setSelectionRange(value.length, value.length);
  drawScope();
}
$("#go-input").addEventListener("focus", drawScope);
$("#go-input").addEventListener("blur", () => setTimeout(drawScope, 150));
$("#go-scope").addEventListener("mousedown", (e) => e.preventDefault());
$("#go-scope").addEventListener("click", () => { scopeOn = !scopeOn; drawScope(); $("#go-input").focus(); });
$("#go-input").addEventListener("keydown", (e) => {
  if (e.key === "Tab" && scope && !e.shiftKey) { e.preventDefault(); scopeOn = !scopeOn; drawScope(); }
  else if (e.key === "Escape") { e.preventDefault(); e.target.value = ""; e.target.blur(); }
});
$("#go").addEventListener("submit", (e) => {
  e.preventDefault();
  const target = C.goTarget($("#go-input").value, scope && scopeOn ? scope : "");
  if (!target) return;
  location.hash = target;
  $("#go-input").blur();
});

// ---- actions (one name per key-map action) --------------------------------------------
function quickMute(kind, value) {
  const r = lib.quickMute(kind, value);
  toast(r.ok ? `${r.message} Press u to undo.` : r.message, !r.ok);
  if (r.ok && feed && feed.redraw) feed.redraw();
}
function postFor(action) {
  const p = selectedPost();
  if (!p) toast(current.route.name === "post" ? "The post is still loading." : "Select a post first (j / k).");
  void action;
  return p;
}
function redrawCard(id) {
  const el = feed && $$(".card", feed.list).find((c) => c.dataset.id === id);
  const p = postCache.get(id);
  if (!el || !p) return;
  const wasSel = el.classList.contains("sel");
  el.outerHTML = card(p);
  if (wasSel) select(cards().findIndex((c) => c.dataset.id === id), false);
}
function redrawActions() {
  const box = $("#post-body .actions");
  if (box && current.post) box.outerHTML = postActions(current.post);
}

const actions = {
  // global
  help: () => openHelp(),
  settings: () => { location.hash = "#/settings"; },
  palette: () => openPalette(),
  theme: () => { saveSetting("theme", C.nextTheme(themeId())); toast(`Theme: ${C.themeLabel(themeId())}`); },
  back: () => {
    if (document.body.classList.contains("side-open")) { closeDrawer(); return; }
    const r = current.route;
    if (r.name === "post" || r.name === "saved" || r.name === "search" || r.name === "settings" || r.name === "accounts") goBack();
    else if (r.feed === "sub" || r.feed === "popular") goBack();
  },
  // feed
  next: () => (current.route.name === "post" ? moveRow(1) : select(feed && feed.sel >= 0 ? feed.sel + 1 : firstVisible())),
  prev: () => (current.route.name === "post" ? moveRow(-1) : select(feed && feed.sel >= 0 ? feed.sel - 1 : firstVisible())),
  lineDown: () => window.scrollBy(0, 40),
  lineUp: () => window.scrollBy(0, -40),
  pageDown: () => { window.scrollBy(0, innerHeight / 2); requestAnimationFrame(() => select(cardInView(), false)); },
  pageUp: () => { window.scrollBy(0, -innerHeight / 2); requestAnimationFrame(() => select(cardInView(), false)); },
  first: () => (current.route.name === "post" ? (window.scrollTo(0, 0), selectRow(null)) : select(0)),
  last: () => (current.route.name === "post" ? (window.scrollTo(0, document.body.scrollHeight), selectRow(rows().at(-1) || null, false)) : select(cards().length - 1)),
  open: () => { const el = selectedCard(); if (el) openPost(el.dataset.id); else select(firstVisible()); },
  sortMenu: () => openSortMenu(false),
  rangeMenu: () => openSortMenu(true),
  goSub: () => focusGo("r/"),
  search: () => focusGo("", current.route.feed === "sub" ? current.route.sub : current.route.name === "post" && current.post ? current.post.subreddit : ""),
  refresh: () => { toast("Refreshing"); refresh(); },
  retryMore: () => { if (feed && feed.retry) feed.retry(); else toast("Nothing to retry."); },
  openLink: () => { const p = postFor(); if (p) openTab(C.outboundUrl(p)); },
  viewer: () => { const p = postFor(); if (p) openViewer(p, 0); },
  reveal: () => {
    const root = current.route.name === "post" ? $("#post-body") : selectedCard();
    const blurred = root ? $$(".blur", root).concat(root.classList.contains("blur") ? [root] : []) : [];
    blurred.forEach((el) => el.classList.remove("blur"));
    $$(".spoiler", root || view).forEach((el) => el.classList.add("shown"));
    toast(blurred.length ? "Revealed" : "Nothing hidden here.");
  },
  favorite: () => {
    const r = current.route;
    const name = r.feed === "sub" && !selectedCard() ? r.sub : (selectedPost() || {}).subreddit || (r.feed === "sub" ? r.sub : "");
    if (name) toggleFavorite(name); else toast("Select a post first (j / k).");
  },
  bookmark: () => {
    const p = postFor();
    if (!p) return;
    const on = lib.toggleBookmark(p);
    toast(on ? "Bookmarked. B opens your bookmarks." : "Bookmark removed");
    redrawCard(p.id);
    redrawActions();
    renderSide();
  },
  bookmarks: () => { location.hash = "#/saved"; },
  toggleRead: () => {
    const p = postFor();
    if (!p) return;
    const read = lib.toggleRead(p.id);
    toast(read ? "Marked read" : "Marked unread");
    redrawCard(p.id);
    redrawActions();
    if (feed && feed.redraw && lib.filters().hide_read) feed.redraw();
  },
  copyLink: () => {
    if (current.route.name === "post" && current.csel && current.post) {
      const c = rowComment(current.csel);
      if (c) { copy(C.commentPermalink(current.post, c.dataset.id), "Comment link"); return; }
    }
    const p = postFor();
    if (p) copy(C.permalink(p), "Permalink");
  },
  info: () => { const p = selectedPost(); openInfo(p ? p.subreddit : current.route.feed === "sub" ? current.route.sub : ""); },
  copyImage: () => { const p = postFor(); if (!p) return; const imgs = C.images(p); if (imgs.length) copy(imgs[0].url, "Image URL"); else toast("This post has no image."); },
  muteSub: () => { const p = postFor(); if (p) quickMute("subreddit", p.subreddit); },
  muteAuthor: () => {
    if (current.route.name === "post" && current.csel) { const c = rowComment(current.csel); if (c && c.dataset.author && c.dataset.author !== "[deleted]") { quickMute("author", c.dataset.author); return; } }
    const p = postFor(); if (p) quickMute("author", p.author);
  },
  muteDomain: () => { const p = postFor(); if (!p) return; const d = C.domainOf(p); if (d.startsWith("self.")) toast("Text posts have no link domain."); else quickMute("domain", d); },
  undoMute: () => { if (lib.undoMute()) { toast("Mute undone"); if (feed && feed.redraw) feed.redraw(); } else toast("Nothing to undo."); },
  openReddit: () => {
    if (current.route.name === "post" && current.csel && current.post) { const c = rowComment(current.csel); if (c) { openTab(C.commentPermalink(current.post, c.dataset.id)); return; } }
    const p = postFor(); if (p) openTab(C.permalink(p));
  },
  openSubReddit: () => { const p = selectedPost(); const name = p ? p.subreddit : current.route.sub; if (name) openTab(`https://www.reddit.com/r/${encodeURIComponent(name)}/`); },
  sidebar: () => toggleSidebar(),
  focusSidebar: () => {
    if (!wide()) openDrawer();
    else if (!settings.sidebar) saveSetting("sidebar", true);
    const first = $("#side .side-item.on") || $("#side .side-item");
    if (first) first.focus();
  },
  focusMain: () => { closeDrawer(); const el = selectedCard(); if (el) el.focus(); else select(cardInView()); },
  // post detail
  focusBody: () => { window.scrollTo({ top: 0 }); selectRow(null); },
  focusComments: () => { const h = $("#comments-head"); if (h) window.scrollTo({ top: h.getBoundingClientRect().top + scrollY - 70 }); if (!current.csel) { const first = rows()[0]; if (first) selectRow(first, false); } },
  toggle: () => {
    const row = current.csel;
    if (!row) { moveRow(1); return; }
    if (row.matches(".more-link[data-more]")) loadMore(row);
    else if (row.matches(".more-link")) row.click();
    else toggleComment(rowComment(row));
  },
  prevRoot: () => jumpRoot(-1),
  nextRoot: () => jumpRoot(1),
  parent: () => {
    const c = rowComment(current.csel) || (current.csel && current.csel.closest(".comment"));
    const parent = c && c.parentElement.closest(".comment");
    if (parent) selectRow($(":scope > .c-head", parent)); else toast("This is a top-level comment.");
  },
  collapseAll: () => {
    const roots = $$("#comments > .comment");
    const anyOpen = roots.some((c) => !c.classList.contains("collapsed") && $(":scope > .replies", c));
    roots.forEach((c) => { if ($(":scope > .replies", c)) toggleComment(c, anyOpen); });
    toast(anyOpen ? "Collapsed all threads" : "Expanded all threads");
    if (current.csel && !visible(current.csel)) selectRow(null);
  },
  opOnly: () => {
    const box = $("#comments");
    if (!box) return;
    const on = box.classList.toggle("op-only");
    const btn = $('[data-act="opOnly"]');
    if (btn) { btn.setAttribute("aria-pressed", String(on)); btn.classList.toggle("on", on); }
    if (on && !$(".comment.is-op", box)) toast("The original poster has no comments here.");
    else toast(on ? "Only the original poster's comments" : "All comments");
    if (current.csel && !visible(current.csel)) selectRow(null);
  },
  nextUnread: () => {
    const all = rows();
    const i = current.csel ? all.indexOf(current.csel) : -1;
    const cur = rowComment(current.csel);
    if (cur) lib.markCommentRead(cur.dataset.id);
    const next = all.slice(i + 1).find((row) => { const c = rowComment(row); return c && !lib.isCommentRead(c.dataset.id); });
    if (!next) { toast("No more unread comments."); return; }
    lib.markCommentRead(rowComment(next).dataset.id);
    selectRow(next);
  },
  postMenu: () => openPostMenu(),
  // saved list
  removeBookmark: () => {
    const el = selectedCard();
    if (!el) { toast("Select a bookmark first (j / k)."); return; }
    lib.removeBookmark(el.dataset.id);
    const i = feed.sel;
    el.remove();
    feed.posts = feed.posts.filter((p) => p.id !== el.dataset.id);
    toast("Bookmark removed");
    renderSide();
    if (cards().length) select(Math.min(i, cards().length - 1)); else route();
  },
};
function jumpRoot(d) {
  const roots = $$("#comments > .comment").map((c) => $(":scope > .c-head", c)).filter(visible);
  if (!roots.length) return;
  const cur = current.csel ? current.csel.closest("#comments > .comment") : null;
  const i = cur ? roots.indexOf($(":scope > .c-head", cur)) : -1;
  if (i < 0) { selectRow(roots[d > 0 ? 0 : roots.length - 1]); return; }
  const onRoot = current.csel === roots[i];
  // [ on a reply goes to its own root first, like the terminal app.
  selectRow(roots[Math.max(0, Math.min(roots.length - 1, d < 0 && !onRoot ? i : i + d))]);
}
function run(name) {
  const fn = actions[name];
  if (fn) fn();
}

// ---- keyboard ---------------------------------------------------------------------
function keyContext() {
  if ($("#help").open) return "help";
  if ($("#viewer").open) return "viewer";
  if ($("#modal").open) return modal.kind === "palette" ? "palette" : modal.kind === "sort" ? "menu" : modal.kind === "postmenu" ? "menu" : "dialog";
  if ($("#sheet").open) return "dialog";
  if (document.activeElement && document.activeElement.closest && document.activeElement.closest("#side")) return "side";
  return helpContext();
}
const typing = (el) => el && (/^(input|textarea|select)$/i.test(el.tagName) || el.isContentEditable);
document.addEventListener("keydown", (e) => {
  if (e.defaultPrevented || e.isComposing) return;
  if (typing(e.target)) return;
  const ctx = keyContext();
  if (ctx === "help") { if (e.key === "?" || e.key === "Escape") { e.preventDefault(); $("#help").close(); } return; }
  if (ctx === "dialog" || ctx === "palette") return;
  if (ctx === "side") {
    const items = $$("#side .side-item");
    const i = items.indexOf(document.activeElement);
    const k = C.keyName(e);
    if (k === "j" || k === "ArrowDown") { e.preventDefault(); (items[i + 1] || items[0]).focus(); return; }
    if (k === "k" || k === "ArrowUp") { e.preventDefault(); (items[i - 1] || items.at(-1)).focus(); return; }
    if (k === "ArrowRight" || k === "Escape") { e.preventDefault(); actions.focusMain(); return; }
    if (k === "f" && document.activeElement.dataset.sub) { e.preventDefault(); toggleFavorite(document.activeElement.dataset.sub); return; }
    if (k === "Enter") return;
  }
  if (ctx === "viewer") {
    const a = C.resolveKey("viewer", e);
    if (a && viewerActions[a]) { e.preventDefault(); viewerActions[a](); }
    return;
  }
  if (ctx === "menu") {
    const a = C.resolveKey("menu", e);
    if (!a) return;
    e.preventDefault();
    if (a === "down") moveMenu(1);
    else if (a === "up") moveMenu(-1);
    else if (a === "close") modal.close();
    else if (modal.kind === "sort") {
      if (a === "apply") applySort();
      else if ((a === "rangePrev" || a === "rangeNext") && modal.items.some((it) => it.range)) { modal.i = modal.items.findIndex((it) => it.range); cycleRange(a === "rangeNext" ? 1 : -1); }
    } else if (a === "apply") runMenuItem();
    return;
  }
  const context = ctx === "side" ? helpContext() : ctx;
  const action = C.resolveKey(context, e);
  if (!action || !actions[action]) return;
  // Enter on a focused link or button keeps its own meaning.
  if (action === "open" || action === "toggle") {
    const t = e.target.closest ? e.target : null;
    if (t && t.closest("a, button") && !t.matches(".card, .c-head")) return;
    if (t && t.matches(".card")) select(cards().indexOf(t), false);
    if (t && t.matches(".c-head")) selectRow(t, false);
  }
  e.preventDefault();
  actions[action]();
});

// ---- accounts ----------------------------------------------------------------
async function refreshAccountButton() {
  if (PUBLIC) {
    const acct = sendingAccount();
    $("#account-name").textContent = acct ? (acct.account.username ? "u/" + acct.account.username : acct.label) : "Get the app";
    return { accounts: [], source: {} };
  }
  try {
    const data = await api("accounts");
    const active = data.accounts.find((a) => a.active) || data.accounts[0];
    $("#account-name").textContent = active ? (active.username ? "u/" + active.username : active.kind_label) : "…";
    return data;
  } catch (e) {
    $("#account-name").textContent = "offline";
    throw e;
  }
}

function accountRows(accounts) {
  return accounts.map((a) => `<div class="acct${a.active ? " active" : ""}">
      <button class="pick" data-id="${esc(a.id)}" type="button"><span class="dot"></span><span class="who"><b>${esc(a.display)}</b><small>${esc(a.id)}${a.detail ? " · " + esc(a.detail) : ""}</small></span></button>
      ${a.implicit ? "" : `<button class="icon-btn danger" data-remove="${esc(a.id)}" type="button" aria-label="Remove ${esc(a.display)}">${icon("trash")}</button>`}
    </div>`).join("");
}

function accountChangedLocal() {
  postCache.clear(); commentCache.clear(); feedCache.clear(); subscriptions = null;
  refreshAccountButton().then((d) => loadSubscriptions(d.accounts)).catch(() => {});
}
function bindAccountRows(root, after) {
  root.querySelectorAll("button.pick").forEach((b) => b.onclick = async () => {
    try { await api("accounts/active", { method: "POST", body: { id: b.dataset.id } }); toast("Switched account"); accountChangedLocal(); await after(); }
    catch (e) { toast(e.message, true); }
  });
  root.querySelectorAll("[data-remove]").forEach((b) => b.onclick = async () => {
    if (!confirm(`Remove ${b.dataset.remove}? Its saved token or cookie is deleted.`)) return;
    try { await api("accounts/" + encodeURIComponent(b.dataset.remove), { method: "DELETE" }); toast("Removed"); accountChangedLocal(); await after(); }
    catch (e) { toast(e.message, true); }
  });
}

function addAccountForm() {
  return `<div class="panel" id="add">
    <h2>${icon("add")} Add account</h2>
    <div class="seg" role="tablist">
      <button class="on" data-tab="session" type="button">Old Reddit session</button>
      <button data-tab="oauth" type="button">Reddit OAuth</button>
      <button data-tab="redlib" type="button">Redlib</button>
      <button data-tab="demo" type="button">Demo</button>
    </div>
    <form data-form="session">
      <p class="hint">Log in at old.reddit.com in your browser, then copy the <code class="inline">reddit_session</code> cookie (DevTools → Application → Cookies) or the whole Cookie header. It stays on this machine in <code class="inline">accounts.toml</code> (mode 0600). This is your own account in your own client, at your own risk under Reddit's terms.</p>
      <label class="field">Cookie<textarea name="cookie" required autocomplete="off" spellcheck="false" placeholder="reddit_session=…"></textarea></label>
      <button class="btn primary" type="submit">${icon("login")} Verify and add</button>
    </form>
    <form data-form="oauth" hidden>
      <p class="hint">For apps already approved by Reddit (new Data API registrations closed 31 Oct 2026). Installed apps leave the secret empty. Leave the redirect URI empty to use this server's callback (register it on the app), or enter the one your app has.</p>
      <label class="field">Client ID<input name="client_id" required autocomplete="off" spellcheck="false"></label>
      <label class="field">Client secret (optional)<input name="client_secret" type="password" autocomplete="off"></label>
      <label class="field">Redirect URI (optional)<input name="redirect_uri" autocomplete="off" spellcheck="false" placeholder="${esc(location.origin)}/api/login/oauth/callback"></label>
      <button class="btn primary" type="submit">${icon("key")} Authorize with Reddit</button>
      <div class="oauth-paste" hidden>
        <p class="hint">After approving, if the browser lands on a page that does not load, copy its full URL and paste it here.</p>
        <label class="field">Redirected URL or code<input name="code" autocomplete="off" spellcheck="false"></label>
        <button class="btn" type="button" data-finish>${icon("check")} Finish</button>
      </div>
    </form>
    <form data-form="redlib" hidden>
      <p class="hint">A Redlib instance you trust (it sees your requests and IP). No login.</p>
      <label class="field">Instance URL<input name="instance" type="url" required placeholder="https://redlib.example"></label>
      <button class="btn primary" type="submit">${icon("globe")} Add instance</button>
    </form>
    <form data-form="demo" hidden>
      <p class="hint">Synthetic offline data, handy for trying things out.</p>
      <button class="btn primary" type="submit">${icon("terminal")} Add demo</button>
    </form>
  </div>`;
}

function bindAddForm(root, after) {
  const tabs = root.querySelectorAll(".seg button");
  tabs.forEach((t) => t.onclick = () => {
    tabs.forEach((x) => x.classList.toggle("on", x === t));
    root.querySelectorAll("form[data-form]").forEach((f) => { f.hidden = f.dataset.form !== t.dataset.tab; });
  });
  const busy = (form, on) => form.querySelectorAll("button").forEach((b) => { b.disabled = on; });
  const done = async (res) => { toast(`Added ${res.active.display}`); accountChangedLocal(); await after(); };
  root.querySelector('[data-form="session"]').onsubmit = async (e) => {
    e.preventDefault();
    const f = e.target; busy(f, true);
    try { await done(await api("login/session", { method: "POST", body: { cookie: f.cookie.value } })); f.reset(); }
    catch (err) { toast(err.message, true); }
    busy(f, false);
  };
  root.querySelector('[data-form="redlib"]').onsubmit = async (e) => {
    e.preventDefault();
    const f = e.target; busy(f, true);
    try { await done(await api("login/redlib", { method: "POST", body: { instance: f.instance.value } })); }
    catch (err) { toast(err.message, true); }
    busy(f, false);
  };
  root.querySelector('[data-form="demo"]').onsubmit = async (e) => {
    e.preventDefault();
    try { await done(await api("login/demo", { method: "POST" })); } catch (err) { toast(err.message, true); }
  };
  const oauth = root.querySelector('[data-form="oauth"]');
  let pending = null;
  oauth.onsubmit = async (e) => {
    e.preventDefault();
    try {
      const body = { client_id: oauth.client_id.value.trim() };
      if (oauth.client_secret.value) body.client_secret = oauth.client_secret.value;
      if (oauth.redirect_uri.value.trim()) body.redirect_uri = oauth.redirect_uri.value.trim();
      pending = await api("login/oauth/begin", { method: "POST", body });
      window.open(pending.authorize_url, "_blank", "noopener");
      oauth.querySelector(".oauth-paste").hidden = pending.mode === "callback";
      toast("Approve access in the Reddit tab");
      poll(pending.state);
    } catch (err) { toast(err.message, true); }
  };
  oauth.querySelector("[data-finish]").onclick = async () => {
    if (!pending) return;
    try { await done(await api("login/oauth/finish", { method: "POST", body: { state: pending.state, code: oauth.code.value } })); pending = null; }
    catch (err) { toast(err.message, true); }
  };
  async function poll(state) {
    for (let i = 0; i < 150 && pending && pending.state === state; i++) {
      await new Promise((r) => setTimeout(r, 2000));
      try {
        const s = await api("login/oauth/status?state=" + encodeURIComponent(state));
        if (s.status === "done") { pending = null; await done({ active: s.account }); return; }
        if (s.status === "error") { toast(s.error, true); return; }
      } catch { return; }
    }
  }
}

// Rows for the public instance's switcher: the archive plus paired accounts.
function pairedRows() {
  const active = sendingAccount() ? paired.activeId() : "";
  const rows = [{ id: "", label: "Public archive", detail: "Arctic Shift, read-only, no account" }]
    .concat(paired.list().map((p) => ({ id: p.id, label: p.label, detail: "stored on this device only" })));
  return rows.map((r) => `<div class="acct${r.id === active ? " active" : ""}">
      <button class="pick" data-paired="${esc(r.id)}" type="button"><span class="dot"></span><span class="who"><b>${esc(r.label)}</b><small>${esc(r.detail)}</small></span></button>
      ${r.id ? `<button class="icon-btn danger" data-unpair="${esc(r.id)}" type="button" aria-label="Remove ${esc(r.label)} from this device">${icon("trash")}</button>` : ""}
    </div>`).join("");
}

function bindPairedRows(root, after) {
  root.querySelectorAll("[data-paired]").forEach((b) => b.onclick = async () => {
    paired.use(b.dataset.paired);
    accountChanged();
    toast(b.dataset.paired ? "Using your account" : "Using the public archive");
    await after();
  });
  root.querySelectorAll("[data-unpair]").forEach((b) => b.onclick = async () => {
    if (!confirm("Remove this account from this browser? This does not log it out on Reddit. To cut off the pairing link everywhere, log out of Reddit on all devices or revoke the app.")) return;
    paired.remove(b.dataset.unpair);
    accountChanged();
    toast("Removed from this device");
    await after();
  });
}

function accountChanged() {
  postCache.clear();
  commentCache.clear();
  feedCache.clear();
  subscriptions = null;
  renderSide();
  refreshAccountButton().catch(() => {});
  loadSubscriptions().catch(() => {});
  showPublicNotice();
}

async function openPairLink(payload) {
  if (payload === null) return;
  if (!PUBLIC) { toast("Pairing links are for the public web app. This server has its own accounts.", true); return; }
  if (!window.RTPair || !secureOrigin()) { toast("Pairing needs HTTPS and a current browser.", true); return; }
  try {
    const account = await RTPair.open(payload);
    paired.add(account);
    accountChanged();
    toast(`Paired ${RTPair.label(account)}. Stored on this device only.`);
  } catch (e) { toast(e.message, true); }
}

// ---- device pairing: enter the code `reddttytui pair` shows ----------------------
async function renderPair(r, gen) {
  sortsBar.innerHTML = "";
  feed = null;
  const code0 = RTPair.normalizeCode(r.q.get("code")) || "";
  view.innerHTML = `<div class="panel pair">
    <h2>${icon("link")} Use your account here</h2>
    <p>In your terminal, run <code class="inline">reddttytui pair</code> and enter the code it shows.</p>
    <form id="pair-form" class="pair-form" autocomplete="off">
      <input id="pair-code" class="pair-code" inputmode="text" autocapitalize="characters" spellcheck="false"
        maxlength="9" placeholder="XXXX-XXXX" aria-label="Pairing code" value="${esc(code0)}">
      <button class="btn primary" type="submit">${icon("check")} Pair</button>
    </form>
    <div id="pair-status" class="pair-status" aria-live="polite"></div>
    <p class="hint">Your account is encrypted in your terminal for this browser only. The server relays ciphertext it cannot read, and forgets it after delivery. The account is then kept in this browser (remove it from the account menu).</p>
  </div>`;
  const input = $("#pair-code");
  const status = $("#pair-status");
  input.addEventListener("input", () => {
    const raw = input.value.toUpperCase().replace(/[^A-Z]/g, "").slice(0, 8);
    input.value = raw.length > 4 ? raw.slice(0, 4) + "-" + raw.slice(4) : raw;
  });
  if (!code0) input.focus();
  const fail = (msg) => { status.innerHTML = `<p class="error-text">${icon("close")} ${esc(msg)}</p>`; input.disabled = false; };
  $("#pair-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const code = RTPair.normalizeCode(input.value);
    if (!code) return fail("Codes look like WDJB-MJHT (letters only).");
    if (!PUBLIC) return fail("Pairing is for the public web app; this server has its own accounts.");
    if (!secureOrigin()) return fail("Pairing needs HTTPS.");
    input.disabled = true;
    status.innerHTML = `<p>${icon("refresh")} Connecting…</p>`;
    let keys, claim;
    try {
      keys = await RTPair.deviceKeys();
      claim = await api("pair/claim", { method: "POST", body: { user_code: code, browser_key: keys.publicKey } });
    } catch (err) { return fail(err.message); }
    status.innerHTML = `<p>Your terminal should now show</p><p class="fingerprint">${esc(claim.fingerprint)}</p>
      <p>If it matches, confirm there. ${icon("refresh")} Waiting…</p>`;
    const deadline = Date.now() + (claim.expires_in || 600) * 1000;
    while (Date.now() < deadline && gen === generation) {
      await new Promise((ok) => setTimeout(ok, 2000));
      let poll;
      try { poll = await api("pair/browser-poll", { method: "POST", body: { claim_token: claim.claim_token } }); }
      catch { continue; }
      if (poll.status === "done") {
        try {
          const account = await RTPair.deviceOpen(keys.pair, code, poll);
          paired.add(account);
          accountChanged();
          toast(`Paired ${RTPair.label(account)}. Stored on this device only.`);
          location.hash = "#/";
        } catch (err) { fail(err.message); }
        return;
      }
      if (poll.status === "denied") return fail("Cancelled in the terminal. Nothing was sent.");
      if (poll.status === "expired") return fail("The code expired. Run reddttytui pair again.");
    }
    if (gen === generation) fail("The code expired. Run reddttytui pair again.");
  });
  if (code0) $("#pair-form").requestSubmit();
}

function showPublicNotice() {
  const notice = $("#notice");
  if (!notice) return;
  if (navigator.onLine === false) {
    notice.innerHTML = `${icon("offline")} Offline · pages you opened before and your <a href="#/saved">bookmarks</a> still work`;
    notice.hidden = false;
    return;
  }
  if (!PUBLIC) { notice.hidden = true; return; }
  const acct = sendingAccount();
  notice.innerHTML = acct
    ? `${icon("user")} Reading Reddit as ${esc(acct.label)} · account stored on this device only · <a href="#/accounts">manage</a>`
    : `${icon("globe")} Public read-only archive of Reddit via Arctic Shift · newest first · scores as archived · <a href="#/accounts">use your account</a> or get the app`;
  notice.hidden = false;
}
addEventListener("online", () => { showPublicNotice(); toast("Back online"); });
addEventListener("offline", showPublicNotice);

function renderGetApp() {
  view.innerHTML = `<div class="panel"><h2>${icon("users")} Accounts on this device</h2>${pairedRows()}
    <p class="hint">Paired accounts live in this browser only (localStorage). Each request sends the active one to this server over HTTPS for that request alone; the server does not store or log it.</p></div>
    <div class="panel"><h2>${icon("link")} Use your account here</h2>
    <p>Sign in on your own machine (CLI, TUI or desktop app), run <code class="inline">reddttytui pair</code>, and enter the code it shows.</p>
    <div class="row"><a class="btn primary" href="#/pair">${icon("check")} Enter a pairing code</a></div>
    <p class="hint">Old Reddit session and Reddit OAuth accounts can be paired. Log out of Reddit to revoke a pairing everywhere.</p></div>
    <div class="panel"><h2>${icon("terminal")} Your own front page</h2>
    <p>This is the shared public instance: read-only, reading the open <a href="https://arctic-shift.photon-reddit.com" rel="noopener">Arctic Shift</a> archive of public Reddit posts. Nothing you do here is stored on the server. There is no sign-in form here on purpose: to read as yourself, pair an account from your own install (above).</p>
    <p>To read your own subscriptions, run ReddTTYtui on your machine. Your accounts stay there.</p>
    <div class="row"><a class="btn" href="${RELEASES}" rel="noopener">${icon("rocket")} Download (Linux, Windows, desktop app)</a></div>
    <pre class="code">cargo install --git https://github.com/profullstack/reddttytui
reddttytui            # terminal UI, press L to sign in
reddttytui serve      # this web app, on your machine
reddttytui mcp        # for AI agents</pre>
    <p class="hint">Open source, MIT: <a href="https://github.com/profullstack/reddttytui" rel="noopener">github.com/profullstack/reddttytui</a>. Not affiliated with Reddit.</p></div>`;
}

async function renderAccounts(r) {
  feed = null;
  if (PUBLIC) {
    const draw = () => { renderGetApp(); bindPairedRows(view, async () => draw()); };
    draw();
    return;
  }
  if (r.q.get("login") === "ok") toast("Signed in");
  if (r.q.get("login_error")) toast(r.q.get("login_error"), true);
  const draw = async () => {
    const data = await refreshAccountButton();
    view.innerHTML = `<div class="panel"><h2>${icon("users")} Accounts</h2>${accountRows(data.accounts)}
      <p class="hint">Active source: ${esc(data.source.provider)}${data.source.demo ? " (demo data)" : ""}</p></div>` + addAccountForm();
    bindAccountRows(view, draw);
    bindAddForm(view, draw);
  };
  await draw();
}

async function openSwitcher() {
  const sheet = $("#sheet");
  if (PUBLIC) {
    sheet.innerHTML = `<div class="m-head"><h2>${icon("users")} Switch account</h2><button class="icon-btn" type="button" data-close aria-label="Close">${icon("close")}</button></div>
      ${pairedRows()}
      <p class="hint">Paired accounts are stored on this device only.</p>
      <div class="row" style="margin-top:12px"><a class="btn" href="#/accounts" data-close>${icon("link")} Pair an account</a></div>`;
    sheet.querySelectorAll("[data-close]").forEach((b) => b.addEventListener("click", () => sheet.close()));
    bindPairedRows(sheet, async () => { sheet.close(); await route(); });
    sheet.showModal();
    return;
  }
  const draw = async () => {
    const data = await refreshAccountButton();
    sheet.innerHTML = `<div class="m-head"><h2>${icon("users")} Switch account</h2><button class="icon-btn" type="button" data-close aria-label="Close">${icon("close")}</button></div>
      ${accountRows(data.accounts)}
      <div class="row" style="margin-top:12px"><a class="btn" href="#/accounts" data-close>${icon("add")} Add account</a></div>`;
    sheet.querySelectorAll("[data-close]").forEach((b) => b.addEventListener("click", () => sheet.close()));
    bindAccountRows(sheet, async () => { sheet.close(); await route(); });
  };
  try { await draw(); sheet.showModal(); } catch (e) { toast(e.message, true); }
}
$("#sheet").addEventListener("click", (e) => { if (e.target.id === "sheet") e.target.close(); });
$("#account-btn").onclick = openSwitcher;

// ---- settings ------------------------------------------------------------------
async function renderSettings() {
  feed = null;
  let health = {};
  try { health = await api("health"); } catch { /* offline */ }
  const toggle = (k, label, hint) => `<label class="switch"><span>${label}${hint ? `<small>${hint}</small>` : ""}</span><input type="checkbox" data-k="${k}" ${settings[k] ? "checked" : ""}></label>`;
  const f = lib.filters();
  const entries = C.filterEntries(f);
  const themeBtn = (id, label) => `<button type="button" class="swatch${settings.theme === id ? " on" : ""}" data-theme="${id}" ${id === "system" ? "" : `data-theme-preview="${id}"`} aria-pressed="${settings.theme === id}"><span class="sw"></span>${esc(label)}</button>`;
  view.innerHTML = `<div class="panel"><h2>${icon("settings")} Appearance</h2>
      <p class="hint">The terminal app's themes. <kbd>T</kbd> cycles them anywhere.</p>
      <div class="swatches" role="radiogroup" aria-label="Theme">${themeBtn("system", "System")}${C.THEMES.map(([id, label]) => themeBtn(id, label)).join("")}</div>
      ${toggle("images", "Load images", "Off shows thumbnails only")}
      ${toggle("blurNsfw", "Blur NSFW and spoilers", "Tap a blurred image to reveal it, or press x")}
      <label class="switch"><span>Relative timestamps<small>“2h” instead of a date and time</small></span><input type="checkbox" data-ts ${settings.timestamps !== "absolute" ? "checked" : ""}></label>
      ${toggle("sidebar", "Sidebar on wide screens", "h shows or hides it")}
      ${toggle("openEmoji", "OpenEmoji font", "Downloaded once (about 31 MB) the first time an emoji appears")}
    </div>
    <div class="panel" id="filters"><h2>${icon("filter")} Local filters</h2>
      <p class="hint">Hide posts in this browser only. Nothing is sent to Reddit. <kbd>M</kbd> <kbd>A</kbd> <kbd>D</kbd> mute the selected post's community, author or domain; <kbd>u</kbd> undoes.</p>
      <label class="switch"><span>Hide read posts</span><input type="checkbox" data-hide-read ${f.hide_read ? "checked" : ""}></label>
      <form class="row filter-add" autocomplete="off"><input name="expr" aria-label="Add a filter" placeholder="keyword:ai · sub:pics · author:name · domain:example.com" spellcheck="false"><button class="btn" type="submit">${icon("add")} Add</button></form>
      <div class="filter-list">${entries.length ? entries.map((e) => `<div class="filter-row"><span class="tag">${e.kind}</span><span class="fv">${esc(e.value)}</span><button class="icon-btn danger" type="button" data-unfilter="${e.kind}" data-value="${esc(e.value)}" aria-label="Remove ${e.kind} ${esc(e.value)}">${icon("trash")}</button></div>`).join("") : `<p class="hint">No filters yet.</p>`}</div>
      ${entries.length ? `<button class="btn danger" type="button" data-clear-filters>${icon("trash")} Clear all filters</button>` : ""}
    </div>
    <div class="panel"><h2>${icon("bookmark")} Library</h2>
      <p class="hint">Bookmarks, read state and favorites stay in this browser. ${lib.bookmarks().length} bookmarks · ${lib.favorites().length} favorites.</p>
      <div class="row"><a class="btn" href="#/saved">${icon("bookmark")} Open bookmarks</a><button class="btn" type="button" data-clear-read>${icon("history")} Clear read history</button></div>
    </div>
    <div class="panel"><h2>${icon("keyboard")} Keyboard</h2>
      <p class="hint">j/k to move, Enter to open, Esc to go back, ? for every key. The keys match the terminal app.</p>
      <button class="btn" type="button" data-help>${icon("keyboard")} Show all shortcuts</button>
    </div>
    ${PUBLIC ? "" : `<div class="panel"><h2>${icon("key")} API token</h2>
      <p class="hint">Only needed when the server listens beyond localhost. ${health.auth ? "This server requires a token." : "This server does not require one."}</p>
      <label class="field">Bearer token<input id="tok" type="password" autocomplete="off" value="${esc(token())}"></label>
      <button class="btn" type="button" id="tok-save">${icon("check")} Save token</button>
    </div>`}
    <div class="panel"><h2>${icon("terminal")} About</h2>
      <p class="hint">ReddTTYtui ${esc(health.version || "")}: one binary with a terminal UI, CLI, MCP server and this web app. Not affiliated with Reddit.</p>
      <button class="btn" type="button" data-reset>${icon("refresh")} Reload the latest version</button>
    </div>`;
  view.querySelectorAll("[data-theme]").forEach((b) => b.onclick = () => { saveSetting("theme", b.dataset.theme); renderSettings(); });
  view.querySelectorAll("input[data-k]").forEach((i) => i.onchange = () => { saveSetting(i.dataset.k, i.checked); feedCache.clear(); });
  $("[data-ts]", view).onchange = (e) => { saveSetting("timestamps", e.target.checked ? "relative" : "absolute"); feedCache.clear(); };
  $("[data-hide-read]", view).onchange = (e) => lib.setFilters({ ...lib.filters(), hide_read: e.target.checked });
  $(".filter-add", view).onsubmit = (e) => {
    e.preventDefault();
    const r = lib.addFilter(e.target.expr.value);
    toast(r.message, !r.ok);
    if (r.ok) renderSettings();
  };
  view.querySelectorAll("[data-unfilter]").forEach((b) => b.onclick = () => { lib.removeFilter(b.dataset.unfilter, b.dataset.value); renderSettings(); });
  const clear = $("[data-clear-filters]", view);
  if (clear) clear.onclick = () => { if (confirm("Remove every local filter?")) { lib.setFilters({ ...lib.filters(), keywords: [], subreddits: [], authors: [], domains: [] }); renderSettings(); } };
  $("[data-clear-read]", view).onclick = () => { if (confirm("Forget which posts and comments you have read?")) { lib.clearRead(); toast("Read history cleared"); } };
  $("[data-help]", view).onclick = openHelp;
  const tok = $("#tok-save");
  if (tok) tok.onclick = () => { store.set("token", $("#tok").value.trim()); toast("Token saved"); refreshAccountButton().catch(() => {}); };
}

// ---- boot ----------------------------------------------------------------------
document.querySelectorAll(".oi[data-icon]").forEach((el) => { el.textContent = String.fromCodePoint(ICONS[el.dataset.icon] || ICONS.right); });
document.body.classList.toggle("side-hidden", !settings.sidebar);
if ("serviceWorker" in navigator) {
  // A new release installs a new worker, which takes over this page; reload
  // once so the page and its scripts come from the same build. (No reload on
  // the very first install, when there was no worker before.)
  const hadWorker = !!navigator.serviceWorker.controller;
  let reloading = false;
  navigator.serviceWorker.addEventListener("controllerchange", () => {
    if (!hadWorker || reloading) return;
    reloading = true;
    location.reload();
  });
  navigator.serviceWorker.register("sw.js", { updateViaCache: "none" }).then((reg) => {
    document.addEventListener("visibilitychange", () => { if (document.visibilityState === "visible") reg.update().catch(() => {}); });
  }).catch(() => {});
}
(async function boot() {
  // Sorts differ on the public instance, so the first route needs to know
  // which kind of server this is. A returning visitor's browser remembers,
  // so the feed request starts at once, alongside the health check; a first
  // visit waits for health as before.
  const known = store.get("public", null);
  const health = api("health").then((h) => !!h.public).catch(() => known);
  if (typeof known === "boolean" && pendingPair === null) {
    PUBLIC = known;
    if (PUBLIC) document.body.classList.add("public");
    route();
    const real = await health;
    if (typeof real === "boolean" && real !== known) { PUBLIC = real; store.set("public", real); feedCache.clear(); route(); }
  } else {
    const real = await health;
    PUBLIC = !!real;
    if (typeof real === "boolean") store.set("public", real);
    if (pendingPair !== null) { const payload = pendingPair; pendingPair = null; await openPairLink(payload); }
    route();
  }
  if (PUBLIC) {
    document.body.classList.add("public");
    const tab = $('.bottom a[data-nav="accounts"] span:last-child');
    if (tab) tab.textContent = "Account";
  }
  document.body.classList.toggle("public", PUBLIC);
  showPublicNotice();
  const accounts = refreshAccountButton().catch(() => ({ accounts: [] }));
  loadSubscriptions((await accounts).accounts);
})();
