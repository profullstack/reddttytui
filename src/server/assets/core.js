// ReddTTYtui web app core: the key map, markdown, local library (bookmarks,
// read state, favorites, filters), comment tree helpers and routes. No DOM
// here, so Node tests load it the way pair.js is loaded (tests/web).
"use strict";
(function (root) {
  // ---- key map ---------------------------------------------------------------
  // One table drives both the key handler and the `?` help overlay, so the
  // overlay can never list a key that does nothing. Keys match the terminal
  // app (src/app/help.rs). Each bind is [key, action]; `key` is what keyName()
  // returns for the event.
  const b = (keys, desc, ...binds) => ({ keys, desc, binds });
  const KEYMAP = [
    {
      id: "global", title: "GLOBAL", entries: [
        b("?", "Open this help", ["?", "help"]),
        b("S", "Settings", ["S", "settings"]),
        b(": / Ctrl+P", "Command palette", [":", "palette"], ["Ctrl+p", "palette"]),
        b("T", "Cycle theme", ["T", "theme"]),
        b("Esc", "Back / close", ["Escape", "back"]),
      ],
    },
    {
      id: "feed", title: "FEED", entries: [
        b("j / k", "Next / previous post", ["j", "next"], ["k", "prev"]),
        b("↑ / ↓", "Same as j / k", ["ArrowDown", "next"], ["ArrowUp", "prev"]),
        b("J / K", "Scroll one line", ["J", "lineDown"], ["K", "lineUp"]),
        b("← / →", "Focus sidebar / feed", ["ArrowLeft", "focusSidebar"], ["ArrowRight", "focusMain"]),
        b("PgUp / PgDn", "Move by half a viewport", ["PageUp", "pageUp"], ["PageDown", "pageDown"]),
        b("Home / End", "First / last loaded post", ["Home", "first"], ["End", "last"]),
        b("Enter", "Open selected post", ["Enter", "open"]),
        b("s", "Feed sort menu", ["s", "sortMenu"]),
        b("t", "Top time range", ["t", "rangeMenu"]),
        b("g", "Go to subreddit", ["g", "goSub"]),
        b("/", "Search posts", ["/", "search"]),
        b("r", "Refresh first page", ["r", "refresh"]),
        b("R", "Retry a failed “load more”", ["R", "retryMore"]),
        b("o", "Open post or link in a new tab", ["o", "openLink"]),
        b("v", "Open image / gallery", ["v", "viewer"]),
        b("x", "Reveal NSFW or spoiler", ["x", "reveal"]),
        b("f", "Favorite subreddit", ["f", "favorite"]),
        b("b", "Bookmark selected post", ["b", "bookmark"]),
        b("B", "Open bookmarks", ["B", "bookmarks"]),
        b("m", "Toggle read / unread", ["m", "toggleRead"]),
        b("y", "Copy post permalink", ["y", "copyLink"]),
        b("i", "Community info", ["i", "info"]),
        b("I", "Copy image URL", ["I", "copyImage"]),
        b("M / A / D", "Mute subreddit / author / domain", ["M", "muteSub"], ["A", "muteAuthor"], ["D", "muteDomain"]),
        b("u", "Undo the last quick mute", ["u", "undoMute"]),
        b("Y", "Open comments on Reddit", ["Y", "openReddit"]),
        b("G", "Open subreddit on Reddit", ["G", "openSubReddit"]),
        b("h", "Show / hide sidebar", ["h", "sidebar"]),
      ],
    },
    {
      id: "post", title: "POST DETAIL", entries: [
        b("j / k", "Next / previous comment", ["j", "next"], ["k", "prev"]),
        b("↑ / ↓", "Same as j / k", ["ArrowDown", "next"], ["ArrowUp", "prev"]),
        b("← / →", "Focus body / comments", ["ArrowLeft", "focusBody"], ["ArrowRight", "focusComments"]),
        b("Home / End", "Start / end of page", ["Home", "first"], ["End", "last"]),
        b("Enter", "Toggle comment or load more", ["Enter", "toggle"]),
        b("c", "Toggle selected comment", ["c", "toggle"]),
        b("[ / ]", "Previous / next root comment", ["[", "prevRoot"], ["]", "nextRoot"]),
        b("p", "Jump to parent comment", ["p", "parent"]),
        b("z", "Collapse / expand all threads", ["z", "collapseAll"]),
        b("O", "Only original poster's comments", ["O", "opOnly"]),
        b("n", "Next unread comment", ["n", "nextUnread"]),
        b("y", "Copy comment permalink", ["y", "copyLink"]),
        b("i", "Community info", ["i", "info"]),
        b("I", "Copy post image URL", ["I", "copyImage"]),
        b("M / A / D", "Mute subreddit / author / domain", ["M", "muteSub"], ["A", "muteAuthor"], ["D", "muteDomain"]),
        b("u", "Undo the last quick mute", ["u", "undoMute"]),
        b("Y", "Open permalink on Reddit", ["Y", "openReddit"]),
        b("G", "Open subreddit on Reddit", ["G", "openSubReddit"]),
        b("s", "Comment sort menu", ["s", "sortMenu"]),
        b("v", "Open image / gallery", ["v", "viewer"]),
        b("o", "Open post or link in a new tab", ["o", "openLink"]),
        b("x", "Reveal NSFW or spoiler", ["x", "reveal"]),
        b("r", "Refresh post and comments", ["r", "refresh"]),
        b("b / B", "Bookmark / bookmarks list", ["b", "bookmark"], ["B", "bookmarks"]),
        b("m", "Toggle post read state", ["m", "toggleRead"]),
        b("f", "Favorite subreddit", ["f", "favorite"]),
        b("/ / g", "Search / go to subreddit", ["/", "search"], ["g", "goSub"]),
        b("Esc", "Back to feed", ["Escape", "back"]),
      ],
    },
    {
      id: "viewer", title: "IMAGE VIEWER", entries: [
        b("← / h", "Previous image", ["ArrowLeft", "prevImage"], ["h", "prevImage"]),
        b("→ / l", "Next image", ["ArrowRight", "nextImage"], ["l", "nextImage"]),
        b("Home / End", "First / last image", ["Home", "firstImage"], ["End", "lastImage"]),
        b("o", "Open image in a new tab", ["o", "openImage"]),
        b("y / I", "Copy image URL", ["y", "copyImage"], ["I", "copyImage"]),
        b("Y", "Open comments on Reddit", ["Y", "openReddit"]),
        b("+ / -", "Zoom in / out", ["+", "zoomIn"], ["=", "zoomIn"], ["-", "zoomOut"]),
        b("Shift+arrows", "Pan a zoomed image", ["Shift+ArrowLeft", "panLeft"], ["Shift+ArrowRight", "panRight"], ["Shift+ArrowUp", "panUp"], ["Shift+ArrowDown", "panDown"]),
        b("0", "Reset zoom and pan", ["0", "zoomReset"]),
        b("Esc", "Close viewer", ["Escape", "close"]),
      ],
    },
    {
      id: "menu", title: "SORT & RANGE", entries: [
        b("j / k", "Move selection", ["j", "down"], ["k", "up"], ["ArrowDown", "down"], ["ArrowUp", "up"]),
        b("Enter", "Apply", ["Enter", "apply"]),
        b("h / l", "Cycle Top range", ["h", "rangePrev"], ["l", "rangeNext"], ["ArrowLeft", "rangePrev"], ["ArrowRight", "rangeNext"]),
        b("Esc", "Close without applying", ["Escape", "close"]),
      ],
    },
    {
      id: "saved", title: "BOOKMARKS", entries: [
        b("j / k", "Move between saved posts", ["j", "next"], ["k", "prev"], ["ArrowDown", "next"], ["ArrowUp", "prev"]),
        b("Enter", "Open saved post", ["Enter", "open"]),
        b("d / Delete", "Remove selected bookmark", ["d", "removeBookmark"], ["Delete", "removeBookmark"]),
        b("Esc", "Back", ["Escape", "back"]),
      ],
    },
    {
      id: "palette", title: "COMMAND PALETTE", entries: [
        b("Characters", "Filter commands"),
        b("↑ / ↓", "Move selection", ["ArrowDown", "down"], ["ArrowUp", "up"], ["Tab", "down"]),
        b("Enter", "Run selected command", ["Enter", "apply"]),
        b("Esc", "Close palette", ["Escape", "close"]),
      ],
    },
    {
      id: "touch", title: "MOUSE & TOUCH", entries: [
        b("Tap card", "Open post"),
        b("Tap comment header", "Collapse / expand"),
        b("Swipe gallery", "Previous / next image"),
        b("Tap image", "Open the viewer"),
        b("Tap outside", "Close a dialog"),
      ],
    },
  ];
  // Screens use more than one section: the saved list is a feed too.
  const CONTEXTS = {
    feed: ["feed", "global"],
    saved: ["saved", "feed", "global"],
    post: ["post", "global"],
    viewer: ["viewer"],
    menu: ["menu"],
    palette: ["palette"],
    help: [],
    other: ["global"],
  };

  // The key name for a keyboard event: printable keys as typed ("J", "?"),
  // named keys with a Shift+ prefix, and Ctrl+ for Ctrl or Cmd.
  function keyName(ev) {
    let k = ev.key;
    if (!k) return "";
    if (k === "Esc") k = "Escape";
    if (k === "Up" || k === "Down" || k === "Left" || k === "Right") k = "Arrow" + k;
    const printable = k.length === 1;
    if (ev.ctrlKey || ev.metaKey) return "Ctrl+" + (printable ? k.toLowerCase() : k);
    if (ev.altKey) return "";
    if (!printable && ev.shiftKey && k !== "Shift") return "Shift+" + k;
    return k;
  }

  function resolveKey(context, ev) {
    const name = typeof ev === "string" ? ev : keyName(ev);
    if (!name) return null;
    for (const id of CONTEXTS[context] || CONTEXTS.other) {
      const section = KEYMAP.find((s) => s.id === id);
      for (const entry of section.entries) for (const [key, action] of entry.binds) if (key === name) return action;
    }
    return null;
  }

  // Help sections for a screen: its own sections first, then the rest.
  function helpSections(context, filter = "") {
    const first = CONTEXTS[context] || CONTEXTS.other;
    const order = [...first, ...KEYMAP.map((s) => s.id).filter((id) => !first.includes(id))];
    const q = filter.trim().toLowerCase();
    return order
      .map((id) => KEYMAP.find((s) => s.id === id))
      .map((s) => ({ id: s.id, title: s.title, entries: s.entries.filter((e) => !q || e.keys.toLowerCase().includes(q) || e.desc.toLowerCase().includes(q)) }))
      .filter((s) => s.entries.length);
  }

  // ---- themes (the terminal app's ThemeMode::ALL, same order) ----------------
  const THEMES = [
    ["hq", "HQ"], ["dark", "dark"], ["light", "light"], ["latte", "Catppuccin Latte"],
    ["frappe", "Catppuccin Frappe"], ["macchiato", "Catppuccin Macchiato"], ["mocha", "Catppuccin Mocha"],
    ["high-contrast", "High contrast"], ["mono", "Monochrome"], ["dracula", "Dracula"], ["nord", "Nord"],
    ["tokyo-night", "Tokyo Night"], ["gruvbox", "Gruvbox"], ["matrix", "Matrix"],
  ];
  const LIGHT_THEMES = ["light", "latte"];
  function nextTheme(current) {
    const i = THEMES.findIndex(([id]) => id === current);
    return THEMES[(i + 1) % THEMES.length][0];
  }
  const themeLabel = (id) => (THEMES.find(([t]) => t === id) || [id, id])[1];

  // ---- text helpers ----------------------------------------------------------
  const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  const fmt = (n) => { n = Number(n) || 0; const a = Math.abs(n); return a >= 1e6 ? (n / 1e6).toFixed(1) + "m" : a >= 1e4 ? Math.round(n / 1e3) + "k" : a >= 1e3 ? (n / 1e3).toFixed(1) + "k" : String(n); };
  function ago(ts, now = Date.now() / 1000) {
    if (!ts) return "";
    const s = Math.max(0, now - ts);
    for (const [n, u] of [[31536000, "y"], [2592000, "mo"], [604800, "w"], [86400, "d"], [3600, "h"], [60, "m"]]) if (s >= n) return Math.floor(s / n) + u;
    return "now";
  }
  function duration(sec) {
    sec = Math.max(0, Math.floor(Number(sec) || 0));
    if (!sec) return "";
    const h = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60), s = sec % 60;
    const pad = (x) => String(x).padStart(2, "0");
    return h ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
  }
  // First lines of a self post for a card, markdown stripped.
  function excerpt(body, max = 220) {
    const text = String(body || "")
      .replace(/```[\s\S]*?```/g, " ")
      .replace(/!\[[^\]]*\]\([^)]*\)/g, " ")
      .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
      .replace(/^\s{0,3}(#{1,6}|>|[-*+]|\d+[.)])\s+/gm, "")
      .replace(/[*_~`^]+/g, "")
      .replace(/&gt;!|!&lt;|>!|!</g, "")
      .replace(/\s+/g, " ")
      .trim();
    if (text.length <= max) return text;
    const cut = text.slice(0, max);
    return cut.slice(0, Math.max(cut.lastIndexOf(" "), max - 20)) + "…";
  }

  // ---- markdown (escape first, then a safe subset) ----------------------------
  const SAFE_URL = /^(https?:\/\/|\/r\/|\/u\/|#)/i;
  // Input is already HTML-escaped. Code spans and links are set aside first so
  // emphasis rules never reach inside a URL.
  function inline(s) {
    const kept = [];
    const keep = (html) => { kept.push(html); return `\u0000${kept.length - 1}\u0000`; };
    const ext = (url, text) => keep(`<a href="${url}" target="_blank" rel="noopener noreferrer">${text}</a>`);
    s = s
      .replace(/`([^`]+)`/g, (_, c) => keep(`<code>${c}</code>`))
      .replace(/\[([^\]]+)\]\(([^\s)]+)\)/g, (m, t, u) => {
        const url = u.replace(/&amp;/g, "&");
        if (!SAFE_URL.test(url)) return t;
        if (/^\/r\//i.test(url)) return keep(`<a href="#${esc(url.replace(/\/$/, ""))}">${t}</a>`);
        if (/^\/u\//i.test(url)) return ext(`https://www.reddit.com${esc(url)}`, t);
        return ext(esc(url), t);
      })
      .replace(/(^|[\s(])(https?:\/\/[^\s<)"]+?)(?=[.,;:!?]?(?:\s|$|\)|&quot;|&#39;|<))/g, (_, p, u) => p + ext(u, u))
      .replace(/(^|[\s(])\/?r\/([A-Za-z0-9_]{2,21})\b/g, (_, p, r) => p + keep(`<a href="#/r/${r}">r/${r}</a>`))
      .replace(/(^|[\s(])\/?u\/([A-Za-z0-9_-]{3,20})\b/g, (_, p, u) => p + ext(`https://www.reddit.com/user/${u}`, `u/${u}`))
      .replace(/\*\*\*([^*]+)\*\*\*/g, "<strong><em>$1</em></strong>")
      .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
      .replace(/(^|[^\w*])__([^_]+)__(?!\w)/g, "$1<strong>$2</strong>")
      .replace(/(^|[^*])\*([^*\s][^*]*)\*/g, "$1<em>$2</em>")
      .replace(/(^|[^\w_])_([^_\s][^_]*)_(?!\w)/g, "$1<em>$2</em>")
      .replace(/~~([^~]+)~~/g, "<del>$1</del>")
      .replace(/&gt;!(.+?)!&lt;/g, '<span class="spoiler" tabindex="0">$1</span>')
      .replace(/\^\(([^)]+)\)/g, "<sup>$1</sup>")
      .replace(/\^([^\s^]+)/g, "<sup>$1</sup>");
    // Links can wrap kept code spans, so restore until nothing is left.
    for (let n = 0; n < 3 && s.includes("\u0000"); n++) s = s.replace(/\u0000(\d+)\u0000/g, (_, i) => kept[Number(i)]);
    return s;
  }
  function tableRow(line) {
    return line.trim().replace(/^\|/, "").replace(/\|$/, "").split("|").map((c) => c.trim());
  }
  function markdown(src) {
    const lines = esc(src || "").replace(/\r/g, "").split("\n");
    let out = "", para = [], list = null, code = null, quote = [];
    const flushPara = () => { if (para.length) { out += `<p>${inline(para.join(" "))}</p>`; para = []; } };
    const flushList = () => { if (list) { out += `<${list.tag}>${list.items.map((i) => `<li>${inline(i)}</li>`).join("")}</${list.tag}>`; list = null; } };
    const flushQuote = () => { if (quote.length) { out += `<blockquote>${markdown(quote.join("\n").replace(/&gt;/g, ">").replace(/&lt;/g, "<").replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, "&"))}</blockquote>`; quote = []; } };
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      if (code !== null) {
        if (/^\s*```/.test(line)) { out += `<pre><code>${code.join("\n")}</code></pre>`; code = null; } else code.push(line);
        continue;
      }
      if (/^\s*```/.test(line)) { flushPara(); flushList(); flushQuote(); code = []; continue; }
      const q = line.match(/^\s*&gt;\s?(.*)$/);
      if (q && !/^&gt;!/.test(line.trim())) { flushPara(); flushList(); quote.push(q[1]); continue; } else flushQuote();
      // Tables: a header row, then a |---|:--:| separator row.
      if (line.includes("|") && i + 1 < lines.length && /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/.test(lines[i + 1])) {
        flushPara(); flushList();
        const head = tableRow(line);
        const align = tableRow(lines[i + 1]).map((c) => (/^:-+:$/.test(c) ? "center" : /-+:$/.test(c) ? "right" : ""));
        const cell = (tag, c, j) => `<${tag}${align[j] ? ` style="text-align:${align[j]}"` : ""}>${inline(c)}</${tag}>`;
        let rows = "";
        i += 2;
        while (i < lines.length && lines[i].includes("|") && lines[i].trim()) { rows += `<tr>${tableRow(lines[i]).map((c, j) => cell("td", c, j)).join("")}</tr>`; i++; }
        i--;
        out += `<div class="table"><table><thead><tr>${head.map((c, j) => cell("th", c, j)).join("")}</tr></thead><tbody>${rows}</tbody></table></div>`;
        continue;
      }
      const heading = line.match(/^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/);
      if (heading) { flushPara(); flushList(); const n = Math.min(6, heading[1].length + 2); out += `<h${n}>${inline(heading[2])}</h${n}>`; continue; }
      if (/^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(line)) { flushPara(); flushList(); out += "<hr>"; continue; }
      const ul = line.match(/^\s*[-*+]\s+(.*)$/), ol = line.match(/^\s*\d+[.)]\s+(.*)$/);
      if (ul || ol) {
        flushPara();
        const tag = ul ? "ul" : "ol";
        if (!list || list.tag !== tag) { flushList(); list = { tag, items: [] }; }
        list.items.push((ul || ol)[1]);
        continue;
      }
      if (/^\s*$/.test(line)) { flushPara(); flushList(); continue; }
      if (/^\s{4}/.test(line) && !para.length && !list) {
        const block = [line.slice(4)];
        while (i + 1 < lines.length && (/^\s{4}/.test(lines[i + 1]) || (/^\s*$/.test(lines[i + 1]) && i + 2 < lines.length && /^\s{4}/.test(lines[i + 2])))) block.push(lines[++i].slice(4));
        out += `<pre><code>${block.join("\n")}</code></pre>`;
        continue;
      }
      if (list && /^\s{2,}\S/.test(line)) { list.items[list.items.length - 1] += " " + line.trim(); continue; }
      flushList();
      // Two trailing spaces are a hard line break.
      para.push(/ {2,}$/.test(line) ? line.trimEnd() + "<br>" : line);
    }
    if (code !== null) out += `<pre><code>${code.join("\n")}</code></pre>`;
    flushPara(); flushList(); flushQuote();
    return out.replace(/<br> /g, "<br>");
  }

  // ---- posts -----------------------------------------------------------------
  function hostOf(url) {
    try { return new URL(url).hostname.replace(/^www\./, ""); } catch { return ""; }
  }
  // Same rule as Post::domain_or_subreddit in the terminal app.
  function domainOf(p) {
    if (p.domain) return String(p.domain).toLowerCase();
    const c = p.content || {};
    if (!p.is_self && c.url) { const h = hostOf(c.url); if (h) return h; }
    return "self." + String(p.subreddit || "").toLowerCase();
  }
  function permalink(p) {
    const link = p.permalink || "";
    if (!link) return `https://www.reddit.com/comments/${encodeURIComponent(p.id)}`;
    return link.startsWith("http") ? link : "https://www.reddit.com" + link;
  }
  function commentPermalink(post, comment) {
    return permalink(post).replace(/\/?$/, "/") + encodeURIComponent(comment.id || comment) + "/";
  }
  // The image URLs of a post, for the viewer and `I`.
  function images(p) {
    const c = (p && p.content) || {};
    if (c.kind === "image" && c.url) return [{ url: c.url, caption: "" }];
    if (c.kind === "gallery" && c.items) return c.items.filter((i) => i && i.url).map((i) => ({ url: i.url, caption: i.caption || "" }));
    if ((c.kind === "video" || c.kind === "link") && (c.thumbnail || p.thumbnail)) return [{ url: c.thumbnail || p.thumbnail, caption: "" }];
    return [];
  }
  // The outbound link for `o`: the linked page, else the Reddit permalink.
  function outboundUrl(p) {
    const c = (p && p.content) || {};
    if ((c.kind === "link" || c.kind === "video" || c.kind === "image") && /^https?:\/\//.test(c.url || "")) return c.url;
    return permalink(p);
  }

  // ---- local library ---------------------------------------------------------
  // Everything is per browser, in localStorage under `rt.*`, like the terminal
  // app's library.toml. It works on the public instance with no account.
  const LIMITS = { bookmarks: 500, read: 4000, readComments: 8000 };
  const EMPTY_FILTERS = () => ({ keywords: [], subreddits: [], authors: [], domains: [], hide_read: false });
  const normSub = (s) => {
    const m = String(s || "").trim().replace(/^https?:\/\/(www\.|old\.)?reddit\.com/i, "").replace(/^\/?r\//i, "").replace(/\/.*$/, "");
    return /^[A-Za-z0-9_]{2,21}$/.test(m) ? m : null;
  };
  const pushUnique = (list, value) => { if (!list.some((x) => x.toLowerCase() === value.toLowerCase())) list.push(value); };
  // A post trimmed to what a card and the post view need.
  const slimPost = (p) => {
    const { id, subreddit, author, title, body, created_utc, score, num_comments, permalink: link, content, thumbnail, nsfw, spoiler, flair, domain, is_self, stickied } = p;
    return { id, subreddit, author, title, body: String(body || "").slice(0, 4000), created_utc, score, num_comments, permalink: link, content, thumbnail, nsfw, spoiler, flair, domain, is_self, stickied };
  };

  function createLibrary(storage) {
    const read = (k, d) => { try { const v = storage.getItem("rt." + k); return v === null || v === undefined ? d : JSON.parse(v); } catch { return d; } };
    const write = (k, v) => { try { storage.setItem("rt." + k, JSON.stringify(v)); return true; } catch { return false; } };
    let cache = {};
    const get = (k, d) => (k in cache ? cache[k] : (cache[k] = read(k, d())));
    const put = (k, v) => { cache[k] = v; write(k, v); };
    const idSet = (k) => {
      const list = get(k, () => []);
      if (!cache[k + "$set"] || cache[k + "$set"].list !== list) cache[k + "$set"] = { list, set: new Set(list) };
      return cache[k + "$set"].set;
    };
    const addId = (k, id, max) => {
      if (idSet(k).has(id)) return false;
      const list = get(k, () => []).concat(id);
      put(k, list.length > max ? list.slice(list.length - max) : list);
      return true;
    };
    const removeId = (k, id) => {
      if (!idSet(k).has(id)) return false;
      put(k, get(k, () => []).filter((x) => x !== id));
      return true;
    };
    const undo = [];
    const lib = {
      reload() { cache = {}; },
      // bookmarks, newest first
      bookmarks: () => get("bookmarks", () => []),
      isBookmarked: (id) => lib.bookmarks().some((s) => s.post.id === id),
      toggleBookmark(post, now = Date.now()) {
        const list = lib.bookmarks();
        if (list.some((s) => s.post.id === post.id)) { put("bookmarks", list.filter((s) => s.post.id !== post.id)); return false; }
        put("bookmarks", [{ post: slimPost(post), saved_at: Math.floor(now / 1000) }, ...list].slice(0, LIMITS.bookmarks));
        return true;
      },
      removeBookmark(id) {
        const list = lib.bookmarks();
        const next = list.filter((s) => s.post.id !== id);
        if (next.length === list.length) return false;
        put("bookmarks", next);
        return true;
      },
      // read state
      isRead: (id) => idSet("read").has(id),
      markRead: (id) => addId("read", id, LIMITS.read),
      markUnread: (id) => removeId("read", id),
      toggleRead: (id) => (lib.isRead(id) ? (lib.markUnread(id), false) : (lib.markRead(id), true)),
      isCommentRead: (id) => idSet("readComments").has(id),
      markCommentRead: (id) => addId("readComments", id, LIMITS.readComments),
      clearRead() { put("read", []); put("readComments", []); },
      // favorites
      favorites: () => get("favorites", () => []),
      isFavorite: (name) => lib.favorites().some((f) => f.toLowerCase() === String(name).toLowerCase()),
      toggleFavorite(name) {
        const sub = normSub(name);
        if (!sub) return null;
        const list = lib.favorites();
        if (lib.isFavorite(sub)) { put("favorites", list.filter((f) => f.toLowerCase() !== sub.toLowerCase())); return false; }
        put("favorites", [...list, sub].sort((a, c) => a.toLowerCase().localeCompare(c.toLowerCase())));
        return true;
      },
      // local filters
      filters: () => ({ ...EMPTY_FILTERS(), ...get("filters", EMPTY_FILTERS) }),
      setFilters: (f) => put("filters", f),
      addFilter(raw) {
        const r = addExpression(lib.filters(), raw);
        if (r.ok) lib.setFilters(r.filters);
        return r;
      },
      removeFilter(kind, value) {
        const f = lib.filters();
        const key = { keyword: "keywords", subreddit: "subreddits", author: "authors", domain: "domains" }[kind];
        if (!key) return false;
        const before = f[key].length;
        f[key] = f[key].filter((x) => x.toLowerCase() !== String(value).toLowerCase());
        lib.setFilters(f);
        return f[key].length !== before;
      },
      // A quick mute from M / A / D, undone with u.
      quickMute(kind, value) {
        const prefix = { subreddit: "sub", author: "author", domain: "domain" }[kind];
        const before = lib.filters();
        const r = lib.addFilter(`${prefix}:${value}`);
        if (r.ok) undo.push(before);
        return r;
      },
      undoMute() {
        const prev = undo.pop();
        if (!prev) return false;
        lib.setFilters(prev);
        return true;
      },
      hides(post) {
        const f = lib.filters();
        if (!f.hide_read && !f.keywords.length && !f.subreddits.length && !f.authors.length && !f.domains.length) return false;
        return matchedRule(f, post, lib.isRead(post.id)) !== null;
      },
    };
    return lib;
  }

  function addExpression(filters, raw) {
    const f = { ...EMPTY_FILTERS(), ...JSON.parse(JSON.stringify(filters || {})) };
    raw = String(raw || "").trim();
    if (!raw) return { ok: false, message: "Type a filter such as keyword:ai or sub:politics." };
    const at = raw.indexOf(":");
    const kind = at >= 0 ? raw.slice(0, at).trim().toLowerCase() : "keyword";
    const value = at >= 0 ? raw.slice(at + 1).trim() : raw;
    if (!value) return { ok: false, message: "The filter value is empty." };
    if ([...value].length > 80) return { ok: false, message: "The filter value is too long (max 80 characters)." };
    if (["keyword", "word", "k"].includes(kind)) { pushUnique(f.keywords, value); return { ok: true, filters: f, message: `Blocking posts containing “${value}”.` }; }
    if (["sub", "subreddit", "r"].includes(kind)) {
      const name = normSub(value);
      if (!name) return { ok: false, message: "Enter a valid subreddit name." };
      pushUnique(f.subreddits, name);
      return { ok: true, filters: f, message: `Muting r/${name} locally.` };
    }
    if (["author", "user", "u"].includes(kind)) {
      const name = value.replace(/^\/?u\//, "");
      if (!name || /\s/.test(name)) return { ok: false, message: "Enter a valid Reddit username." };
      pushUnique(f.authors, name);
      return { ok: true, filters: f, message: `Muting u/${name} locally.` };
    }
    if (["domain", "d"].includes(kind)) {
      const domain = value.replace(/^https?:\/\//, "").replace(/\/+$/, "").toLowerCase();
      if (!domain.includes(".") || /\s/.test(domain)) return { ok: false, message: "Enter a domain such as example.com." };
      pushUnique(f.domains, domain);
      return { ok: true, filters: f, message: `Muting links to ${domain}.` };
    }
    return { ok: false, message: "Unknown filter kind. Use keyword, sub, author or domain." };
  }

  // Same order and rules as LocalFilters::matched_rule.
  function matchedRule(filters, post, isRead) {
    const f = { ...EMPTY_FILTERS(), ...(filters || {}) };
    if (f.hide_read && isRead) return "read";
    const title = String(post.title || "").toLowerCase();
    const body = String(post.body || "").toLowerCase();
    for (const k of f.keywords) { const n = k.trim().toLowerCase(); if (n && (title.includes(n) || body.includes(n))) return "keyword:" + k; }
    for (const s of f.subreddits) if (s.toLowerCase() === String(post.subreddit || "").trim().toLowerCase()) return "subreddit:" + s;
    for (const a of f.authors) if (a.toLowerCase() === String(post.author || "").trim().toLowerCase()) return "author:" + a;
    const domain = domainOf(post);
    for (const d0 of f.domains) { const d = d0.trim().toLowerCase(); if (d && (domain === d || domain.endsWith("." + d))) return "domain:" + d; }
    return null;
  }
  function filterEntries(filters) {
    const f = { ...EMPTY_FILTERS(), ...(filters || {}) };
    return [
      ...f.keywords.map((value) => ({ kind: "keyword", value })),
      ...f.subreddits.map((value) => ({ kind: "subreddit", value })),
      ...f.authors.map((value) => ({ kind: "author", value })),
      ...f.domains.map((value) => ({ kind: "domain", value })),
    ];
  }

  // ---- comments --------------------------------------------------------------
  function countReplies(c) { return (c.replies || []).reduce((n, x) => n + (x.is_more ? x.more_count || 0 : 1 + countReplies(x)), 0); }
  // Swap a "load more" stub for the comments loaded in its place.
  function replaceMore(roots, moreId, loaded) {
    const i = roots.findIndex((c) => c.id === moreId);
    if (i >= 0) { roots.splice(i, 1, ...loaded); return true; }
    for (const c of roots) if (c.replies && replaceMore(c.replies, moreId, loaded)) return true;
    return false;
  }
  function findComment(roots, id) {
    for (const c of roots) {
      if (c.id === id) return c;
      const hit = c.replies && findComment(c.replies, id);
      if (hit) return hit;
    }
    return null;
  }

  // ---- routes ----------------------------------------------------------------
  function parseRoute(hash) {
    const raw = String(hash || "").replace(/^#/, "") || "/";
    const [path, qs] = raw.split("?");
    const q = new URLSearchParams(qs || "");
    const parts = path.split("/").filter(Boolean);
    if (!parts.length) return { name: "feed", feed: "home", q };
    if (parts[0] === "popular") return { name: "feed", feed: "popular", q };
    if (parts[0] === "r" && parts[1]) return { name: "feed", feed: "sub", sub: decodeURIComponent(parts[1]), q };
    if (parts[0] === "search") return { name: "search", q };
    if (parts[0] === "post" && parts[1]) return { name: "post", id: decodeURIComponent(parts[1]), q };
    if (parts[0] === "saved") return { name: "saved", q };
    if (parts[0] === "groups") return { name: "groups", q };
    if (parts[0] === "accounts") return { name: "accounts", q };
    if (parts[0] === "pair" && !parts[1]) return { name: "pair", q };
    if (parts[0] === "settings") return { name: "settings", q };
    return { name: "feed", feed: "home", q };
  }
  // What the go box does with its text: a subreddit, popular, or a search.
  function goTarget(text, scopeSub = "") {
    const v = String(text || "").trim();
    if (!v) return null;
    const post = v.match(/reddit\.com\/(?:r\/[A-Za-z0-9_]+\/)?comments\/([a-z0-9]{4,12})/i) || v.match(/^(?:https?:\/\/)?redd\.it\/([a-z0-9]{4,12})$/i);
    if (post) return "#/post/" + post[1];
    if (/^\/?(popular|all|r\/popular|r\/all)\/?$/i.test(v)) return "#/popular";
    const m = v.match(/^\/?r\/([A-Za-z0-9_]{2,21})\/?$/i) || v.match(/^(?:https?:\/\/)?(?:www\.|old\.)?reddit\.com\/r\/([A-Za-z0-9_]{2,21})/i);
    if (m) return "#/r/" + m[1];
    return "#/search?q=" + encodeURIComponent(v) + (scopeSub ? "&sub=" + encodeURIComponent(scopeSub) : "");
  }

  root.RTCore = {
    KEYMAP, CONTEXTS, keyName, resolveKey, helpSections,
    THEMES, LIGHT_THEMES, nextTheme, themeLabel,
    esc, fmt, ago, duration, excerpt, inline, markdown,
    hostOf, domainOf, permalink, commentPermalink, images, outboundUrl,
    createLibrary, addExpression, matchedRule, filterEntries, normSub, slimPost, LIMITS,
    countReplies, replaceMore, findComment,
    parseRoute, goTarget,
  };
})(typeof window !== "undefined" ? window : globalThis);
