// The options: the server's address (and the permission to reach it), how to sign in, the page bar.
import { DEFAULTS, loadSettings, serverOrigin, YOUTUBE_ORIGINS } from "./lib.js";

const ext = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);
const radios = () => [...document.querySelectorAll('input[name="auth"]')];

function say(text, cls) {
  $("said").textContent = text;
  $("said").className = `grow ${cls}`;
}
function state(text, cls) {
  $("state").textContent = text;
  $("state").className = `pill ${cls}`;
}
function method() {
  const m = radios().find((r) => r.checked)?.value ?? "session";
  $("token-box").hidden = m !== "token";
  $("header-box").hidden = m !== "header";
  return m;
}

async function check() {
  say("Checking…", "sub");
  const r = await ext.runtime.sendMessage({ op: "get", path: "/me" });
  if (r.kind === "ok") {
    state(`Signed in as ${r.json.name}`, "good");
    say(`Connected as ${r.json.name}${r.json.admin ? " (administrator)" : ""}.`, "good");
  } else if (r.kind === "signin") {
    state("Sign-in needed", "warn");
    say(method() === "session" ? "Saved. Sign in to tubekeep in this browser (Open tubekeep); then sends work." : "The token was refused.", method() === "session" ? "sub" : "bad");
  } else {
    state(r.kind === "setup" ? "Not set up" : "Problem", "bad");
    say(r.text, "bad");
  }
}

// The stored settings into the form. Run more than once: Firefox could restore the fields' old (empty) values
// over what the script had set, so a page sometimes showed nothing until it was touched. The form says
// autocomplete="off" (no restoring), and the fields are filled again once the page has loaded, when it is shown
// again (back/forward), and when the settings change elsewhere (the popup, another tab) — unless being edited.
let editing = false;
async function fill() {
  if (editing) return;
  const s = await loadSettings(ext.storage.local);
  for (const k of ["server", "token", "proxyHeader", "proxyToken"]) $(k).value = s[k];
  $("pageButton").checked = s.pageButton;
  $("potMint").checked = s.potMint;
  $("cookieSync").checked = s.cookieSync;
  radios().forEach((r) => (r.checked = r.value === s.auth));
  method();
  $("open").hidden = !s.server;
  return s;
}
radios().forEach((r) => r.addEventListener("change", method));
$("form").addEventListener("input", () => (editing = true));
const first = await fill();
if (first.server) check();
addEventListener("load", fill);
addEventListener("pageshow", (e) => e.persisted && ((editing = false), fill()));
ext.storage.onChanged.addListener((_, area) => area === "local" && fill());
$("open").addEventListener("click", async () => ext.tabs.create({ url: (await ext.storage.local.get(DEFAULTS)).server }));

$("form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const server = serverOrigin($("server").value);
  if (!server) return say("That is not a web address.", "bad");
  $("server").value = server;
  const auth = method();
  if (auth === "header" && !/^[A-Za-z0-9-]+$/.test($("proxyHeader").value.trim())) return say("The header name is letters, digits and dashes.", "bad");
  // Asked here, from the click: browsers allow a permission prompt only right after a user action.
  const granted = await ext.permissions.request({ origins: [`${new URL(server).origin}/*`] }).catch(() => false);
  await ext.storage.local.set({
    server,
    auth,
    token: $("token").value.trim(),
    proxyHeader: $("proxyHeader").value.trim(),
    proxyToken: $("proxyToken").value.trim(),
    pageButton: $("pageButton").checked,
    potMint: $("potMint").checked,
    cookieSync: $("cookieSync").checked,
  });
  editing = false;
  $("open").hidden = false;
  if (!granted) {
    state("No permission", "bad");
    return say("Saved, but without the permission to reach that address the extension cannot send anything.", "bad");
  }
  check();
  sessionState();
});

// ── the YouTube session: permission on the click that turns a feature on, then what the server says ──

async function allowYoutube() {
  return ext.permissions.request({ origins: YOUTUBE_ORIGINS }).catch(() => false);
}
for (const id of ["potMint", "cookieSync"]) {
  $(id).addEventListener("change", async (e) => {
    if (e.target.checked && !(await allowYoutube())) {
      e.target.checked = false;
      return say("Without the permission for youtube.com this cannot work.", "bad");
    }
    await ext.storage.local.set({ [id]: e.target.checked });
    if (id === "potMint") ext.runtime.sendMessage({ op: "pot-start" });
    setTimeout(sessionState, 1500);
  });
}
$("sendCookies").addEventListener("click", async () => {
  if (!(await allowYoutube())) return ($("cookie-state").textContent = "Without the permission for youtube.com the cookies cannot be read.");
  $("cookie-state").textContent = "Sending…";
  const r = await ext.runtime.sendMessage({ op: "send-cookies" });
  $("cookie-state").textContent = r.text || (r.kind === "ok" ? "Sent." : "Not sent.");
  $("cookie-state").className = `sub ${r.kind === "ok" ? "good" : "bad"}`;
});

const when = (unix) => (unix ? new Date(unix * 1000).toLocaleString() : "never");
async function sessionState() {
  const r = await ext.runtime.sendMessage({ op: "session-state" }).catch(() => null);
  if (!r) return;
  const p = $("pot-state");
  if (r.pot?.kind === "ok") {
    const st = r.pot.json;
    const err = st.last_error ? ` Last problem (${when(st.last_error.at)}): ${st.last_error.message}` : "";
    p.textContent = `Server: ${st.browser_ready ? `a browser is standing by (${st.browser_user})` : "no browser standing by"}; ${st.minted} tokens made, last ${when(st.last_minted_at)}.${err}`;
    p.className = `sub ${st.last_error && (!st.last_minted_at || st.last_error.at > st.last_minted_at) ? "bad" : st.browser_ready ? "good" : ""}`;
  } else if (r.pot) {
    p.textContent = `Server: ${r.pot.status === 404 ? "this tubekeep cannot use tokens from the browser (update it)" : r.pot.text || "not reachable"}`;
    p.className = "sub bad";
  }
  if (r.local?.state === "error") {
    p.textContent += ` This browser: ${r.local.text}`;
    p.className = "sub bad";
  }
  const c = $("cookie-state");
  if (r.cookies?.kind === "ok" && !c.textContent.startsWith("Sent")) {
    const k = r.cookies.json;
    c.textContent = k.present ? `The server has a cookies file (${k.youtube_cookies} youtube.com cookies, changed ${new Date(k.modified).toLocaleString()}).` : "The server has no cookies file.";
    c.className = "sub";
  }
}
sessionState();
setInterval(() => document.visibilityState === "visible" && sessionState(), 10_000);
