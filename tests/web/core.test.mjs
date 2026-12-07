// Web app core: key map, markdown, local library, filters, comments, routes.
// Run: node --test tests/web
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const root = new URL("../../", import.meta.url);
const asset = (name) => readFileSync(fileURLToPath(new URL("src/server/assets/" + name, root)), "utf8");

// Load core.js the way a browser does: a plain script on the global object.
const sandbox = { URL, URLSearchParams };
sandbox.globalThis = sandbox;
vm.runInNewContext(asset("core.js"), sandbox);
const { RTCore } = sandbox;
const plain = (v) => JSON.parse(JSON.stringify(v));

function memoryStorage() {
  const m = new Map();
  return { getItem: (k) => (m.has(k) ? m.get(k) : null), setItem: (k, v) => m.set(k, String(v)), map: m };
}
const ev = (key, mods = {}) => ({ key, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...mods });

// ---- keys -------------------------------------------------------------------

test("key names follow the terminal app's notation", () => {
  assert.equal(RTCore.keyName(ev("j")), "j");
  assert.equal(RTCore.keyName(ev("J", { shiftKey: true })), "J");
  assert.equal(RTCore.keyName(ev("?", { shiftKey: true })), "?");
  assert.equal(RTCore.keyName(ev("p", { ctrlKey: true })), "Ctrl+p");
  assert.equal(RTCore.keyName(ev("P", { metaKey: true, shiftKey: true })), "Ctrl+p");
  assert.equal(RTCore.keyName(ev("ArrowLeft", { shiftKey: true })), "Shift+ArrowLeft");
  assert.equal(RTCore.keyName(ev("Esc")), "Escape");
  assert.equal(RTCore.keyName(ev("x", { altKey: true })), "");
});

test("the TUI feed and post keys resolve to actions", () => {
  const feed = { j: "next", k: "prev", Enter: "open", s: "sortMenu", t: "rangeMenu", g: "goSub", "/": "search", r: "refresh", R: "retryMore", o: "openLink", v: "viewer", x: "reveal", f: "favorite", b: "bookmark", B: "bookmarks", m: "toggleRead", y: "copyLink", i: "info", I: "copyImage", M: "muteSub", A: "muteAuthor", D: "muteDomain", u: "undoMute", Y: "openReddit", G: "openSubReddit", h: "sidebar", "?": "help", T: "theme", S: "settings", ":": "palette", "Ctrl+p": "palette", Escape: "back" };
  for (const [key, action] of Object.entries(feed)) assert.equal(RTCore.resolveKey("feed", key), action, `feed ${key}`);
  const post = { j: "next", k: "prev", c: "toggle", Enter: "toggle", "[": "prevRoot", "]": "nextRoot", p: "parent", z: "collapseAll", O: "opOnly", n: "nextUnread", s: "sortMenu", r: "refresh", Escape: "back", "?": "help" };
  for (const [key, action] of Object.entries(post)) assert.equal(RTCore.resolveKey("post", key), action, `post ${key}`);
  assert.equal(RTCore.resolveKey("viewer", "ArrowRight"), "nextImage");
  assert.equal(RTCore.resolveKey("viewer", "l"), "nextImage");
  assert.equal(RTCore.resolveKey("viewer", "?"), null, "the viewer does not open help underneath itself");
  assert.equal(RTCore.resolveKey("saved", "d"), "removeBookmark");
  assert.equal(RTCore.resolveKey("saved", "j"), "next");
  assert.equal(RTCore.resolveKey("feed", "q"), null);
});

test("no key is bound twice in one context", () => {
  for (const [context, ids] of Object.entries(RTCore.CONTEXTS)) {
    const seen = new Map();
    for (const id of ids) {
      for (const entry of RTCore.KEYMAP.find((s) => s.id === id).entries) {
        for (const [key, action] of entry.binds) {
          // The same key may repeat across a context's sections only with the same action.
          if (seen.has(key)) assert.equal(seen.get(key), action, `${context}: ${key} is bound to ${seen.get(key)} and ${action}`);
          else seen.set(key, action);
        }
      }
    }
  }
});

test("every bound action is handled by app.js", () => {
  const app = asset("app.js");
  for (const section of RTCore.KEYMAP) {
    for (const entry of section.entries) {
      for (const [key, action] of entry.binds) {
        // Menus compare the resolved action by name; screens look it up in a table.
        const handled = ["menu", "palette"].includes(section.id)
          ? new RegExp(`"${action}"`)
          : new RegExp(`\\n\\s+${action}: \\(`);
        assert.match(app, handled, `${section.id}: no handler for ${key} (${action})`);
      }
    }
  }
});

test("help lists the current screen first and filters", () => {
  const post = RTCore.helpSections("post");
  assert.equal(post[0].id, "post");
  assert.equal(post[1].id, "global");
  assert.equal(post.length, RTCore.KEYMAP.length);
  const found = RTCore.helpSections("feed", "bookmark");
  assert.ok(found.length >= 2);
  assert.ok(found.every((s) => s.entries.every((e) => /bookmark/i.test(e.keys + e.desc))));
  assert.equal(RTCore.helpSections("feed", "zzz-nothing").length, 0);
});

// ---- themes -----------------------------------------------------------------

test("themes cycle in the terminal app's order and every theme has CSS", () => {
  assert.equal(RTCore.THEMES.length, 14);
  assert.equal(RTCore.nextTheme("hq"), "dark");
  assert.equal(RTCore.nextTheme("matrix"), "hq");
  assert.equal(RTCore.nextTheme("system"), "hq");
  const css = asset("style.css");
  for (const [id] of RTCore.THEMES) assert.ok(css.includes(`:root[data-theme="${id}"]`), `style.css has no ${id} theme`);
});

// ---- markdown ---------------------------------------------------------------

test("markdown escapes HTML and keeps a safe subset", () => {
  const html = RTCore.markdown("<script>x</script> **bold** *em* ~~del~~ `a<b`");
  assert.ok(!html.includes("<script>"));
  assert.ok(html.includes("&lt;script&gt;"));
  assert.ok(html.includes("<strong>bold</strong>"));
  assert.ok(html.includes("<em>em</em>"));
  assert.ok(html.includes("<del>del</del>"));
  assert.ok(html.includes("<code>a&lt;b</code>"));
});

test("markdown links: safe schemes only, r/ links stay in the app", () => {
  assert.ok(!RTCore.markdown("[x](javascript:alert(1))").includes("href"));
  assert.ok(RTCore.markdown("[docs](https://example.com/a_b_c)").includes('href="https://example.com/a_b_c"'));
  assert.ok(RTCore.markdown("see r/rust please").includes('href="#/r/rust"'));
  assert.ok(RTCore.markdown("[sub](/r/linux)").includes('href="#/r/linux"'));
  const auto = RTCore.markdown("go to https://example.com/x_y_z_w, then");
  assert.ok(auto.includes('href="https://example.com/x_y_z_w"'), auto);
  assert.ok(!auto.includes("<em>"), "emphasis must not reach inside a URL");
});

test("markdown blocks: headings, lists, quotes, code, tables, rules, spoilers", () => {
  const html = RTCore.markdown([
    "# Title", "", "- one", "- two", "", "1. first", "", "> quoted **text**", "",
    "```", "let x = 1 < 2;", "```", "", "| a | b |", "|:--|--:|", "| 1 | 2 |", "", "---", "", ">!secret!< and x^2",
  ].join("\n"));
  assert.ok(html.includes("<h3>Title</h3>"));
  assert.ok(html.includes("<ul><li>one</li><li>two</li></ul>"));
  assert.ok(html.includes("<ol><li>first</li></ol>"));
  assert.ok(html.includes("<blockquote><p>quoted <strong>text</strong></p></blockquote>"));
  assert.ok(html.includes("<pre><code>let x = 1 &lt; 2;</code></pre>"));
  assert.ok(html.includes("<table>") && html.includes('<td style="text-align:right">2</td>'));
  assert.ok(html.includes("<hr>"));
  assert.ok(html.includes('<span class="spoiler" tabindex="0">secret</span>'));
  assert.ok(html.includes("x<sup>2</sup>"));
});

test("excerpt strips markdown for cards", () => {
  assert.equal(RTCore.excerpt("# Hi\n\n**bold** [link](https://x.y) `code`"), "Hi bold link code");
  const long = RTCore.excerpt("word ".repeat(100), 40);
  assert.ok(long.length <= 41 && long.endsWith("…"));
});

// ---- posts ------------------------------------------------------------------

test("domains, permalinks and images", () => {
  const link = { id: "a1", subreddit: "rust", is_self: false, content: { kind: "link", url: "https://www.example.com/x" }, permalink: "/r/rust/comments/a1/t/" };
  assert.equal(RTCore.domainOf(link), "example.com");
  assert.equal(RTCore.domainOf({ subreddit: "Rust", is_self: true, content: { kind: "text" } }), "self.rust");
  assert.equal(RTCore.permalink(link), "https://www.reddit.com/r/rust/comments/a1/t/");
  assert.equal(RTCore.commentPermalink(link, { id: "c9" }), "https://www.reddit.com/r/rust/comments/a1/t/c9/");
  assert.equal(RTCore.outboundUrl(link), "https://www.example.com/x");
  assert.equal(RTCore.outboundUrl({ ...link, content: { kind: "text" } }), "https://www.reddit.com/r/rust/comments/a1/t/");
  assert.deepEqual(plain(RTCore.images({ content: { kind: "gallery", items: [{ url: "u1" }, { url: "u2", caption: "c" }] } })), [{ url: "u1", caption: "" }, { url: "u2", caption: "c" }]);
  assert.equal(RTCore.images({ content: { kind: "text" } }).length, 0);
  assert.equal(RTCore.duration(930), "15:30");
  assert.equal(RTCore.duration(3725), "1:02:05");
});

// ---- library ----------------------------------------------------------------

test("bookmarks, read state and favorites persist in storage", () => {
  const storage = memoryStorage();
  const lib = RTCore.createLibrary(storage);
  const post = { id: "p1", subreddit: "rust", author: "a", title: "T", body: "b", score: 1 };
  assert.equal(lib.toggleBookmark(post, 1000_000), true);
  assert.equal(lib.isBookmarked("p1"), true);
  assert.equal(lib.toggleRead("p1"), true);
  assert.equal(lib.isRead("p1"), true);
  assert.equal(lib.toggleFavorite("r/Rust"), true);
  assert.equal(lib.toggleFavorite("not a sub!"), null);
  // A second library on the same storage (another tab) sees the same state.
  const again = RTCore.createLibrary(storage);
  assert.equal(again.isBookmarked("p1"), true);
  assert.equal(again.bookmarks()[0].saved_at, 1000);
  assert.equal(again.isRead("p1"), true);
  assert.deepEqual(plain(again.favorites()), ["Rust"]);
  assert.equal(again.isFavorite("rust"), true);
  assert.equal(again.toggleBookmark(post), false);
  assert.equal(again.toggleRead("p1"), false);
  assert.equal(again.toggleFavorite("rust"), false);
  assert.equal(again.removeBookmark("nope"), false);
});

test("read lists are capped, oldest first out", () => {
  const lib = RTCore.createLibrary(memoryStorage());
  for (let i = 0; i < RTCore.LIMITS.read + 5; i++) lib.markRead("p" + i);
  assert.equal(lib.isRead("p0"), false);
  assert.equal(lib.isRead("p" + (RTCore.LIMITS.read + 4)), true);
  assert.equal(lib.markRead("p" + (RTCore.LIMITS.read + 4)), false, "already read");
});

test("broken storage never throws", () => {
  const lib = RTCore.createLibrary({ getItem: () => "{not json", setItem: () => { throw new Error("quota"); } });
  assert.deepEqual(plain(lib.bookmarks()), []);
  assert.equal(lib.markRead("x"), true);
  assert.equal(lib.isRead("x"), true);
});

// ---- filters (same rules as LocalFilters in src/library.rs) ---------------------

test("filter expressions match the terminal app", () => {
  const lib = RTCore.createLibrary(memoryStorage());
  assert.equal(lib.addFilter("").ok, false);
  assert.equal(lib.addFilter("sub:").message, "The filter value is empty.");
  assert.match(lib.addFilter("crypto").message, /Blocking posts containing/);
  assert.equal(lib.addFilter("sub:r/Politics").message, "Muting r/Politics locally.");
  assert.equal(lib.addFilter("u:u/spammer").message, "Muting u/spammer locally.");
  assert.equal(lib.addFilter("domain:https://Example.com/").message, "Muting links to example.com.");
  assert.equal(lib.addFilter("domain:nodot").ok, false);
  assert.equal(lib.addFilter("color:red").ok, false);
  assert.equal(lib.addFilter("k:" + "x".repeat(81)).ok, false);
  lib.addFilter("CRYPTO");
  assert.equal(lib.filters().keywords.length, 1, "duplicates are ignored, case-insensitively");
  const hidden = (p, read = false) => RTCore.matchedRule(lib.filters(), p, read);
  assert.equal(hidden({ title: "Crypto news", subreddit: "x", author: "y" }), "keyword:crypto");
  assert.equal(hidden({ title: "t", subreddit: "politics", author: "y" }), "subreddit:Politics");
  assert.equal(hidden({ title: "t", subreddit: "x", author: "SPAMMER" }), "author:spammer");
  assert.equal(hidden({ title: "t", subreddit: "x", author: "y", content: { kind: "link", url: "https://news.example.com/a" } }), "domain:example.com");
  assert.equal(hidden({ title: "t", subreddit: "x", author: "y" }), null);
  assert.deepEqual(plain(RTCore.filterEntries(lib.filters()).map((e) => e.kind)), ["keyword", "subreddit", "author", "domain"]);
  assert.equal(lib.removeFilter("subreddit", "POLITICS"), true);
  assert.equal(hidden({ title: "t", subreddit: "politics", author: "y" }), null);
});

test("hide read, quick mutes and undo", () => {
  const lib = RTCore.createLibrary(memoryStorage());
  const post = { id: "p", title: "t", subreddit: "pics", author: "a" };
  lib.markRead("p");
  assert.equal(lib.hides(post), false);
  lib.setFilters({ ...lib.filters(), hide_read: true });
  assert.equal(lib.hides(post), true);
  lib.setFilters({ ...lib.filters(), hide_read: false });
  assert.equal(lib.quickMute("subreddit", "pics").ok, true);
  assert.equal(lib.hides(post), true);
  assert.equal(lib.undoMute(), true);
  assert.equal(lib.hides(post), false);
  assert.equal(lib.undoMute(), false);
});

// ---- comments -----------------------------------------------------------------

test("load more replaces the stub in place; counts include stubs", () => {
  const roots = [
    { id: "a", replies: [{ id: "b", replies: [] }, { id: "m1", is_more: true, more_count: 3, more_children: ["c", "d", "e"] }] },
    { id: "m0", is_more: true, more_count: 2, more_children: ["f", "g"] },
  ];
  assert.equal(RTCore.countReplies(roots[0]), 4);
  assert.equal(RTCore.replaceMore(roots, "m1", [{ id: "c", replies: [{ id: "d", replies: [] }] }]), true);
  assert.deepEqual(roots[0].replies.map((c) => c.id), ["b", "c"]);
  assert.equal(RTCore.replaceMore(roots, "m0", [{ id: "f", replies: [] }, { id: "g", replies: [] }]), true);
  assert.deepEqual(roots.map((c) => c.id), ["a", "f", "g"]);
  assert.equal(RTCore.replaceMore(roots, "missing", []), false);
  assert.equal(RTCore.findComment(roots, "d").id, "d");
});

// ---- routes -------------------------------------------------------------------

test("deep links parse, and the go box understands subreddits, posts and searches", () => {
  assert.equal(RTCore.parseRoute("#/r/rust?sort=top&t=week").sub, "rust");
  assert.equal(RTCore.parseRoute("#/r/rust?sort=top&t=week").q.get("t"), "week");
  assert.equal(RTCore.parseRoute("#/post/abc123").id, "abc123");
  assert.equal(RTCore.parseRoute("#/saved").name, "saved");
  assert.equal(RTCore.parseRoute("#/pair?code=WDJB-MJHT").name, "pair");
  assert.equal(RTCore.parseRoute("#/pair?code=WDJB-MJHT").q.get("code"), "WDJB-MJHT");
  assert.equal(RTCore.parseRoute("").feed, "home");
  assert.equal(RTCore.parseRoute("#/nonsense").feed, "home");
  assert.equal(RTCore.goTarget("r/rust"), "#/r/rust");
  assert.equal(RTCore.goTarget("https://old.reddit.com/r/linux/"), "#/r/linux");
  assert.equal(RTCore.goTarget("popular"), "#/popular");
  assert.equal(RTCore.goTarget("https://www.reddit.com/r/rust/comments/1abcd2/some_title/"), "#/post/1abcd2");
  assert.equal(RTCore.goTarget("async closures", "rust"), "#/search?q=async%20closures&sub=rust");
  assert.equal(RTCore.goTarget("  "), null);
});
