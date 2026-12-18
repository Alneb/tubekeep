// The options: the server's address (and the permission to reach it), the page bar, a token.
import { serverOrigin } from "./lib.js";

const ext = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);

function say(text, cls) {
  $("said").textContent = text;
  $("said").className = cls;
}

const s = await ext.storage.local.get({ server: "", token: "", pageButton: true });
$("server").value = s.server;
$("token").value = s.token;
$("pageButton").checked = s.pageButton;

$("form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const server = serverOrigin($("server").value);
  if (!server) return say("That is not a web address.", "bad");
  $("server").value = server;
  // Asked here, from the click: browsers allow a permission prompt only right after a user action.
  const origins = [`${new URL(server).origin}/*`];
  const granted = await ext.permissions.request({ origins }).catch(() => false);
  await ext.storage.local.set({ server, token: $("token").value.trim(), pageButton: $("pageButton").checked });
  if (!granted) return say("Saved, but without the permission to reach that address the extension cannot send anything.", "bad");
  say("Checking…", "sub");
  const r = await ext.runtime.sendMessage({ op: "get", path: "/me" });
  if (r.kind === "ok") say(`Connected as ${r.json.name}${r.json.admin ? " (administrator)" : ""}.`, "good");
  else if (r.kind === "signin") say("Saved. Sign in to tubekeep in this browser (open it once); then sends work.", "sub");
  else say(r.text, "bad");
});
