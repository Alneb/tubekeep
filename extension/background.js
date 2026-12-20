// The extension's one connection to tubekeep. Requests go to the server with the browser's own cookies
// (`credentials: "include"`, host permission for the server's address), so whatever signs the user in to the
// web UI (Authelia in front, or tubekeep's own login) signs in the extension too: no token, no proxy bypass.
// An optional API token is sent as well, for servers that are reached without a cookie (docs/EXTENSION.md).
//
// When a send meets a sign-in (a redirect to the proxy's portal, or 401), the send is parked, a tab opens on the
// server, and once that tab is back on tubekeep and signed in, the parked sends go out.
import { addOutcome, cookiesFile, handleKey, judge, loadSettings, signedIn, signIn, videoId, YOUTUBE_LINKS, YOUTUBE_ORIGINS } from "./lib.js";

const ext = globalThis.browser ?? globalThis.chrome;

async function settings() {
  return loadSettings(ext.storage.local);
}

const TIMEOUT_MS = 20_000;

/** One API call: `{kind: "ok", json} | {kind: "signin"} | {kind: "error", text} | {kind: "setup", text}`. */
export async function call(method, path, body, { timeout = TIMEOUT_MS, text } = {}) {
  const s = await settings();
  const { server } = s;
  if (!server) return { kind: "setup", text: "Set your tubekeep's address in the extension's options first." };
  if (!(await ext.permissions.contains({ origins: [`${new URL(server).origin}/*`] }))) {
    return { kind: "setup", text: "The extension may not reach your tubekeep yet: allow it in the options." };
  }
  const headers = { accept: "application/json", ...signIn(s) };
  if (body !== undefined) headers["content-type"] = "application/json";
  if (text !== undefined) headers["content-type"] = "text/plain";
  let r;
  try {
    r = await fetch(`${server}/api/v1${path}`, {
      method,
      headers,
      body: text !== undefined ? text : body === undefined ? undefined : JSON.stringify(body),
      credentials: "include",
      redirect: "manual",
      cache: "no-store",
      // A busy server (its disk shared with a media scan) must not leave a button spinning for good.
      signal: AbortSignal.timeout(timeout),
    });
  } catch (e) {
    const host = new URL(server).host;
    return { kind: "error", text: e?.name === "TimeoutError" ? `${host} is slow to answer; try again in a moment` : `${host} cannot be reached` };
  }
  const isJson = (r.headers.get("content-type") || "").includes("json");
  let json = null;
  if (isJson) json = await r.json().catch(() => null);
  return { ...judge({ type: r.type, status: r.status, json, isJson }), status: r.status };
}

// ── what the YouTube page's buttons show: is this video kept, is this channel subscribed ──

// The subscriptions, the channels' handles and the queue, kept a minute: a page full of thumbnails asks often.
let known = null;
// One load at a time: a page of thumbnails asks for it all at once, and each answer serves them all.
let loading = null;
function library(fresh) {
  if (!fresh && known && Date.now() - known.at < 60_000) return Promise.resolve(known);
  if (!fresh && loading) return loading;
  const p = loadLibrary().finally(() => loading === p && (loading = null));
  return (loading = p);
}
async function loadLibrary() {
  const subs = await call("GET", "/subscriptions");
  if (subs.kind !== "ok") return subs;
  const handles = new Map();
  for (let n = 1, seen = 0; ; n++) {
    const p = await call("GET", `/channels?page=${n}&size=200`);
    if (p.kind !== "ok") return p;
    for (const c of p.json.items) if (c.handle) handles.set(handleKey(c.handle), c.id);
    seen += p.json.items.length;
    if (!p.json.items.length || seen >= p.json.total) break;
  }
  const queue = await call("GET", "/queue");
  known = {
    kind: "ok",
    at: Date.now(),
    subs: new Map(subs.json.subscriptions.map((x) => [x.id, x.active])), // id -> active (false = paused)
    handles,
    queued: new Set(queue.kind === "ok" ? queue.json.map((q) => q.id) : []),
  };
  return known;
}

/** `{kind: "ok", state: "kept" | "queued" | "absent", url?, later?}` for one video id (`later`: on the user's
 *  Watch later list, known for a kept video). */
async function videoState(id) {
  if (!/^[\w-]{11}$/.test(id)) return { kind: "error", text: "not a video id" };
  const r = await call("GET", `/videos/${id}`);
  const { server } = await settings();
  if (r.kind === "ok") return { kind: "ok", state: "kept", url: `${server}/watch/${id}`, later: !!r.json?.later };
  if (r.status !== 404) return r;
  const lib = await library();
  if (lib.kind !== "ok") return lib;
  return { kind: "ok", state: lib.queued.has(id) ? "queued" : "absent" };
}

/** `{kind: "ok", state: "active" | "paused" | "none", id?}` for a channel (its UC id or @handle) or a playlist
 *  (its list id). A paused subscription is what "Download all" leaves: everything once, nothing new. */
async function followState({ id, handle }, fresh) {
  const lib = await library(fresh);
  if (lib.kind !== "ok") return lib;
  const sid = id || (handle && lib.handles.get(handleKey(handle))) || null;
  const active = sid ? lib.subs.get(sid) : undefined;
  return { kind: "ok", state: active === undefined ? "none" : active ? "active" : "paused", id: sid };
}

/** Subscribes (`all`: false), or downloads everything it has once (`all`: true, a paused subscription without
 *  size limits, scanned now). An existing subscription is changed, never doubled. */
async function follow({ target, all }) {
  known = null;
  // The server does the rest: a new subscription follows what comes out next; `all` takes everything once
  // (a new one made so stays paused: it downloads, it does not follow).
  const r = await call("POST", "/subscriptions", { target, all: !!all });
  if (r.kind !== "ok") return r;
  const sub = r.json.subscription;
  if (!all && !sub.active) {
    const p = await call("PATCH", `/subscriptions/${encodeURIComponent(sub.id)}`, { active: true });
    if (p.kind !== "ok") return p;
  }
  const refused = r.json.scan_refused ? ` (the scan did not start: ${r.json.scan_refused})` : "";
  const text = all
    ? `Downloading all of ${sub.name}: tubekeep is listing it now${sub.active ? "; it stays subscribed" : ""}.${refused}`
    : `Subscribed to ${sub.name}: its new videos will be downloaded. Older ones: "Download all".${refused}`;
  return { kind: "ok", id: sub.id, state: sub.active || !all ? "active" : "paused", text };
}

/** A picture from the server (a queue cover) as a data: URL, signed in like any call: an <img> in the popup could
 *  not carry a token header. Null when there is none. */
async function picture(path) {
  const s = await settings();
  if (!s.server || !/^\/(cover|thumb)\/[\w-]{11}(\?w=\d+)?$/.test(path)) return null;
  try {
    const r = await fetch(`${s.server}${path}`, { headers: signIn(s), credentials: "include", redirect: "manual" });
    if (!r.ok || !(r.headers.get("content-type") || "").startsWith("image/")) return null;
    const bytes = new Uint8Array(await r.arrayBuffer());
    let bin = "";
    for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return `data:${r.headers.get("content-type")};base64,${btoa(bin)}`;
  } catch {
    return null;
  }
}

/** Sends one link. `from` says where the answer goes when it comes after a sign-in. */
async function add(target, keep, from) {
  // "watch-later" also puts it on the user's Watch later list; everything is kept.
  const r = await call("POST", "/queue", { targets: [target], later: keep === "watch-later" });
  if (r.kind === "ok") {
    const out = addOutcome(r.json, keep);
    // The queue as last loaded is a minute old: what was just queued must show as queued at once, not as absent.
    const id = videoId(target);
    if (known && id && out.kind !== "error") known.queued.add(id);
    return out;
  }
  if (r.kind === "signin") {
    // A token was refused: opening a sign-in tab would not help; say so.
    if ((await settings()).auth !== "session") return { kind: "error", text: "The token was refused: check it in the options." };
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

// ── lending the YouTube session: PO tokens and cookies (docs/EXTENSION.md) ──
// YouTube binds most PO tokens to one session or one video, so they are minted when yt-dlp needs one: the server
// holds yt-dlp's request, this loop picks it up (a long poll), and YouTube's own code on a youtube.com page mints
// it (its WebPoClient, the way yt-dlp-getpot-wpc does). No youtube.com tab open: one is opened in the background
// and closed after POT_TAB_IDLE without work.

const POT_TAB_IDLE = 10 * 60_000;
let potRunning = false;
let potStatus = { state: "off" };

async function youtubeAllowed() {
  return ext.permissions.contains({ origins: YOUTUBE_ORIGINS });
}

async function potLoop() {
  if (potRunning) return;
  potRunning = true;
  try {
    for (;;) {
      const s = await settings();
      if (!s.potMint || !s.server) return (potStatus = { state: "off" });
      if (!(await youtubeAllowed())) return (potStatus = { state: "error", text: "youtube.com is not allowed: turn the option off and on again in the options." });
      const r = await call("GET", "/pot/next", undefined, { timeout: 40_000 });
      if (r.kind === "ok" && r.status === 200 && r.json?.id) {
        const answer = await mintFor(r.json);
        await call("POST", `/pot/${r.json.id}`, answer);
        potStatus = answer.po_token ? { state: "ok", text: `Last token made ${new Date().toLocaleTimeString()}` } : { state: "error", text: answer.error };
        continue;
      }
      if (r.kind === "ok") {
        if (potStatus.state !== "ok") potStatus = { state: "ready", text: "Standing by for the server" };
        await closeIdleTab();
        continue; // 204: no work during the wait; ask again
      }
      potStatus = { state: "error", text: r.status === 403 ? "Only an administrator's browser can make tokens for the server." : r.text || "sign-in needed" };
      await new Promise((ok) => setTimeout(ok, 30_000));
    }
  } finally {
    potRunning = false;
  }
}

/** Runs in the youtube.com page itself (world MAIN): finds YouTube's WebPoClient and mints a token for `binding`. */
async function mintInPage(binding) {
  const find = () => {
    const w = window.top;
    const known = w["havuokmhhs-0"]?.bevasrs?.wpc;
    if (typeof known === "function") return known;
    for (const k of Object.keys(w)) {
      try {
        const f = w[k]?.bevasrs?.wpc;
        if (typeof f === "function") return f;
      } catch {}
    }
    return null;
  };
  let last = "YouTube's WebPoClient is not on this page (YouTube changed it, or the page is still loading)";
  for (let i = 0; i < 20; i++) {
    const wpc = find();
    if (wpc) {
      try {
        const client = await wpc();
        const token = await client.mws({ c: binding, mc: false, me: false });
        if (typeof token === "string" && token) return { po_token: token };
        last = "the WebPoClient answered without a token";
      } catch (e) {
        last = String(e?.message || e);
        if (!last.includes("SDF:notready")) return { error: last };
      }
    }
    await new Promise((ok) => setTimeout(ok, 1000));
  }
  return { error: last };
}

async function youtubeTab() {
  const tabs = await ext.tabs.query({ url: ["https://www.youtube.com/*"] });
  const ready = tabs.find((t) => t.status === "complete" && !t.discarded);
  if (ready) return ready.id;
  const { potTab } = await ext.storage.session.get("potTab");
  if (potTab !== undefined && tabs.some((t) => t.id === potTab)) return potTab;
  const tab = await ext.tabs.create({ url: "https://www.youtube.com/", active: false });
  await ext.storage.session.set({ potTab: tab.id, potTabUsed: Date.now() });
  await new Promise((ok) => {
    const done = (id, change) => {
      if (id === tab.id && change.status === "complete") {
        ext.tabs.onUpdated.removeListener(done);
        ok();
      }
    };
    ext.tabs.onUpdated.addListener(done);
    setTimeout(ok, 20_000);
  });
  return tab.id;
}

async function mintFor(job) {
  try {
    const tabId = await youtubeTab();
    await ext.storage.session.set({ potTabUsed: Date.now() });
    const [res] = await ext.scripting.executeScript({ target: { tabId }, world: "MAIN", func: mintInPage, args: [job.content_binding] });
    return res?.result ?? { error: "the page did not answer" };
  } catch (e) {
    return { error: String(e?.message || e) };
  }
}

/** Closes the background tab this extension opened, once unused for a while (never a tab the user opened). */
async function closeIdleTab() {
  const { potTab, potTabUsed = 0 } = await ext.storage.session.get(["potTab", "potTabUsed"]);
  if (potTab === undefined || Date.now() - potTabUsed < POT_TAB_IDLE) return;
  await ext.tabs.remove(potTab).catch(() => {});
  await ext.storage.session.remove(["potTab", "potTabUsed"]);
}

/** youtube.com's cookies as the browser holds them for YouTube (a container's own, when YouTube is open in one). */
async function youtubeCookies() {
  let storeId;
  const [tab] = await ext.tabs.query({ url: ["https://www.youtube.com/*"] }).catch(() => []);
  if (tab?.cookieStoreId) storeId = tab.cookieStoreId; // Firefox containers
  else if (tab) storeId = (await ext.cookies.getAllCookieStores()).find((st) => st.tabIds?.includes(tab.id))?.id;
  return ext.cookies.getAll({ domain: "youtube.com", ...(storeId ? { storeId } : {}) });
}

let cookiesSentAt = 0;
async function sendCookies() {
  if (!(await youtubeAllowed())) return { kind: "error", text: "Allow youtube.com in the options first." };
  const cookies = await youtubeCookies();
  if (!cookies.length) return { kind: "error", text: "The browser holds no youtube.com cookies: open YouTube once." };
  const r = await call("PUT", "/settings/cookies", undefined, { text: cookiesFile(cookies) });
  if (r.kind !== "ok") return r.status === 403 ? { kind: "error", text: "Only an administrator can set the server's cookies." } : r;
  cookiesSentAt = Date.now();
  await ext.storage.local.set({ cookiesSentAt });
  const who = signedIn(cookies) ? "signed in to a Google account" : "not signed in (a visitor's cookies)";
  return { kind: "ok", text: `Sent ${r.json.youtube_cookies} youtube.com cookies, ${who}.` };
}

// Kept in step like TubeArchivist's "continuous sync": YouTube changes its cookies often, so at most once in
// COOKIE_SYNC_EVERY. Registered at the top so the event wakes the background script.
const COOKIE_SYNC_EVERY = 10 * 60_000;
ext.cookies?.onChanged.addListener(async ({ cookie }) => {
  if (!/(^|\.)youtube\.com$/.test(cookie.domain.replace(/^\./, ""))) return;
  const s = await settings();
  if (!s.cookieSync) return;
  const { cookiesSentAt: last = 0 } = await ext.storage.local.get("cookiesSentAt");
  if (Date.now() - Math.max(last, cookiesSentAt) < COOKIE_SYNC_EVERY) return;
  cookiesSentAt = Date.now();
  await sendCookies();
});

// The loop restarts itself: at start, when the option changes, and every minute (a background script that was
// put to sleep loses its loop).
ext.alarms?.create("tubekeep-pot", { periodInMinutes: 1 });
ext.alarms?.onAlarm.addListener((a) => a.name === "tubekeep-pot" && potLoop());
ext.storage.onChanged.addListener((change, area) => area === "local" && change.potMint && potLoop());
ext.runtime.onStartup.addListener(potLoop);
potLoop();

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
    if (m.op === "picture") return picture(m.path);
    if (m.op === "signin") {
      const { server } = await settings();
      await ext.tabs.create({ url: `${server}/` });
      return { kind: "ok" };
    }
    if (m.op === "settings") return settings();
    if (m.op === "video") return videoState(m.id);
    if (m.op === "later-off") {
      if (!/^[\w-]{11}$/.test(m.id || "")) return { kind: "error", text: "not a video id" };
      const r = await call("PUT", `/videos/${m.id}/later`, { later: false });
      return r.kind === "ok" ? { kind: "ok", text: "Taken off your Watch later list." } : r;
    }
    if (m.op === "follow-state") return followState(m);
    if (m.op === "follow") return follow(m);
    if (m.op === "send-cookies") return sendCookies();
    if (m.op === "session-state") {
      const [pot, cookies] = await Promise.all([call("GET", "/pot"), call("GET", "/settings/cookies")]);
      return { kind: "ok", local: potStatus, pot, cookies };
    }
    if (m.op === "pot-start") {
      potLoop();
      return { kind: "ok" };
    }
    if (m.op === "unsubscribe") {
      const r = await call("DELETE", `/subscriptions/${encodeURIComponent(m.id)}`);
      known = null;
      return r;
    }
    return { kind: "error", text: `unknown request ${m.op}` };
  })().then(reply, (e) => reply({ kind: "error", text: String(e?.message || e) }));
  return true; // the answer comes later
});
