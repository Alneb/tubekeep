// A small "Add to tubekeep" bar on YouTube's video and shorts pages. It lives in a shadow root at a fixed place,
// so YouTube's own markup (which changes often) can neither break it nor be broken by it. YouTube navigates
// without reloading, so the page is re-checked on its navigation event and when the address changes.
(() => {
  const ext = globalThis.browser ?? globalThis.chrome;
  const isVideo = () => /^\/(watch|shorts\/[\w-]{11})/.test(location.pathname) && (location.pathname !== "/watch" || new URLSearchParams(location.search).has("v"));
  let host = null;
  let note = null;
  let shown = "";

  function build() {
    host = document.createElement("div");
    host.id = "tubekeep-bar";
    const root = host.attachShadow({ mode: "open" });
    root.innerHTML = `<style>
      :host { all: initial; }
      .bar { position: fixed; left: 16px; bottom: 16px; z-index: 2147483000; display: flex; align-items: center; gap: 6px;
        padding: 6px 8px; border-radius: 10px; background: #1c1f26; color: #dcdfe5; box-shadow: 0 4px 18px rgba(0,0,0,.35);
        font: 13px/1.2 system-ui, sans-serif; opacity: .55; transition: opacity .15s; }
      .bar:hover, .bar.busy, .bar.said { opacity: 1; }
      .logo { width: 22px; height: 15px; border-radius: 4px; background: #8aa4ff; display: grid; place-items: center; }
      button { font: inherit; border: 0; border-radius: 7px; padding: 5px 10px; cursor: pointer; background: #2a2e37; color: inherit; }
      button:hover { background: #8aa4ff; color: #0b0d12; }
      button.x { background: none; padding: 5px 6px; color: #9aa1ad; }
      .note { max-width: 22rem; }
      .note.bad { color: #ff8a80; } .note.good { color: #9be59b; }
      [hidden] { display: none !important; }
    </style>
    <div class="bar" part="bar">
      <span class="logo" title="tubekeep"><svg width="8" height="8" viewBox="0 0 10 10"><path d="M2 1l7 4-7 4z" fill="#0b0d12"/></svg></span>
      <button data-keep="watch-later" title="Download it and put it on your Watch later list">Watch later</button><button data-keep="archive" title="Download it">Add</button>
      <span class="note" hidden></span>
      <button class="x" title="Hide on this tab" aria-label="Hide">✕</button>
    </div>`;
    const bar = root.querySelector(".bar");
    note = root.querySelector(".note");
    root.querySelectorAll("button[data-keep]").forEach((b) =>
      b.addEventListener("click", async () => {
        bar.classList.add("busy");
        say("Sending…", "");
        let r;
        try {
          r = await ext.runtime.sendMessage({ op: "add", target: location.href, keep: b.dataset.keep });
        } catch (e) {
          r = { kind: "error", text: `The extension did not answer (${e.message}); reload the page.` };
        }
        bar.classList.remove("busy");
        show(r);
      }),
    );
    root.querySelector(".x").addEventListener("click", () => {
      sessionStorage.setItem("tubekeep-hidden", "1");
      host.remove();
    });
    note.bar = bar;
  }

  function say(text, cls) {
    note.hidden = !text;
    note.textContent = text;
    note.className = `note ${cls}`;
    note.bar.classList.toggle("said", !!text);
  }

  function show(r) {
    const cls = r.kind === "queued" || r.kind === "kept" ? "good" : r.kind === "signin" ? "" : "bad";
    say(r.text, cls);
    clearTimeout(show.t);
    if (r.kind !== "signin") show.t = setTimeout(() => say("", ""), 6000);
  }

  async function check() {
    if (location.href === shown) return;
    shown = location.href;
    const want = isVideo() && !sessionStorage.getItem("tubekeep-hidden");
    if (!want) return host?.remove();
    const s = await ext.runtime.sendMessage({ op: "settings" }).catch(() => null);
    if (!s?.pageButton) return host?.remove();
    if (!host) build();
    say("", "");
    if (!host.isConnected) document.documentElement.append(host);
  }

  ext.runtime.onMessage.addListener((m) => {
    if (m.op === "result" && host?.isConnected) show(m.result);
  });
  document.addEventListener("yt-navigate-finish", check);
  setInterval(check, 1000);
  check();
})();
