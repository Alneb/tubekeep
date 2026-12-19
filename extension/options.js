// The options: the server's address (and the permission to reach it), how to sign in, the page bar.
import { DEFAULTS, loadSettings, serverOrigin } from "./lib.js";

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
  });
  editing = false;
  $("open").hidden = false;
  if (!granted) {
    state("No permission", "bad");
    return say("Saved, but without the permission to reach that address the extension cannot send anything.", "bad");
  }
  check();
});
