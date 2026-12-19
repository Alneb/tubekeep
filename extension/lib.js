// Pure helpers of the extension (no browser APIs), shared with the web UI's share sheet and unit-tested by
// web/test/unit.mjs. The server parses links itself; these only decide what to offer and how to read answers.

const ID = /^[\w-]{11}$/;

/** The video id of a YouTube video link (watch, youtu.be, shorts, live, embed), else null. */
export function videoId(link) {
  if (ID.test(link || "")) return link;
  let u;
  try {
    u = new URL(link);
  } catch {
    return null;
  }
  const host = u.hostname.replace(/^(www|m|music)\./, "");
  if (host === "youtu.be") return ID.test(u.pathname.slice(1)) ? u.pathname.slice(1) : null;
  if (host !== "youtube.com" && host !== "youtube-nocookie.com") return null;
  const v = u.searchParams.get("v");
  if (u.pathname === "/watch" && ID.test(v || "")) return v;
  const m = u.pathname.match(/^\/(shorts|live|embed)\/([\w-]{11})$/);
  return m ? m[2] : null;
}

/** `https://tube.example/` → `https://tube.example`; null when it is not an http(s) address. */
export function serverOrigin(text) {
  let u;
  try {
    u = new URL((text || "").trim().includes("://") ? text.trim() : `https://${(text || "").trim()}`);
  } catch {
    return null;
  }
  if (!/^https?:$/.test(u.protocol) || !u.hostname) return null;
  return u.origin + u.pathname.replace(/\/+$/, ""); // a sub-path deployment keeps its path
}

/**
 * What an API answer means. `type`/`status` from fetch with `redirect: "manual"`; `json` is the parsed body or null.
 * - `signin`: a redirect (a sign-in proxy such as Authelia sends one to its portal) or 401 (tubekeep's own login);
 * - `error`: anything else that is not a JSON success, with the server's text when it gave one.
 */
export function judge({ type, status, json, isJson }) {
  if (type === "opaqueredirect" || status === 0 || (status >= 300 && status < 400) || status === 401) return { kind: "signin" };
  if (status === 403) return { kind: "error", text: json?.error || "this account may not add videos (administrators only)" };
  if (status >= 200 && status < 300 && !isJson && status !== 204 && status !== 202) return { kind: "error", text: "that address answered, but not as tubekeep (check the address in the options)" };
  if (status < 200 || status >= 300) return { kind: "error", text: json?.error || `the server answered ${status}` };
  return { kind: "ok", json };
}

/** One add's answer (`POST /api/v1/queue`) as a line for people. */
export function addOutcome(json, keep) {
  if (json?.queued?.length) {
    const on = keep === "watch-later" ? " It is on your Watch later list." : "";
    return { kind: "queued", text: `Queued.${on}${json.run_refused ? ` Not started yet: ${json.run_refused}` : ""}` };
  }
  const why = json?.skipped?.[0]?.reason || "nothing to add";
  const known = { "already in the library": "Already in the library.", "already in the queue": "Already in the queue." }[why];
  if (known) return { kind: "kept", text: `${known}${keep === "watch-later" ? " It is on your Watch later list." : ""}` };
  return { kind: "error", text: `Not added: ${why}` };
}

/** Link patterns of YouTube, for the context menu. */
export const YOUTUBE_LINKS = ["*://*.youtube.com/*", "*://youtube.com/*", "*://youtu.be/*", "*://*.youtube-nocookie.com/*"];

// How requests prove who we are (the options' "Sign-in"): `session` = the browser's cookie (whatever signs in the
// web UI); `token` = a tubekeep API token (Bearer); `header` = a sign-in proxy's own token in a header of its choice
// (an API-token gate in front of the server), which the proxy turns into the user. The cookie goes with all three.
// `potMint`: this browser makes PO tokens for the server's yt-dlp; `cookieSync`: YouTube's cookies are sent again
// when they change (docs/EXTENSION.md "Lending your YouTube session").
export const DEFAULTS = { server: "", auth: "session", token: "", proxyHeader: "", proxyToken: "", pageButton: true, potMint: false, cookieSync: false };

/** The youtube.com hosts the session features need (cookies, and a page to mint tokens on). */
export const YOUTUBE_ORIGINS = ["https://www.youtube.com/*", "https://*.youtube.com/*"];

/** One cookie as a line of a Netscape cookies file (yt-dlp's `--cookies`), as TubeArchivist's extension writes it. */
export function cookieLine(c) {
  const sub = c.domain.startsWith(".") ? "TRUE" : "FALSE";
  return [c.domain, sub, c.path, c.secure ? "TRUE" : "FALSE", Math.trunc(c.expirationDate || 0), c.name, c.value].join("\t");
}

/** The whole file from a list of cookies: only youtube.com's, sessions' and persistent ones alike. */
export function cookiesFile(cookies) {
  const lines = ["# Netscape HTTP Cookie File", "# Sent by the tubekeep extension", ""];
  for (const c of cookies) if (/(^|\.)youtube\.com$/.test(c.domain.replace(/^\./, ""))) lines.push(cookieLine(c));
  return lines.join("\n") + "\n";
}

/** Whether a list of youtube.com cookies is a signed-in session (yt-dlp's own test: a SAPISID-family cookie). */
export const signedIn = (cookies) => cookies.some((c) => ["SAPISID", "__Secure-3PAPISID", "__Secure-1PAPISID"].includes(c.name));

/** The headers that sign a request in, for the chosen method. */
export function signIn(s) {
  if (s.auth === "token" && s.token) return { authorization: `Bearer ${s.token}` };
  if (s.auth === "header" && s.proxyToken && /^[A-Za-z0-9-]+$/.test(s.proxyHeader)) return { [s.proxyHeader]: s.proxyToken };
  return {};
}

/** The stored settings with the defaults filled in. Before 0.1.2 there was no method and a token alone meant
 *  Bearer: only a store without `auth` is read that way, so choosing the session later sticks. */
export async function loadSettings(storage) {
  const raw = await storage.get(null);
  const s = { ...DEFAULTS, ...raw };
  if (raw.auth === undefined && s.token) s.auth = "token";
  return s;
}

/** A channel handle as a map key: "@Foo", "foo" and "/@foo" are the same channel. */
export const handleKey = (h) => String(h).replace(/^\/?@/, "").toLowerCase();
