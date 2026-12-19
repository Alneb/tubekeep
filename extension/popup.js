// The toolbar popup: the current tab's video with the two choices, then what tubekeep is doing and its queue.
import { videoId } from "./lib.js";

const ext = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);
const ask = (m) => ext.runtime.sendMessage(m);
const show = (id, on = true) => ($(id).hidden = !on);

function problem(text) {
  $("problem").textContent = text;
  show("problem", !!text);
}

async function main() {
  $("opts").addEventListener("click", (e) => (e.preventDefault(), ext.runtime.openOptionsPage()));
  $("setup-btn").addEventListener("click", () => ext.runtime.openOptionsPage());
  $("signin-btn").addEventListener("click", () => ask({ op: "signin" }).then(() => window.close()));
  const s = await ask({ op: "settings" });
  ask({ op: "get", path: "/me" }).then((r) => r.kind === "ok" && Object.assign($("who"), { textContent: r.json.name, hidden: false }));
  if (s.server) {
    Object.assign($("open"), { href: s.server, hidden: false });
    Object.assign($("downloads"), { href: `${s.server}/downloads`, hidden: false });
  }

  const [tab] = await ext.tabs.query({ active: true, currentWindow: true });
  // A test (web/test/extension.mjs) opens the popup as a page and names the "current" video in the address.
  const url = new URLSearchParams(location.search).get("url") || tab?.url || "";
  const id = videoId(url);
  if (id) {
    $("title").textContent = (url === tab?.url && tab.title ? tab.title.replace(/ - YouTube$/, "") : "") || id;
    show("video");
    document.querySelectorAll("#video button").forEach((b) =>
      b.addEventListener("click", async () => {
        document.querySelectorAll("#video button").forEach((x) => (x.disabled = true));
        const r = await ask({ op: "add", target: url, keep: b.dataset.keep });
        $("said").textContent = r.text;
        $("said").className = r.kind === "queued" || r.kind === "kept" ? "good" : r.kind === "signin" ? "sub" : "bad";
        show("said");
        document.querySelectorAll("#video button").forEach((x) => (x.disabled = false));
        status();
      }),
    );
  } else {
    show("novideo");
  }
  await status();
}

async function status() {
  const [tasks, queue] = await Promise.all([ask({ op: "get", path: "/tasks" }), ask({ op: "get", path: "/queue" })]);
  for (const r of [tasks, queue]) {
    if (r.kind === "setup") {
      $("setup-text").textContent = r.text;
      show("setup");
      show("video", false);
      return;
    }
    if (r.kind === "signin") return show("signin");
    if (r.kind === "error") return problem(r.text);
  }
  show("signin", false);
  problem("");
  const t = tasks.json;
  const c = t?.current;
  const pct = c?.fraction != null ? Math.round(c.fraction * 100) : null;
  const now = $("now");
  now.replaceChildren();
  const line = (cls, text) => Object.assign(document.createElement("div"), { className: cls, textContent: text });
  if (c) {
    now.append(line("sub", t.running === "refresh" ? "Refreshing" : t.running === "scan" ? "Scanning subscriptions" : "Downloading"), line("title", c.title || c.id));
    if (pct != null) {
      const bar = document.createElement("div");
      bar.className = "bar";
      bar.append(Object.assign(document.createElement("i"), { style: `width:${pct}%` }));
      now.append(bar, line("sub", `${pct} %${c.speed ? ` · ${(c.speed / 1e6).toFixed(1)} MB/s` : ""}`));
    }
  } else {
    now.append(line("sub", t?.running ? "Starting…" : t?.blocked_until ? `YouTube asked to slow down: paused until ${new Date(t.blocked_until * 1000).toLocaleTimeString()}` : "Nothing is running."));
  }
  const items = queue.json || [];
  const n = (st) => items.filter((q) => q.state === st).length;
  $("counts").textContent = items.length ? `· ${n("pending") + n("priority")} waiting${n("failed") ? `, ${n("failed")} failed` : ""}` : "· empty";
  $("queue").replaceChildren(
    ...items.slice(0, 5).map((q) => {
      const li = document.createElement("li");
      const img = document.createElement("img");
      img.alt = "";
      ask({ op: "picture", path: `/cover/${q.id}` }).then((src) => src && (img.src = src));
      const text = document.createElement("div");
      text.className = "grow";
      text.append(line("title", q.title || q.id), line(q.state === "failed" ? "sub bad" : "sub", q.state === "failed" ? q.message || "failed" : { pending: "waiting", priority: "next", ignored: "ignored" }[q.state] ?? q.state));
      li.append(img, text);
      li.title = q.message || q.title || q.id;
      return li;
    }),
  );
  show("status");
}

main().catch((e) => problem(String(e?.message || e)));
