// The one way the UI talks to tubekeep: JSON over /api/v1 (docs/API.md). Errors become ApiError with the server's
// text; a 401 flips the session to "signed out" so the shell shows the sign-in page; a changed X-Start-Timestamp
// means the server was upgraded, so the page reloads itself.
import { session } from "./session.svelte.js";

export class ApiError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

let started = null;
// Where the JSON lives: /api/v1, or on a share page (Shared.svelte) the share's own read-only paths.
let base = "/api/v1";
export function setApiBase(b) {
  base = b;
}
function checkStart(r) {
  const s = r.headers.get("x-start-timestamp");
  if (!s) return;
  if (started && s !== started) location.reload();
  started = s;
}

export async function api(method, path, body, { keepalive = false } = {}) {
  // keepalive: the request outlives the page (the last progress save as a tab closes).
  const init = { method, credentials: "same-origin", headers: {}, keepalive };
  if (body !== undefined) {
    init.headers["content-type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  let r;
  try {
    r = await fetch(`${base}${path}`, init);
  } catch {
    throw new ApiError(0, "tubekeep cannot be reached (offline, or the server is restarting)");
  }
  checkStart(r);
  if (r.status === 401 && path !== "/login") session.signedOut = true;
  if (!r.ok) {
    let msg = `${r.status} ${r.statusText}`;
    try {
      msg = (await r.json()).error || msg;
    } catch {}
    throw new ApiError(r.status, msg);
  }
  if (r.status === 204 || r.status === 202) return null;
  return (r.headers.get("content-type") || "").includes("json") ? r.json() : r.text();
}

export const get = (path) => api("GET", path);
export const post = (path, body) => api("POST", path, body ?? {});
export const put = (path, body) => api("PUT", path, body ?? {});
export const patch = (path, body) => api("PATCH", path, body ?? {});
export const del = (path) => api("DELETE", path);

/** `?a=1&b=2` from an object, skipping empty values. */
export function qs(params) {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== "") p.set(k, String(v));
  const s = p.toString();
  return s ? `?${s}` : "";
}
