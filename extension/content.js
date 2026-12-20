// tubekeep's buttons on YouTube, in YouTube's own places (the design of TubeArchivist's companion extension,
// GPL-3.0: docs/CREDITS.md):
// - beside the channel's Subscribe button (a video's page, a channel's page) and on a playlist's page: subscribe in
//   tubekeep or download everything once ("Download all"); on a video's page download it (✓ "In tubekeep" when it
//   is kept: a link to it there) or put it on your Watch later list;
// - on any video card the pointer rests on: the same two, as small round buttons beside its title and details.
// The card buttons are ONE element that moves to the card under the pointer (found by event delegation): no
// per-card markup, so a long page costs nothing. They sit in the card's text (title, channel, views), not over the
// thumbnail: YouTube's hover preview plays over the thumbnail and would cover them. Only when a card has no text
// block known here do they float over the thumbnail's corner. States come from the background script (cached there).
(() => {
  const ext = globalThis.browser ?? globalThis.chrome;
  const ask = (m) => ext.runtime.sendMessage(m).catch((e) => ({ kind: "error", text: `The extension did not answer (${e.message}); reload the page.` }));
  const ID = /^[\w-]{11}$/;

  const ICON = {
    logo: '<svg viewBox="0 0 24 24" width="18" height="18"><rect x="2" y="5" width="20" height="14" rx="4" fill="#8aa4ff"/><path d="M10 9l5 3-5 3z" fill="#0b0d12"/></svg>',
    down: '<svg viewBox="0 0 24 24" width="20" height="20"><path d="M12 4v10m0 0l-4-4m4 4l4-4M5 19h14" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    check: '<svg viewBox="0 0 24 24" width="20" height="20"><path d="M5 12.5l4.5 4.5L19 7.5" stroke="currentColor" stroke-width="2.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    queued: '<svg viewBox="0 0 24 24" width="20" height="20"><circle cx="12" cy="12" r="8" stroke="currentColor" stroke-width="2" fill="none"/><path d="M12 8v4l3 2" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/></svg>',
    later: '<svg viewBox="0 0 24 24" width="20" height="20"><path d="M4 6h10M4 11h10M4 16h6" stroke="currentColor" stroke-width="2" stroke-linecap="round"/><path d="M18 13v6m-3-3h6" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>',
    laterOn: '<svg viewBox="0 0 24 24" width="20" height="20"><path d="M4 6h10M4 11h10M4 16h6" stroke="currentColor" stroke-width="2" stroke-linecap="round"/><path d="M14.5 16.5l2.5 2.5 4.5-5" stroke="currentColor" stroke-width="2.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    busy: '<svg viewBox="0 0 24 24" width="20" height="20"><circle cx="12" cy="12" r="8" stroke="currentColor" stroke-width="2.5" fill="none" stroke-dasharray="30 60"><animateTransform attributeName="transform" type="rotate" from="0 12 12" to="360 12 12" dur=".8s" repeatCount="indefinite"/></circle></svg>',
    bad: '<svg viewBox="0 0 24 24" width="20" height="20"><circle cx="12" cy="12" r="9" fill="#e5484d"/><path d="M12 7v6m0 3.5v.5" stroke="#fff" stroke-width="2.2" stroke-linecap="round"/></svg>',
  };

  // YouTube's own look: its colour variables (dark and light themes alike), its pill buttons' size and font.
  const CSS = `
    .tk-x-pill { display: inline-flex; align-items: center; height: 36px; margin-left: 8px; border-radius: 18px; overflow: hidden;
      background: var(--yt-spec-badge-chip-background, rgba(128,128,128,.15)); color: var(--yt-spec-text-primary, inherit);
      font: 500 14px/36px "Roboto", "Arial", sans-serif; white-space: nowrap; flex: none; }
    .tk-x-pill > * { display: inline-flex; align-items: center; gap: 6px; height: 100%; padding: 0 12px; border: 0; margin: 0;
      background: none; color: inherit; font: inherit; cursor: pointer; text-decoration: none; }
    .tk-x-pill > .tk-x-logo { padding: 0 2px 0 10px; cursor: default; }
    .tk-x-pill > button:hover, .tk-x-pill > a:hover { background: var(--yt-spec-button-chip-background-hover, rgba(128,128,128,.25)); }
    .tk-x-pill > * + button::before, .tk-x-pill > * + a::before { content: ""; position: relative; left: -12px; width: 1px; height: 24px;
      background: var(--yt-spec-10-percent-layer, rgba(128,128,128,.3)); margin-right: -1px; }
    .tk-x-pill > .tk-x-logo + *::before { display: none; }
    .tk-x-pill > button.tk-x-icon, .tk-x-pill > a.tk-x-icon { padding: 0 10px; }
    .tk-x-pill .tk-x-on { color: #8aa4ff; }
    /* What a button's video is, in colour (the icons alone are small and grey on a card). */
    .tk-x-pill [data-state=kept], .tk-x-float.inline > [data-state=kept], .tk-x-float.inline > .tk-x-on { color: #8aa4ff; }
    .tk-x-pill [data-state=queued], .tk-x-float.inline > [data-state=queued] { color: #e8b04b; }
    .tk-x-pill [data-state=error], .tk-x-float.inline > [data-state=error] { color: #ff7b7b; }
    .tk-x-float.floating > [data-state=kept], .tk-x-float.floating > .tk-x-on { background: #8aa4ff; color: #0b0d12; }
    .tk-x-float.floating > [data-state=queued] { background: #e8b04b; color: #0b0d12; }
    /* A short pulse when a click went through. */
    @keyframes tk-x-flash { 0% { box-shadow: 0 0 0 0 rgba(138,164,255,.9); } 100% { box-shadow: 0 0 0 10px rgba(138,164,255,0); } }
    .tk-x-flash { animation: tk-x-flash .6s ease-out; }
    .tk-x-float { display: none; gap: 4px; }
    .tk-x-float.on { display: flex; }
    .tk-x-float > * { display: grid; place-items: center; width: 32px; height: 32px; border-radius: 50%; border: 0; padding: 0;
      cursor: pointer; text-decoration: none; }
    .tk-x-float > *:hover { background: #8aa4ff; color: #0b0d12; }
    /* In the card's text: YouTube's own icon-button look, on its own line under the details. */
    .tk-x-float.inline { margin: 4px 0 0 -6px; }
    .tk-x-float.inline > * { background: transparent; color: var(--yt-spec-text-secondary, #aaa); }
    .tk-x-float.inline > *:hover { background: var(--yt-spec-badge-chip-background, rgba(128,128,128,.2)); color: var(--yt-spec-text-primary, inherit); }
    /* Fallback, over the thumbnail's corner. */
    .tk-x-float.floating { position: fixed; z-index: 2300; }
    .tk-x-float.floating > * { background: rgba(15,15,15,.82); color: #fff; box-shadow: 0 1px 6px rgba(0,0,0,.4); }
    .tk-x-tip { position: fixed; z-index: 2301; max-width: 22rem; padding: 6px 10px; border-radius: 8px; background: rgba(15,15,15,.92);
      color: #fff; font: 13px/1.3 "Roboto", "Arial", sans-serif; pointer-events: none; }
    [hidden].tk-x-tip { display: none; }`;

  function style() {
    if (document.getElementById("tk-x-style")) return;
    const s = document.createElement("style");
    s.id = "tk-x-style";
    s.textContent = CSS;
    (document.head || document.documentElement).append(s);
  }

  // ── a short note near the button that was used ──
  const tip = Object.assign(document.createElement("div"), { className: "tk-x-tip", hidden: true });
  function say(el, text, ms = 4000) {
    if (!tip.isConnected) document.documentElement.append(tip);
    const r = el.getBoundingClientRect();
    tip.textContent = text;
    tip.hidden = false;
    tip.style.left = `${Math.max(8, Math.min(r.left, innerWidth - 360))}px`;
    tip.style.top = `${r.bottom + 6}px`;
    clearTimeout(say.t);
    say.t = setTimeout(() => (tip.hidden = true), ms);
  }

  // ── the state of videos, kept for the page's life (the background asks the server) ──
  // An error is not kept: the next look at that video asks again (a busy server answers later).
  const states = new Map(); // id -> {state, url?}
  const asking = new Map(); // id -> the answer on its way, shared by everything showing that video
  function stateOf(id, fresh) {
    if (!fresh && states.has(id)) return Promise.resolve(states.get(id));
    if (!fresh && asking.has(id)) return asking.get(id);
    const p = ask({ op: "video", id }).then((r) => {
      if (asking.get(id) === p) asking.delete(id);
      if (r.kind === "ok") {
        states.set(id, r);
        return r;
      }
      states.delete(id);
      return { state: "error", text: r.kind === "signin" ? "Sign in to tubekeep first (the toolbar button)." : r.text };
    });
    asking.set(id, p);
    return p;
  }

  /** Draws a download button for `id` in its state; a click downloads it, or opens it when kept. */
  function paintDownload(btn, s) {
    btn.dataset.state = s.state;
    const label = { kept: "In tubekeep: open it", queued: "In tubekeep's queue", absent: "Download to tubekeep", busy: "Sending…", error: s.text || "Error" }[s.state];
    btn.title = label;
    btn.setAttribute("aria-label", label);
    btn.innerHTML = { kept: ICON.check, queued: ICON.queued, absent: ICON.down, busy: ICON.busy }[s.state] ?? ICON.bad;
    if (btn.dataset.withText) btn.insertAdjacentText("beforeend", { kept: "In tubekeep", queued: "Queued", absent: "Download", busy: "Sending", error: "Error" }[s.state] ?? "");
    btn.classList.toggle("tk-x-on", s.state === "kept");
    if (btn.tagName === "A") {
      if (s.state === "kept") Object.assign(btn, { href: s.url, target: "_blank", rel: "noopener" });
      else btn.removeAttribute("href");
    }
  }

  // Videos put on the Watch later list from this page (the server says so only once a video is downloaded).
  const laterIds = new Set();
  const isLater = (id) => laterIds.has(id) || !!states.get(id)?.later;

  function flash(btn) {
    btn.classList.remove("tk-x-flash");
    void btn.offsetWidth; // restart the animation
    btn.classList.add("tk-x-flash");
  }

  /** Draws a Watch later button: on the user's list or not. */
  function paintLater(btn, id) {
    const on = isLater(id);
    btn.innerHTML = on ? ICON.laterOn : ICON.later;
    btn.classList.toggle("tk-x-on", on);
    btn.dataset.state = on ? "later" : "";
    const label = on ? "On your Watch later list in tubekeep (click to take it off)" : "Watch later in tubekeep (downloads it if needed)";
    btn.title = label;
    btn.setAttribute("aria-label", label);
  }

  /** The download button's click: download (or open, when kept). The Watch later button's: put on the list, or
   *  take off. Every click shows a spinner, then the new state, a note under the button and a short pulse. */
  async function download(btn, id, keep) {
    const s = states.get(id);
    if (keep === "archive" && s?.state === "kept") return window.open(s.url, "_blank", "noopener");
    btn.innerHTML = ICON.busy;
    btn.title = "Sending…";
    if (keep === "watch-later" && isLater(id)) {
      const r = await ask({ op: "later-off", id });
      if (r.kind === "ok") {
        laterIds.delete(id);
        if (s) s.later = false;
      }
      say(btn, r.text || "Done.");
      flash(btn);
      return paintLater(btn, id);
    }
    if (keep === "archive") paintDownload(btn, { state: "busy" });
    const r = await ask({ op: "add", target: `https://www.youtube.com/watch?v=${id}`, keep });
    const ok = r.kind === "queued" || r.kind === "kept";
    if (ok && keep === "watch-later") laterIds.add(id);
    say(btn, r.text || "Done.", ok ? 4000 : 8000);
    flash(btn);
    const now = await stateOf(id, true);
    // Every button showing this video follows (the card's and the page's).
    for (const b of document.querySelectorAll(".tk-x-dl, .tk-x-float > button:first-child")) {
      if ((b.dataset.id ?? b.dataset.video) === id && b !== btn) paintDownload(b, now);
    }
    if (keep === "archive") paintDownload(btn, ok ? now : { state: "error", text: r.text });
    else paintLater(btn, id);
  }

  // ── beside the channel's Subscribe button, and on a playlist's page ──

  // YouTube's places for a page's buttons: a video's owner row, a channel's or a playlist's header (both layouts).
  const OWNER = [
    "ytd-watch-metadata #owner", "yt-flexible-actions-view-model", ".yt-page-header-view-model__page-header-flexible-actions",
    "ytd-playlist-header-renderer .metadata-buttons-wrapper",
  ].join(", ");
  const visible = (el) => el.getClientRects().length > 0;
  const videoOfPage = () => (location.pathname === "/watch" ? new URLSearchParams(location.search).get("v") : null);
  const listOfPage = () => (location.pathname === "/playlist" ? new URLSearchParams(location.search).get("list") : null);

  /** What a container's buttons are about: a playlist `{playlist}`, or a channel `{id}` (UC…) / `{handle}` (@…),
   *  from the page address or the container's links. */
  function subjectOf(container) {
    const list = listOfPage();
    if (list) return /^[\w-]{10,64}$/.test(list) ? { playlist: list } : null;
    const m = location.pathname.match(/^\/(?:channel\/(UC[\w-]{22})|(@[^/]+))/);
    if (m && !videoOfPage()) return m[1] ? { id: m[1] } : { handle: decodeURIComponent(m[2]) };
    for (const a of container.querySelectorAll("a[href]")) {
      const h = a.getAttribute("href");
      const c = h.match(/^\/channel\/(UC[\w-]{22})/);
      if (c) return { id: c[1] };
      const at = h.match(/^\/(@[^/?#]+)/);
      if (at) return { handle: decodeURIComponent(at[1]) };
    }
    return null;
  }

  function ensurePills() {
    for (const container of document.querySelectorAll(OWNER)) {
      if (!visible(container) || container.closest(".tk-x-pill")) continue;
      const subject = subjectOf(container);
      const video = videoOfPage();
      const key = `${subject?.playlist || subject?.id || subject?.handle || ""}|${video || ""}`;
      let pill = container.querySelector(":scope > .tk-x-pill");
      if (pill?.dataset.key === key) continue;
      pill?.remove();
      if (!subject && !video) continue;
      pill = buildPill(subject, video);
      pill.dataset.key = key;
      container.append(pill);
    }
  }

  function button(cls, html, title) {
    const b = document.createElement("button");
    b.className = cls;
    b.innerHTML = html;
    if (title) b.title = title;
    return b;
  }
  const quiet = (f) => (e) => (e.preventDefault(), e.stopPropagation(), f());

  function buildPill(subject, video) {
    const pill = document.createElement("div");
    pill.className = "tk-x-pill";
    pill.innerHTML = `<span class="tk-x-logo" title="tubekeep">${ICON.logo}</span>`;
    if (subject) {
      const what = subject.playlist ? "playlist" : "channel";
      const target = subject.playlist
        ? `https://www.youtube.com/playlist?list=${subject.playlist}`
        : subject.id ? `https://www.youtube.com/channel/${subject.id}` : subject.handle;
      const sub = button("", "…");
      let id = subject.playlist || subject.id || null;
      let state = "none";
      const paint = (st) => {
        state = st;
        sub.textContent = st === "active" ? "Subscribed" : "Subscribe";
        sub.title = {
          active: `Subscribed in tubekeep: new videos are downloaded. Click to unsubscribe (what is downloaded stays).`,
          paused: `Downloaded once in tubekeep, not followed. Click to subscribe: new videos are downloaded.`,
          none: `Subscribe in tubekeep: new videos of this ${what} are downloaded.`,
        }[st];
        sub.classList.toggle("tk-x-on", st === "active");
      };
      ask({ op: "follow-state", id: subject.playlist || subject.id, handle: subject.handle }).then((r) => {
        if (r.kind !== "ok") return ((sub.textContent = "tubekeep?"), (sub.title = r.text || "Sign in to tubekeep first"));
        id = r.id || id;
        paint(r.state);
      });
      sub.addEventListener("click", quiet(async () => {
        if (state === "active") {
          if (!id || !confirm(`Unsubscribe from this ${what} in tubekeep? What is already downloaded stays.`)) return;
          const r = await ask({ op: "unsubscribe", id });
          return r.kind === "ok" ? paint("none") : say(sub, r.text || "Not unsubscribed.");
        }
        sub.textContent = "Subscribing…";
        const r = await ask({ op: "follow", target, playlist: !!subject.playlist, all: false });
        if (r.kind === "ok") ((id = r.id), paint(r.state));
        else paint(state);
        say(sub, r.text || "Not subscribed.");
      }));
      pill.append(sub);
      if (!video) {
        const all = button("tk-x-all", `${ICON.down}Download all`, `Download every video of this ${what} now (without following it)`);
        all.addEventListener("click", quiet(async () => {
          if (!confirm(`Download every video of this ${what} to tubekeep? It can be many.`)) return;
          all.innerHTML = `${ICON.busy}Starting…`;
          const r = await ask({ op: "follow", target, playlist: !!subject.playlist, all: true });
          all.innerHTML = `${r.kind === "ok" ? ICON.check : ICON.bad}${r.kind === "ok" ? "Downloading" : "Download all"}`;
          if (r.kind === "ok") ((id = r.id), paint(r.state));
          say(all, r.text || "Not started.", 7000);
        }));
        pill.append(all);
      }
    }
    if (video && ID.test(video)) {
      // An <a>: when the video is kept, it is a real link to it in tubekeep (middle-click opens a tab).
      const dl = Object.assign(document.createElement("a"), { className: "tk-x-dl", role: "button" });
      dl.dataset.withText = "1";
      dl.dataset.video = video;
      paintDownload(dl, { state: "busy" });
      dl.addEventListener("click", (e) => {
        if (dl.dataset.state === "kept") return; // the link opens it
        e.preventDefault();
        e.stopPropagation();
        download(dl, video, "archive");
      });
      const later = button("tk-x-icon", ICON.later);
      paintLater(later, video);
      stateOf(video).then((s) => (paintDownload(dl, s), paintLater(later, video)));
      later.addEventListener("click", quiet(() => download(later, video, "watch-later")));
      pill.append(dl, later);
    }
    return pill;
  }

  // ── over thumbnails ──

  // The cards of every layout (old renderers, new lockups, shorts, a playlist's side panel).
  const CARD = [
    "ytd-rich-item-renderer", "ytd-video-renderer", "ytd-compact-video-renderer", "ytd-grid-video-renderer",
    "ytd-playlist-video-renderer", "ytd-playlist-panel-video-renderer", "ytd-reel-item-renderer", "yt-lockup-view-model",
    "ytm-shorts-lockup-view-model", "ytm-shorts-lockup-view-model-v2",
  ].join(", ");
  // The picture part of a card (not the channel's avatar, which some layouts put beside the title).
  const PICTURE = "a#thumbnail, ytd-thumbnail, yt-thumbnail-view-model, a.yt-lockup-view-model__content-image, a.ytLockupViewModelContentImage, a.reel-item-endpoint, a.shortsLockupViewModelHostEndpoint";
  const THUMB = `${PICTURE}, img`;

  function videoIn(card) {
    for (const a of card.querySelectorAll("a[href]")) {
      let u;
      try {
        u = new URL(a.getAttribute("href"), location.origin);
      } catch {
        continue;
      }
      const id = u.pathname === "/watch" ? u.searchParams.get("v") : u.pathname.match(/^\/shorts\/([\w-]{11})/)?.[1];
      if (id && ID.test(id)) return id;
    }
    return null;
  }

  const float = Object.assign(document.createElement("div"), { className: "tk-x-float" });
  const fDown = document.createElement("button");
  const fLater = Object.assign(document.createElement("button"), { innerHTML: ICON.later, title: "Watch later in tubekeep (downloads it if needed)" });
  float.append(fDown, fLater);
  let over = null; // {card, thumb, id}
  let hideTimer;

  // Where the buttons go: the block holding the title and the details (channel, views, date). Found by shape: from
  // the card's title heading up to the first block taller than the title (so it holds the details too) that does
  // not hold the picture. YouTube renames its classes often (`yt-lockup-metadata-view-model__text-container` became
  // `ytLockupMetadataViewModelTextContainer`); the list below is only the fallback.
  const TITLE = "h3, #video-title";
  const TEXT = [
    ".yt-lockup-metadata-view-model__text-container", ".ytLockupMetadataViewModelTextContainer",
    "ytd-video-meta-block", "#meta", "#details", "#metadata", ".details",
    ".shortsLockupViewModelHostOutsideMetadata", ".shortsLockupViewModelHostMetadataTitle",
  ];
  // YouTube's hover preview: a separate element over the card, so moving onto it is not leaving the card.
  const PREVIEW = "ytd-video-preview, #video-preview, #inline-preview-player, ytd-moving-thumbnail-renderer";

  function textOf(card) {
    const title = card.querySelector(TITLE);
    const th = title?.getBoundingClientRect().height ?? 0;
    for (let el = title?.parentElement; th && el && el !== card; el = el.parentElement) {
      if (el.querySelector(PICTURE)) break;
      if (el.getBoundingClientRect().height > th * 1.5) return el;
    }
    for (const sel of TEXT) {
      const el = card.querySelector(sel);
      if (el && el.getBoundingClientRect().width) return el;
    }
    return null;
  }

  function place() {
    if (!over) return;
    if (over.text) {
      if (!over.text.isConnected || !over.text.contains(float)) return hide();
      return;
    }
    if (!over.thumb.isConnected) return hide();
    const r = over.thumb.getBoundingClientRect();
    if (!r.width || r.bottom < 0 || r.top > innerHeight) return hide();
    float.style.top = `${r.top + 6}px`;
    float.style.left = `${r.right - 6 - 72}px`;
  }
  function hide() {
    float.classList.remove("on");
    over = null;
  }
  async function show(card) {
    const id = videoIn(card);
    if (!id) return;
    const text = textOf(card);
    const thumb = card.querySelector(THUMB);
    if (!text && !thumb) return;
    if (text) {
      text.append(float);
      float.classList.add("inline");
      float.classList.remove("floating");
      float.style.top = float.style.left = "";
    } else {
      document.documentElement.append(float);
      float.classList.add("floating");
      float.classList.remove("inline");
    }
    over = { card, thumb, text, id };
    place();
    float.classList.add("on");
    fDown.dataset.id = id;
    paintDownload(fDown, states.get(id) ?? { state: "busy" });
    paintLater(fLater, id);
    const s = await stateOf(id);
    if (fDown.dataset.id === id) (paintDownload(fDown, s), paintLater(fLater, id));
  }

  document.addEventListener("mouseover", (e) => {
    if (!enabled) return;
    if (float.contains(e.target)) return clearTimeout(hideTimer);
    if (over && e.target.closest?.(PREVIEW)) return clearTimeout(hideTimer); // the preview of the card already shown
    const card = e.target.closest?.(CARD);
    if (!card) return;
    clearTimeout(hideTimer);
    if (over?.card !== card) show(card);
  }, { passive: true });
  document.addEventListener("mouseout", (e) => {
    if (!over) return;
    const to = e.relatedTarget;
    if (to && (over.card.contains(to) || float.contains(to) || to.closest?.(PREVIEW))) return;
    clearTimeout(hideTimer);
    hideTimer = setTimeout(hide, 150);
  }, { passive: true });
  addEventListener("scroll", () => over && place(), { passive: true, capture: true });
  addEventListener("resize", () => over && place(), { passive: true });
  for (const [b, keep] of [[fDown, "archive"], [fLater, "watch-later"]]) {
    b.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const id = fDown.dataset.id;
      if (id) download(b, id, keep);
    });
  }

  // ── on, off, and YouTube's navigation without page loads ──
  let enabled = false;
  async function start() {
    const s = await ext.runtime.sendMessage({ op: "settings" }).catch(() => null);
    enabled = !!(s?.server && s.pageButton);
    if (!enabled) return;
    style();
    ensurePills();
  }
  let pending = false;
  new MutationObserver(() => {
    if (!enabled || pending) return;
    pending = true;
    setTimeout(() => ((pending = false), ensurePills()), 400);
  }).observe(document.documentElement, { childList: true, subtree: true });
  document.addEventListener("yt-navigate-finish", () => (hide(), enabled && ensurePills()));
  ext.runtime.onMessage.addListener((m) => {
    if (m.op === "result" && m.result?.text) say(document.querySelector(".tk-x-pill") || document.body, m.result.text);
  });
  start();
})();
