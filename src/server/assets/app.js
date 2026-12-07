// ReddTTYtui PWA. Vanilla JS, no build step. Talks to the same-origin /api.
"use strict";

// OpenIcon Nerd Symbols codepoints (openicon.json, field tui.nerd).
const ICONS = {
  home: 0xf06a1, search: 0xf0349, user: 0xf0013, users: 0xf000f, settings: 0xf0493,
  chat: 0xf0ede, up: 0xf005d, back: 0xf004d, image: 0xf0976, refresh: 0xf0450,
  close: 0xf0156, down: 0xf0140, right: 0xf0142, moon: 0xf0594, sun: 0xf05a8,
  external: 0xf03cc, login: 0xf0342, trash: 0xf0a7a, key: 0xf0dd6, globe: 0xf059f,
  zap: 0xf140c, sparkles: 0xf0674, trophy: 0xf053a, rocket: 0xf14df, debate: 0xf12ca,
  check: 0xf012c, add: 0xf0415, play: 0xf040a, pin: 0xf0931, terminal: 0xf018d,
  reddit: 0xf044d, offline: 0xf05aa, star: 0xf04d2, link: 0xf0339,
};
const SORT_ICON = { best: "star", hot: "zap", new: "sparkles", top: "trophy", rising: "rocket", controversial: "debate" };
const SORTS = {
  home: ["best", "hot", "new", "top", "rising", "controversial"],
  popular: ["hot", "new", "top"],
  sub: ["hot", "new", "top", "rising", "controversial"],
  search: ["best", "hot", "new", "top", "controversial"],
};
const RANGES = ["hour", "day", "week", "month", "year", "all"];
// The public archive only orders by new and top. A paired account reads
// Reddit; Old Reddit HTML has no "best" home feed.
function sortsFor(kind) {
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
const view = $("#view");
const sortsBar = $("#sorts");
const store = {
  get: (k, d) => { try { const v = localStorage.getItem("rt." + k); return v === null ? d : JSON.parse(v); } catch { return d; } },
  set: (k, v) => { try { localStorage.setItem("rt." + k, JSON.stringify(v)); } catch { /* private mode */ } },
};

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
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const fmt = (n) => { n = Number(n) || 0; const a = Math.abs(n); return a >= 1e6 ? (n / 1e6).toFixed(1) + "m" : a >= 1e4 ? Math.round(n / 1e3) + "k" : a >= 1e3 ? (n / 1e3).toFixed(1) + "k" : String(n); };
function ago(ts) {
  if (!ts) return "";
  const s = Math.max(0, Date.now() / 1000 - ts);
  for (const [n, u] of [[31536000, "y"], [2592000, "mo"], [604800, "w"], [86400, "d"], [3600, "h"], [60, "m"]]) if (s >= n) return Math.floor(s / n) + u;
  return "now";
}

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
  const res = await fetch("api/" + path, { ...opts, headers, body: opts.body ? JSON.stringify(opts.body) : undefined, ...(acct ? { cache: "no-store" } : {}) });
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

// ---- settings ----------------------------------------------------------------
const settings = {
  theme: store.get("theme", "dark"),
  images: store.get("images", true),
  blurNsfw: store.get("blurNsfw", true),
  openEmoji: store.get("openEmoji", true),
};
function applySettings() {
  const root = document.documentElement;
  const theme = settings.theme === "system" ? (matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark") : settings.theme;
  root.dataset.theme = theme;
  root.classList.toggle("no-openemoji", !settings.openEmoji);
  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.content = theme === "light" ? "#f7f7f8" : "#0b0b0f";
}
function saveSetting(k, v) { settings[k] = v; store.set(k, v); applySettings(); }
applySettings();
matchMedia("(prefers-color-scheme: light)").addEventListener?.("change", applySettings);

// ---- markdown (escape first, then a small safe subset) ------------------------
function inline(s) {
  return s
    .replace(/`([^`]+)`/g, (_, c) => `<code>${c}</code>`)
    .replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g, (_, t, u) => `<a href="${u}" target="_blank" rel="noopener noreferrer">${t}</a>`)
    .replace(/(^|[\s(])(https?:\/\/[^\s<)]+)/g, (_, p, u) => `${p}<a href="${u}" target="_blank" rel="noopener noreferrer">${u}</a>`)
    .replace(/(^|[\s(])\/?r\/([A-Za-z0-9_]{2,21})\b/g, (_, p, r) => `${p}<a href="#/r/${r}">r/${r}</a>`)
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/(^|[^*])\*([^*\s][^*]*)\*/g, "$1<em>$2</em>")
    .replace(/~~([^~]+)~~/g, "<del>$1</del>")
    .replace(/&gt;!(.+?)!&lt;/g, '<span class="spoiler">$1</span>');
}
function markdown(src) {
  const lines = esc(src || "").replace(/\r/g, "").split("\n");
  let out = "", para = [], list = null, code = null, quote = [];
  const flushPara = () => { if (para.length) { out += `<p>${inline(para.join(" "))}</p>`; para = []; } };
  const flushList = () => { if (list) { out += `<${list.tag}>${list.items.map((i) => `<li>${inline(i)}</li>`).join("")}</${list.tag}>`; list = null; } };
  const flushQuote = () => { if (quote.length) { out += `<blockquote>${markdown(quote.join("\n").replace(/&gt;/g, ">").replace(/&lt;/g, "<").replace(/&amp;/g, "&"))}</blockquote>`; quote = []; } };
  for (const line of lines) {
    if (code !== null) {
      if (/^\s*```/.test(line)) { out += `<pre><code>${code.join("\n")}</code></pre>`; code = null; } else code.push(line);
      continue;
    }
    if (/^\s*```/.test(line)) { flushPara(); flushList(); flushQuote(); code = []; continue; }
    const q = line.match(/^\s*&gt;\s?(.*)$/);
    if (q && !/^&gt;!/.test(line.trim())) { flushPara(); flushList(); quote.push(q[1]); continue; } else flushQuote();
    const ul = line.match(/^\s*[-*+]\s+(.*)$/), ol = line.match(/^\s*\d+[.)]\s+(.*)$/);
    if (ul || ol) {
      flushPara();
      const tag = ul ? "ul" : "ol";
      if (!list || list.tag !== tag) { flushList(); list = { tag, items: [] }; }
      list.items.push((ul || ol)[1]);
      continue;
    }
    if (/^\s*$/.test(line)) { flushPara(); flushList(); continue; }
    if (/^\s{4}/.test(line) && !para.length) { out += `<pre><code>${line.slice(4)}</code></pre>`; continue; }
    flushList();
    para.push(line.replace(/^#{1,6}\s+/, ""));
  }
  if (code !== null) out += `<pre><code>${code.join("\n")}</code></pre>`;
  flushPara(); flushList(); flushQuote();
  return out;
}

// ---- routing -----------------------------------------------------------------
function parseRoute() {
  const raw = location.hash.replace(/^#/, "") || "/";
  const [path, qs] = raw.split("?");
  const q = new URLSearchParams(qs || "");
  const parts = path.split("/").filter(Boolean);
  if (!parts.length) return { name: "feed", feed: "home", q };
  if (parts[0] === "popular") return { name: "feed", feed: "popular", q };
  if (parts[0] === "r" && parts[1]) return { name: "feed", feed: "sub", sub: decodeURIComponent(parts[1]), q };
  if (parts[0] === "search") return { name: "search", q };
  if (parts[0] === "post" && parts[1]) return { name: "post", id: decodeURIComponent(parts[1]), q };
  if (parts[0] === "accounts") return { name: "accounts", q };
  if (parts[0] === "pair" && !parts[1]) return { name: "pair", q };
  if (parts[0] === "settings") return { name: "settings", q };
  return { name: "feed", feed: "home", q };
}
const feedHash = (r, extra = {}) => {
  const base = r.feed === "popular" ? "#/popular" : r.feed === "sub" ? `#/r/${encodeURIComponent(r.sub)}` : r.name === "search" ? "#/search" : "#/";
  const q = new URLSearchParams(r.q);
  for (const [k, v] of Object.entries(extra)) { if (v == null || v === "") q.delete(k); else q.set(k, v); }
  const s = q.toString();
  return base + (s ? "?" + s : "");
};

let generation = 0;
async function route() {
  if (location.hash.startsWith("#/pair/")) await openPairLink(takePairFromHash());
  const r = parseRoute();
  const gen = ++generation;
  document.querySelectorAll(".bottom a").forEach((a) => {
    const n = a.dataset.nav;
    a.classList.toggle("on", (n === "home" && r.name === "feed" && r.feed === "home") || (n === "popular" && r.feed === "popular") || n === r.name);
  });
  if (r.name !== "feed" && r.name !== "search") sortsBar.innerHTML = "";
  window.scrollTo(0, r.name === "post" ? 0 : (scrollMemory.get(location.hash) || 0));
  try {
    if (r.name === "feed") await renderFeed(r, gen);
    else if (r.name === "search") await renderSearch(r, gen);
    else if (r.name === "post") await renderPost(r, gen);
    else if (r.name === "accounts") await renderAccounts(r);
    else if (r.name === "pair") await renderPair(r, gen);
    else if (r.name === "settings") await renderSettings();
  } catch (e) {
    if (gen === generation) view.innerHTML = `<div class="error">${esc(e.message)}<br><button class="btn" data-retry type="button">${icon("refresh")} Retry</button></div>`;
  }
}
const scrollMemory = new Map();
addEventListener("scroll", () => { scrollMemory.set(location.hash, scrollY); }, { passive: true });
addEventListener("hashchange", route);
// CSP forbids inline handlers, so buttons in rendered HTML are delegated here.
view.addEventListener("click", (e) => {
  if (e.target.closest("[data-retry]")) route();
  else if (e.target.closest("[data-back]")) { if (history.length > 1) history.back(); else location.hash = "#/"; }
});

// ---- feed --------------------------------------------------------------------
function sortBar(r, kind, title, sort) {
  const options = sortsFor(kind);
  const t = r.q.get("t") || "day";
  sortsBar.innerHTML =
    `<span class="title">${esc(title)}</span>` +
    options.map((s) => `<a href="${feedHash(r, { sort: s, after: null })}" class="${s === sort ? "on" : ""}">${icon(SORT_ICON[s])}${s}</a>`).join("") +
    (sort === "top" ? `<select aria-label="Time range">${RANGES.map((x) => `<option ${x === t ? "selected" : ""}>${x}</option>`).join("")}</select>` : "");
  const sel = $("select", sortsBar);
  if (sel) sel.onchange = () => { location.hash = feedHash(r, { t: sel.value }); };
}

function postPreview(p) {
  const c = p.content || {};
  const hide = settings.blurNsfw && (p.nsfw || p.spoiler);
  const wrap = (inner, badge = "", extra = "") => `<div class="preview${hide ? " blur" : ""}" ${extra}>${inner}${badge}</div>`;
  if (!settings.images) return p.thumbnail ? `<img class="thumb" loading="lazy" alt="" src="${esc(media(p.thumbnail))}">` : "";
  if (c.kind === "image") return wrap(`<img loading="lazy" decoding="async" alt="" src="${esc(media(c.url))}">`);
  if (c.kind === "gallery" && c.items && c.items.length) return wrap(`<img loading="lazy" decoding="async" alt="" src="${esc(media(c.items[0].url))}">`, `<span class="badge">${icon("image")} ${c.items.length}</span>`);
  if (c.kind === "video" && (c.thumbnail || p.thumbnail)) return wrap(`<img loading="lazy" alt="" src="${esc(media(c.thumbnail || p.thumbnail))}">`, `<span class="play">${icon("play")}</span>`);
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
  const domain = p.domain || (p.content && p.content.url ? (() => { try { return new URL(p.content.url).hostname; } catch { return ""; } })() : "");
  return `<article class="card" tabindex="0" data-id="${esc(p.id)}">
    <div class="meta"><a class="sub" href="#/r/${encodeURIComponent(p.subreddit)}">r/${esc(p.subreddit)}</a><span>u/${esc(p.author)}</span><span>${ago(p.created_utc)}</span>${tags(p)}</div>
    <h2>${esc(p.title)}</h2>
    ${postPreview(p)}
    <div class="stats"><span class="score">${icon("up")} ${fmt(p.score)}</span><span>${icon("chat")} ${fmt(p.num_comments)}</span>${domain && !p.is_self ? `<span class="domain">${esc(domain)}</span>` : ""}</div>
  </article>`;
}

const postCache = new Map();
function bindCards(root) {
  root.querySelectorAll(".card:not([data-bound])").forEach((el) => {
    el.dataset.bound = "1";
    const open = (ev) => {
      if (ev.target.closest("a")) return;
      const pv = ev.target.closest(".preview.blur");
      if (pv) { pv.classList.remove("blur"); ev.stopPropagation(); return; }
      location.hash = "#/post/" + encodeURIComponent(el.dataset.id);
    };
    el.addEventListener("click", open);
    el.addEventListener("keydown", (ev) => { if (ev.key === "Enter") open(ev); });
  });
}

async function pagedList(gen, fetchPage, header = "") {
  view.innerHTML = header + `<div class="loading"><span class="spinner"></span></div>`;
  let page = await fetchPage(null);
  if (gen !== generation) return;
  const list = document.createElement("div");
  const status = document.createElement("div");
  status.className = "more-status";
  const sentinel = document.createElement("div");
  sentinel.className = "sentinel";
  view.innerHTML = header;
  view.append(list, status, sentinel);
  const add = (pg) => {
    pg.posts.forEach((p) => postCache.set(p.id, p));
    list.insertAdjacentHTML("beforeend", pg.posts.map(card).join(""));
    bindCards(list);
    status.textContent = pg.has_more && pg.after ? "" : list.children.length ? "· end ·" : "";
  };
  if (!page.posts.length) { view.innerHTML = header + `<div class="empty">Nothing here.</div>`; return; }
  add(page);
  let busy = false;
  const io = new IntersectionObserver(async (entries) => {
    if (!entries.some((e) => e.isIntersecting) || busy || !page.has_more || !page.after || gen !== generation) return;
    busy = true;
    status.innerHTML = `<span class="spinner"></span>`;
    try { page = await fetchPage(page.after); if (gen === generation) add(page); }
    catch (e) { status.textContent = e.message; }
    busy = false;
  }, { rootMargin: "800px" });
  io.observe(sentinel);
}

async function renderFeed(r, gen) {
  const kind = r.feed;
  const options = sortsFor(kind);
  const sort = options.includes(r.q.get("sort")) ? r.q.get("sort") : options[0];
  const title = kind === "home" ? "Home" : kind === "popular" ? "Popular" : "r/" + r.sub;
  sortBar(r, kind, title, sort);
  $("#go-input").value = kind === "sub" ? "r/" + r.sub : "";
  const sub = kind === "home" ? "home" : kind === "popular" ? "popular" : r.sub;
  const t = r.q.get("t") || "day";
  await pagedList(gen, (after) => {
    const qs = new URLSearchParams({ sub, sort, limit: "25" });
    if (sort === "top") qs.set("t", t);
    if (after) qs.set("after", after);
    return api("feed?" + qs);
  });
}

async function renderSearch(r, gen) {
  const q = r.q.get("q") || "";
  const sort = sortsFor("search").includes(r.q.get("sort")) ? r.q.get("sort") : sortsFor("search")[0];
  $("#go-input").value = q;
  if (!q) {
    sortsBar.innerHTML = "";
    view.innerHTML = `<div class="empty">${icon("search")} Type a search in the box above, or <code class="inline">r/name</code> to open a subreddit.</div>`;
    $("#go-input").focus();
    return;
  }
  sortBar(r, "search", "Search", sort);
  const sub = r.q.get("sub") || "";
  await pagedList(gen, (after) => {
    const qs = new URLSearchParams({ q, sort, limit: "25" });
    if (sub) qs.set("sub", sub);
    if (sort === "top") qs.set("t", r.q.get("t") || "all");
    if (after) qs.set("after", after);
    return api("search?" + qs);
  }, sub ? `<div class="notice">Searching r/${esc(sub)}</div>` : "");
}

// ---- post + comments -----------------------------------------------------------
function postMedia(p) {
  const c = p.content || {};
  const hide = settings.blurNsfw && (p.nsfw || p.spoiler) ? " blur" : "";
  if (c.kind === "image") return `<div class="preview${hide}"><img alt="" src="${esc(media(c.url))}"></div>`;
  if (c.kind === "gallery" && c.items) return `<div class="gallery">${c.items.map((i) => `<img loading="lazy" alt="" src="${esc(media(i.url))}">`).join("")}</div>`;
  if (c.kind === "video") {
    const th = c.thumbnail || p.thumbnail;
    return (th ? `<a class="preview${hide}" href="${esc(c.url)}" target="_blank" rel="noopener noreferrer"><img alt="" src="${esc(media(th))}"><span class="play">${icon("play")}</span></a>` : "") +
      `<a class="linkout" href="${esc(c.url)}" target="_blank" rel="noopener noreferrer">${icon("play")}<span>${esc(c.url)}</span></a>`;
  }
  if (c.kind === "link") return `<a class="linkout" href="${esc(c.url)}" target="_blank" rel="noopener noreferrer">${icon("external")}<span>${esc(c.url)}</span></a>`;
  if (c.kind === "removed") return `<div class="notice">This post was removed.</div>`;
  return "";
}

function commentHtml(c, op) {
  if (c.is_more) return `<div class="more-link">+${c.more_count} more ${c.more_count === 1 ? "reply" : "replies"}</div>`;
  const kids = (c.replies || []).map((x) => commentHtml(x, op)).join("");
  const count = countReplies(c);
  return `<div class="comment">
    <div class="c-head"><span class="toggle">${icon("down")}</span><span class="author${c.author === op ? " op" : ""}">${c.deleted ? "[deleted]" : "u/" + esc(c.author)}</span><span>${icon("up")}${fmt(c.score)}</span><span>${ago(c.created_utc)}</span><span class="hidden-count">${count ? `(${count} hidden)` : ""}</span></div>
    <div class="c-body md">${c.removed ? "<p><em>[removed]</em></p>" : markdown(c.body)}</div>
    ${kids ? `<div class="replies">${kids}</div>` : ""}
  </div>`;
}
function countReplies(c) { return (c.replies || []).reduce((n, x) => n + 1 + countReplies(x), 0); }

async function renderPost(r, gen) {
  sortsBar.innerHTML = "";
  const id = r.id;
  const csort = r.q.get("sort") || "best";
  const cached = postCache.get(id);
  const head = (p) => `<button class="back" data-back type="button">${icon("back")} back</button>
    <article class="post">
      <div class="meta"><a class="sub" href="#/r/${encodeURIComponent(p.subreddit)}">r/${esc(p.subreddit)}</a><span>u/${esc(p.author)}</span><span>${ago(p.created_utc)}</span>${tags(p)}</div>
      <h1>${esc(p.title)}</h1>
      ${postMedia(p)}
      ${p.body ? `<div class="md">${markdown(p.body)}</div>` : ""}
      <div class="stats"><span class="score">${icon("up")} ${fmt(p.score)}</span><span>${icon("chat")} ${fmt(p.num_comments)}</span>${p.permalink ? `<a class="domain" href="${esc(p.permalink.startsWith("http") ? p.permalink : "https://www.reddit.com" + p.permalink)}" target="_blank" rel="noopener noreferrer">${icon("external")} reddit</a>` : ""}</div>
    </article>
    <div class="comments-head"><h2>${icon("chat")} Comments</h2><select id="csort" aria-label="Comment sort">${["best", "top", "new", "controversial", "old"].map((s) => `<option ${s === csort ? "selected" : ""}>${s}</option>`).join("")}</select></div>
    <div id="comments"><div class="loading"><span class="spinner"></span></div></div>`;
  view.innerHTML = cached ? head(cached) : `<div class="loading"><span class="spinner"></span></div>`;
  const post = cached || await api("post/" + encodeURIComponent(id));
  if (gen !== generation) return;
  if (!cached) { postCache.set(id, post); view.innerHTML = head(post); }
  view.querySelectorAll(".preview.blur").forEach((el) => el.addEventListener("click", (e) => { if (el.classList.contains("blur")) { e.preventDefault(); el.classList.remove("blur"); } }));
  $("#csort").onchange = (e) => { location.hash = `#/post/${encodeURIComponent(id)}?sort=${e.target.value}`; };
  const box = $("#comments");
  try {
    const data = await api(`comments/${encodeURIComponent(id)}?sort=${encodeURIComponent(csort)}`);
    if (gen !== generation) return;
    box.innerHTML = data.comments.length ? data.comments.map((c) => commentHtml(c, post.author)).join("") : `<div class="empty">No comments yet.</div>`;
    box.addEventListener("click", (e) => {
      const h = e.target.closest(".c-head");
      if (h && !e.target.closest("a")) h.parentElement.classList.toggle("collapsed");
    });
  } catch (e) {
    box.innerHTML = `<div class="error">${esc(e.message)}</div>`;
  }
}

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

function bindAccountRows(root, after) {
  root.querySelectorAll("button.pick").forEach((b) => b.onclick = async () => {
    try { await api("accounts/active", { method: "POST", body: { id: b.dataset.id } }); toast("Switched account"); postCache.clear(); await after(); }
    catch (e) { toast(e.message, true); }
  });
  root.querySelectorAll("[data-remove]").forEach((b) => b.onclick = async () => {
    if (!confirm(`Remove ${b.dataset.remove}? Its saved token or cookie is deleted.`)) return;
    try { await api("accounts/" + encodeURIComponent(b.dataset.remove), { method: "DELETE" }); toast("Removed"); await after(); }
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
  const done = async (res) => { toast(`Added ${res.active.display}`); postCache.clear(); await after(); };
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
  refreshAccountButton().catch(() => {});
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
  if (!notice || !PUBLIC) return;
  const acct = sendingAccount();
  notice.innerHTML = acct
    ? `${icon("user")} Reading Reddit as ${esc(acct.label)} · account stored on this device only · <a href="#/accounts">manage</a>`
    : `${icon("globe")} Public read-only archive of Reddit via Arctic Shift · newest first · scores as archived · <a href="#/accounts">use your account</a> or get the app`;
  notice.hidden = false;
}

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
    sheet.innerHTML = `<div class="row" style="justify-content:space-between;margin-bottom:6px"><h2 style="margin:0;font:600 15px var(--mono)">${icon("users")} Switch account</h2><button class="icon-btn" type="button" data-close aria-label="Close">${icon("close")}</button></div>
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
    sheet.innerHTML = `<div class="row" style="justify-content:space-between;margin-bottom:6px"><h2 style="margin:0;font:600 15px var(--mono)">${icon("users")} Switch account</h2><button class="icon-btn" type="button" data-close aria-label="Close">${icon("close")}</button></div>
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
  let health = {};
  try { health = await api("health"); } catch { /* offline */ }
  const toggle = (k, label, hint) => `<label class="switch"><span>${label}${hint ? `<small>${hint}</small>` : ""}</span><input type="checkbox" data-k="${k}" ${settings[k] ? "checked" : ""}></label>`;
  view.innerHTML = `<div class="panel"><h2>${icon("settings")} Settings</h2>
      <div class="seg" role="radiogroup" aria-label="Theme">
        ${["dark", "light", "system"].map((t) => `<button type="button" data-theme="${t}" class="${settings.theme === t ? "on" : ""}">${icon(t === "light" ? "sun" : t === "dark" ? "moon" : "settings")} ${t}</button>`).join("")}
      </div>
      ${toggle("images", "Load images", "Off shows thumbnails only")}
      ${toggle("blurNsfw", "Blur NSFW and spoilers", "Tap a blurred image to reveal it")}
      ${toggle("openEmoji", "OpenEmoji font", "Downloaded once (about 31 MB) the first time an emoji appears")}
    </div>
    <div class="panel"><h2>${icon("key")} API token</h2>
      <p class="hint">Only needed when the server listens beyond localhost. ${health.auth ? "This server requires a token." : "This server does not require one."}</p>
      <label class="field">Bearer token<input id="tok" type="password" autocomplete="off" value="${esc(token())}"></label>
      <button class="btn" type="button" id="tok-save">${icon("check")} Save token</button>
    </div>
    <div class="panel"><h2>${icon("terminal")} About</h2>
      <p class="hint">ReddTTYtui ${esc(health.version || "")}: one binary with a terminal UI, CLI, MCP server and this web app. Not affiliated with Reddit.</p>
      <button class="btn" type="button" data-reset>${icon("refresh")} Reload the latest version</button>
    </div>`;
  view.querySelectorAll("[data-theme]").forEach((b) => b.onclick = () => { saveSetting("theme", b.dataset.theme); renderSettings(); });
  view.querySelectorAll("input[data-k]").forEach((i) => i.onchange = () => saveSetting(i.dataset.k, i.checked));
  $("#tok-save").onclick = () => { store.set("token", $("#tok").value.trim()); toast("Token saved"); refreshAccountButton().catch(() => {}); };
}

// ---- search box ----------------------------------------------------------------
$("#go").addEventListener("submit", (e) => {
  e.preventDefault();
  const v = $("#go-input").value.trim();
  if (!v) return;
  const m = v.match(/^\/?r\/([A-Za-z0-9_]{2,21})\/?$/i) || v.match(/^reddit\.com\/r\/([A-Za-z0-9_]+)/i);
  if (m) location.hash = "#/r/" + m[1];
  else if (/^(popular|all)$/i.test(v)) location.hash = "#/popular";
  else location.hash = "#/search?q=" + encodeURIComponent(v);
  $("#go-input").blur();
});
addEventListener("keydown", (e) => {
  if (e.key === "/" && !/input|textarea|select/i.test(document.activeElement.tagName)) { e.preventDefault(); $("#go-input").focus(); }
});

// ---- boot ----------------------------------------------------------------------
document.querySelectorAll(".oi[data-icon]").forEach((el) => { el.textContent = String.fromCodePoint(ICONS[el.dataset.icon] || ICONS.right); });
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
  try { PUBLIC = !!(await api("health")).public; } catch { /* offline: keep defaults */ }
  if (PUBLIC) {
    document.body.classList.add("public");
    const tab = $('.bottom a[data-nav="accounts"] span:last-child');
    if (tab) tab.textContent = "Account";
  }
  if (pendingPair !== null) { const payload = pendingPair; pendingPair = null; await openPairLink(payload); }
  showPublicNotice();
  refreshAccountButton().catch(() => {});
  route();
})();
