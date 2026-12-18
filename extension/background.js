// The extension's one connection to tubekeep. Requests go to the server with the browser's own cookies
// (`credentials: "include"`, host permission for the server's address), so whatever signs the user in to the
// web UI (Authelia in front, or tubekeep's own login) signs in the extension too: no token, no proxy bypass.
// An optional API token is sent as well, for servers that are reached without a cookie (docs/EXTENSION.md).
//
// When a send meets a sign-in (a redirect to the proxy's portal, or 401), the send is parked, a tab opens on the
// server, and once that tab is back on tubekeep and signed in, the parked sends go out.
import { addOutcome, judge, videoId, YOUTUBE_LINKS } from "./lib.js";

const ext = globalThis.browser ?? globalThis.chrome;

async function settings() {
  return ext.storage.local.get({ server: "", token: "", pageButton: true });
}

/** One API call: `{kind: "ok", json} | {kind: "signin"} | {kind: "error", text} | {kind: "setup", text}`. */
export async function call(method, path, body) {
  const { server, token } = await settings();
  if (!server) return { kind: "setup", text: "Set your tubekeep's address in the extension's options first." };
  if (!(await ext.permissions.contains({ origins: [`${new URL(server).origin}/*`] }))) {
    return { kind: "setup", text: "The extension may not reach your tubekeep yet: allow it in the options." };
  }
  const headers = { accept: "application/json" };
  if (token) headers.authorization = `Bearer ${token}`;
  if (body !== undefined) headers["content-type"] = "application/json";
  let r;
  try {
    r = await fetch(`${server}/api/v1${path}`, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      credentials: "include",
      redirect: "manual",
      cache: "no-store",
    });
  } catch {
    return { kind: "error", text: `${new URL(server).host} cannot be reached` };
  }
  const isJson = (r.headers.get("content-type") || "").includes("json");
  let json = null;
  if (isJson) json = await r.json().catch(() => null);
  return judge({ type: r.type, status: r.status, json, isJson });
}

/** Sends one link. `from` says where the answer goes when it comes after a sign-in. */
async function add(target, keep, from) {
  // "watch-later" also puts it on the user's Watch later list; everything is kept.
  const r = await call("POST", "/queue", { targets: [target], later: keep === "watch-later" });
  if (r.kind === "ok") return addOutcome(r.json, keep);
  if (r.kind === "signin") {
    await park({ target, keep, from });
    return { kind: "signin", text: "Sign in to tubekeep in the new tab; the video is sent right after." };
  }
  return r;
}

// ── sign-in: park, open a tab, send when it is back ──
// "Back" is seen two ways: the sign-in tab loads a tubekeep page again (a proxy's portal redirects back), or a
// poll of /me succeeds (tubekeep's own sign-in form does not reload the page). The poll stops after 10 minutes.

async function park(send) {
  const { parked = [], signinTab } = await ext.storage.session.get(["parked", "signinTab"]);
  if (!parked.some((p) => p.target === send.target)) parked.push(send);
  let tab = signinTab;
  if (tab !== undefined) tab = await ext.tabs.get(tab).catch(() => undefined);
  if (!tab) {
    const { server } = await settings();
    tab = await ext.tabs.create({ url: `${server}/` });
  } else {
    await ext.tabs.update(tab.id, { active: true });
  }
  await ext.storage.session.set({ parked, signinTab: tab.id, parkedAt: Date.now() });
  poll();
}

let polling = false;
async function poll() {
  if (polling) return;
  polling = true;
  try {
    for (;;) {
      await new Promise((r) => setTimeout(r, 2500));
      const { parked = [], parkedAt = 0 } = await ext.storage.session.get(["parked", "parkedAt"]); // also keeps the worker awake
      if (!parked.length || Date.now() - parkedAt > 10 * 60_000) return;
      if (await flush()) return;
    }
  } finally {
    polling = false;
  }
}

/** Sends what was parked, if tubekeep now knows who we are. True when done. */
let flushing = false;
async function flush() {
  if (flushing) return false;
  flushing = true;
  try {
    const { parked = [] } = await ext.storage.session.get("parked");
    if (!parked.length) return true;
    if ((await call("GET", "/me")).kind !== "ok") return false;
    await ext.storage.session.remove(["parked", "signinTab", "parkedAt"]);
    for (const p of parked) tell(p.from, await add(p.target, p.keep, p.from), p.target);
    return true;
  } finally {
    flushing = false;
  }
}

ext.tabs.onUpdated.addListener(async (tabId, change, tab) => {
  if (change.status !== "complete") return;
  const { signinTab } = await ext.storage.session.get("signinTab");
  const { server } = await settings();
  if (tabId === signinTab && tab.url?.startsWith(server)) flush(); // else: still on the proxy's portal
});

// ── where answers go ──

const BADGE = { queued: ["✓", "#2e7d32"], kept: ["✓", "#2e7d32"], signin: ["…", "#4864dd"], error: ["!", "#c62828"], setup: ["!", "#c62828"] };

function tell(from, r, target) {
  const [text, color] = BADGE[r.kind] ?? ["", "#000"];
  ext.action.setBadgeBackgroundColor({ color });
  ext.action.setBadgeText({ text });
  setTimeout(() => ext.action.setBadgeText({ text: "" }), 5000);
  if (from?.tabId !== undefined) ext.tabs.sendMessage(from.tabId, { op: "result", result: r }).catch(() => {});
  if (from?.notify && r.kind !== "signin") {
    ext.notifications.create({ type: "basic", iconUrl: "icons/icon-128.png", title: "tubekeep", message: `${r.text}\n${target}` });
  }
}

// ── the context menu: any YouTube link, and the page of a video ──

const PAGES = ["https://www.youtube.com/watch*", "https://www.youtube.com/shorts/*", "https://m.youtube.com/watch*", "https://m.youtube.com/shorts/*"];

// Made at install and again at each browser start: a browser that does not keep an extension's menu across
// restarts (Firefox with an event page) would otherwise lose it.
function makeMenus() {
  ext.contextMenus.removeAll(() => {
    ext.contextMenus.create({ id: "link", title: "Add to tubekeep", contexts: ["link"], targetUrlPatterns: YOUTUBE_LINKS });
    ext.contextMenus.create({ id: "page", title: "Add to tubekeep", contexts: ["page", "video"], documentUrlPatterns: PAGES });
    for (const parentId of ["link", "page"]) {
      ext.contextMenus.create({ id: `${parentId}:watch-later`, parentId, title: "Add to my Watch later", contexts: ["all"] });
      ext.contextMenus.create({ id: `${parentId}:archive`, parentId, title: "Just add", contexts: ["all"] });
    }
  });
}
ext.runtime.onInstalled.addListener(makeMenus);
ext.runtime.onStartup.addListener(makeMenus);

ext.contextMenus.onClicked.addListener(async (info, tab) => {
  const [where, keep] = String(info.menuItemId).split(":");
  if (!keep) return;
  const target = where === "link" ? info.linkUrl : info.pageUrl;
  const from = { notify: true, tabId: videoId(tab?.url) ? tab.id : undefined };
  tell(from, await add(target, keep, from), target);
});

// ── messages from the page button and the popup ──

ext.runtime.onMessage.addListener((m, sender, reply) => {
  (async () => {
    if (m.op === "add") {
      const from = sender.tab ? { tabId: sender.tab.id } : { notify: true };
      const r = await add(m.target, m.keep, from);
      if (r.kind !== "signin") tell({}, r, m.target); // the badge; the caller shows the text itself
      return r;
    }
    if (m.op === "get") return call("GET", m.path);
    if (m.op === "signin") {
      const { server } = await settings();
      await ext.tabs.create({ url: `${server}/` });
      return { kind: "ok" };
    }
    if (m.op === "settings") return settings();
    return { kind: "error", text: `unknown request ${m.op}` };
  })().then(reply, (e) => reply({ kind: "error", text: String(e?.message || e) }));
  return true; // the answer comes later
});
