<script>
  // The look, playback (speed, captions, what SponsorBlock does per category), your account and API tokens, accounts (administrators, built-in login) and the library's numbers.
  import { del, get, post, put } from "../lib/api.js";
  import { session } from "../lib/session.svelte.js";
  import { CAPTION_BGS, settings, setSetting } from "../lib/settings.svelte.js";
  import { captionLangs } from "../lib/text.js";
  import { copyText } from "../lib/copy.js";
  import { disconnectTasks } from "../lib/tasks.svelte.js";
  import Head from "../lib/Head.svelte";
  import Icon from "../lib/Icon.svelte";
  import { sure } from "../lib/dialogs.svelte.js";
  import { PALETTES } from "../lib/palettes.js";
  import { ago, hours } from "../lib/format.js";
  import { CATEGORIES } from "../lib/player/sponsorblock.js";
  import { SPEEDS } from "../lib/player/keys.js";
  import { HEIGHTS, presetOf, presetSettings } from "../lib/ytformat.js";

  const ACTION_NAMES = { skip: "Skip", mute: "Mute", ask: "Ask", show: "Show only" };

  const login = $derived(session.mode === "login");
  let stats = $state(null);
  let tokens = $state([]);
  let users = $state([]);
  let made = $state(null);
  let label = $state("");
  let scope = $state("full"); // a new token's scope
  let pw = $state({ now: "", again: "" });
  let nu = $state({ name: "", password: "", admin: false });
  let msg = $state({});
  let lib = $state(null); // the library's settings (administrators)
  // "es, pt-BR fr" → ["es", "pt-BR", "fr"]: commas or spaces, no repeats.
  // Language codes from free text: split on spaces, commas or semicolons; "fr" and "FR" are one (first spelling kept).
  const langList = (t) => {
    const seen = new Set();
    return t.split(/[\s,;]+/).filter((l) => l && !seen.has(l.toLowerCase()) && seen.add(l.toLowerCase()));
  };
  let cookies = $state(null); // the cookies file's status (administrators)
  let cookieText = $state("");
  let urlsText = $state(""); // notification URLs, one per line
  let allowText = $state(""); // sharing: public, one per line
  let denyText = $state(""); // sharing: never public
  let links = $state([]); // share links
  let jf = $state(null); // the Jellyfin sync's status (administrators)
  let pot = $state(null); // the PO-token broker: is a browser lending its YouTube session (administrators)
  let jfNames = $state([]); // Jellyfin's user names, once it answered
  let jfReport = $state(null); // the last sync or dry run started here
  // Video quality: the two choices while the strings are a preset, the raw yt-dlp strings once "Custom" is picked
  // (or when they were typed or imported, e.g. from TubeArchivist).
  let customFormat = $state(false);
  const quality = $derived(lib && !customFormat ? presetOf(lib.downloads.format, lib.downloads.format_sort) : null);
  const HEIGHT_NAMES = { "": "Best available", 2160: "Up to 4K (2160p)", 1440: "Up to 1440p", 1080: "Up to 1080p", 720: "Up to 720p", 480: "Up to 480p", 360: "Up to 360p" };
  function pickQuality(height, codec) {
    if (height === "custom") return (customFormat = true);
    customFormat = false;
    Object.assign(lib.downloads, presetSettings(height, codec));
  }
  const hourOptions = Array.from({ length: 24 }, (_, h) => h);
  const hourText = (h) => `${String(h).padStart(2, "0")}:00`;

  // A rough cost of one comment pass, from the measured model: ~20 top-level comments per
  // request, ~10 replies per request; ~0.4 s per request plus the pause.
  function passCost(cap, perThread, pauseMs) {
    const requests = Math.ceil(cap / (perThread === 0 ? 20 : 10));
    const seconds = requests * (0.4 + pauseMs / 1000);
    return `up to ~${requests.toLocaleString()} requests, ~${seconds < 90 ? `${Math.round(seconds)} s` : `${Math.round(seconds / 60)} min`}`;
  }
  // `area` names the form whose message line shows the outcome.
  const saveLib = (area) => (e) => {
    e.preventDefault();
    lib.notifications.urls = urlsText.split(/\s+/).filter(Boolean);
    lib.sharing.allow = allowText.split("\n").map((l) => l.trim()).filter(Boolean);
    lib.sharing.deny = denyText.split("\n").map((l) => l.trim()).filter(Boolean);
    for (const k of ["videos", "shorts", "streams", "playlist"]) {
      const v = String(lib.subscriptions[k]).trim();
      lib.subscriptions[k] = /^\d+$/.test(v) ? +v : v;
    }
    try_(area, async () => {
      lib = await put("/settings", lib);
    }, "Saved: the next task uses it.");
  };
  async function uploadCookies(e) {
    const f = e.currentTarget.files?.[0];
    if (f) cookieText = await f.text();
  }
  const saveCookies = (e) => {
    e.preventDefault();
    try_("cookies", async () => {
      const r = await fetch("/api/v1/settings/cookies", { method: "PUT", credentials: "same-origin", body: cookieText });
      if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || `${r.status}`);
      cookieText = "";
    }, "Saved: used when YouTube asks for a sign-in.").then(checkCookies);
  };
  // One request to YouTube (the Liked videos playlist answers only a signed-in account), as TubeArchivist checks.
  let checking = $state(false);
  async function checkCookies() {
    if (!cookies?.present) return;
    checking = true;
    try {
      const r = await post("/settings/cookies/check");
      say("cookies", r.message, !r.signed_in);
      await load();
    } catch (e) {
      say("cookies", e.message, true);
    } finally {
      checking = false;
    }
  }

  // The button itself says what came of it.
  async function copy(e, text) {
    const b = e.currentTarget;
    b.textContent = (await copyText(text)) ? "Copied" : "Not copied";
    setTimeout(() => (b.textContent = "Copy"), 1500);
  }
  function say(area, text, bad = false) {
    msg = { ...msg, [area]: { text, bad } };
  }
  // What could not be loaded, said at the top: a section that failed to load used to just not be there.
  let loadErrors = $state([]);
  async function load() {
    const errs = [];
    const soft = (path, what, fallback) =>
      get(path).catch((e) => {
        errs.push(`${what}: ${e.message}`);
        return fallback;
      });
    // All at once: one after another, a slow disk or a busy index made the page wait for the sum of them.
    const admin = session.me?.admin;
    const none = Promise.resolve(null);
    const [st, tk, us, lb, ln, ck, pt, jl] = await Promise.all([
      soft("/stats", "Library counts", null),
      soft("/tokens", "API tokens", []),
      login && admin ? soft("/users", "Accounts", []) : none,
      admin ? soft("/settings", "The library's settings", null) : none,
      admin ? soft("/shares", "Share links", []) : none,
      admin ? soft("/settings/cookies", "The cookies file", null) : none,
      admin ? get("/pot").catch(() => null) : none, // unreadable: the card says nothing
      admin ? soft("/jellyfin", "Jellyfin", null) : none,
    ]);
    stats = st;
    tokens = tk;
    if (login && admin) users = us;
    if (admin) {
      lib = lb;
      if (lib) {
        urlsText = lib.notifications.urls.join("\n");
        allowText = lib.sharing.allow.join("\n");
        denyText = lib.sharing.deny.join("\n");
      }
      links = ln;
      cookies = ck;
      pot = pt;
      jf = jl;
      // Not awaited: a Jellyfin that does not answer must not hold up the page (the request waits up to a minute).
      if (jf?.token && lib?.jellyfin.url && !jfNames.length)
        get("/jellyfin/users").then((r) => (jfNames = r.users), (e) => say("jf", `Jellyfin's users could not be listed: ${e.message}`, true));
    }
    loadErrors = errs;
  }
  $effect(() => {
    load();
  });

  async function try_(area, fn, ok) {
    try {
      await fn();
      if (ok) say(area, ok);
      await load();
    } catch (e) {
      say(area, e.message, true);
    }
  }

  const changePassword = (e) => {
    e.preventDefault();
    if (pw.now !== pw.again) return say("pw", "The two passwords differ.", true);
    try_("pw", async () => {
      await put(`/users/${encodeURIComponent(session.me.name)}/password`, { password: pw.now });
      pw = { now: "", again: "" };
      session.signedOut = true; // a new password ends every session, this one too
    });
  };
  const makeToken = (e) => {
    e.preventDefault();
    try_("tok", async () => {
      made = await post("/tokens", { label, scope });
      label = "";
    });
  };
  const addUser = (e) => {
    e.preventDefault();
    try_("users", async () => {
      await post("/users", nu);
      nu = { name: "", password: "", admin: false };
    }, "Account created.");
  };
  const jfSync = (dry_run) =>
    try_("jf", async () => {
      jfReport = await post("/jellyfin/sync", { dry_run });
    });
  const jfLine = (p) =>
    p.error
      ? `${p.tubekeep} ↔ ${p.jellyfin}: ${p.error}`
      : `${p.tubekeep} ↔ ${p.jellyfin}: ${p.matched} of ${p.items} items are videos here; ${p.to_tubekeep.length} into tubekeep, ${p.to_jellyfin.length} into Jellyfin${p.failed.length ? `, ${p.failed.length} failed` : ""}`;

  // The index on the left: every section of the page, the one in view marked (an observer, no scroll handler).
  const isAdmin = $derived(!!session.me?.admin);
  const sections = $derived([
    ["You", [["appearance", "Look"], ["playback", "Playback"], ["captions", "Captions"], ["sponsorblock", "SponsorBlock"], ["account", "Account"], ["tokens", "API tokens"]]],
    ["Server", isAdmin ? [
      ...(login ? [["accounts", "Accounts"]] : []),
      // In the page's order, so the marked entry moves down the list as the page scrolls.
      ["comments", "Comments"], ["subscriptions", "Subscriptions"], ["schedule", "Schedule"], ["notifications", "Notifications"], ["sharing", "Sharing"],
      ["jellyfin", "Jellyfin"], ["downloads", "Downloads"], ["files", "Existing files"], ["cookies", "Cookies, PO tokens"], ["library", "Library"],
    ] : []],
  ]);
  let body = $state();
  let end = $state();
  let seen = $state("appearance");
  // The last sections are too short to reach the top of the window: at the end of the page the entry clicked
  // (or else the last one) stays marked, instead of the observer taking it back to one higher up.
  let atEnd = false;
  let jumped = null;
  $effect(() => {
    if (!body || !end) return;
    sections; // again when the administrator's sections appear
    const io = new IntersectionObserver(
      (es) => {
        if (atEnd) return;
        const e = es.filter((x) => x.isIntersecting).sort((a, b) => a.boundingClientRect.top - b.boundingClientRect.top)[0];
        if (e) seen = e.target.id;
      },
      { rootMargin: "0px 0px -70% 0px" },
    );
    body.querySelectorAll(":scope > [id]").forEach((el) => io.observe(el));
    const tail = new IntersectionObserver(([e]) => {
      atEnd = e.isIntersecting;
      if (atEnd) seen = jumped ?? [...body.querySelectorAll(":scope > [id]")].at(-1)?.id ?? seen;
      else jumped = null;
    });
    tail.observe(end);
    return () => (io.disconnect(), tail.disconnect());
  });
  function jump(e, id) {
    e.preventDefault();
    jumped = id;
    document.getElementById(id)?.scrollIntoView({ behavior: "smooth", block: "start" });
    history.replaceState(history.state, "", `#${id}`);
    seen = id;
  }

  const deleteUser = async (u) => (await sure(`Delete the account ${u.name}?`, "Their watch progress stays.", "Delete")) && try_("users", () => del(`/users/${encodeURIComponent(u.name)}`));
  const removeCookies = async () => (await sure("Remove the cookies file?", "Downloads go on without it.", "Remove")) && try_("cookies", () => del("/settings/cookies"), "Removed.");
  const removeLink = async (l) => {
    if (!(await sure("Remove this link?", "Whoever has it can no longer open it.", "Remove"))) return;
    try_("sharing", () => del(`/shares/${l.token}`));
  };

  async function signOut() {
    await post("/logout").catch(() => {});
    disconnectTasks();
    session.me = null;
    session.signedOut = true;
  }
</script>

<Head title="Settings" />

<div class="tk-settings-layout">
<nav class="tk-settings-nav" aria-label="Settings sections">
  {#each sections as [group, items]}
    {#if items.length}
      <h6>{group}</h6>
      {#each items as [id, name]}<a href={`#${id}`} class:on={seen === id} onclick={(e) => jump(e, id)}>{name}</a>{/each}
    {/if}
  {/each}
</nav>
<div class="tk-settings-body" bind:this={body}>
{#if loadErrors.length}
  <div class="tk-alert" role="alert"><strong>Some settings could not be loaded; their sections are hidden.</strong>
    {#each loadErrors as e}<div>{e}</div>{/each}
    <div><button class="tk-btn" onclick={load}>Try again</button></div></div>
{/if}

<section class="tk-card-box tk-settings" id="appearance">
  <h2>Look</h2>
  <p class="tk-sub">Kept in this browser, as are the next three sections.</p>
  <div class="tk-setting">
    <span>Brightness</span>
    <div class="tk-seg">
      {#each ["auto", "dark", "dim", "light"] as t}
        <label class:on={settings.theme === t}><input type="radio" name="theme" checked={settings.theme === t} onchange={() => setSetting("theme", t)} />{t[0].toUpperCase() + t.slice(1)}</label>
      {/each}
    </div>
  </div>
  <div class="tk-setting">
    <span>Size<span class="tk-sub">On a computer; a phone keeps its own</span></span>
    <div class="tk-seg">
      {#each ["small", "normal", "large", "larger"] as s}
        <label class:on={settings.size === s}><input type="radio" name="size" checked={settings.size === s} onchange={() => setSetting("size", s)} />{s[0].toUpperCase() + s.slice(1)}</label>
      {/each}
    </div>
  </div>
  <h3 id="tk-colours">Colours</h3>
  <div class="tk-looks" role="radiogroup" aria-labelledby="tk-colours">
    {#each PALETTES as [p, name]}
      <label class:on={settings.palette === p}><input type="radio" name="palette" checked={settings.palette === p} onchange={() => setSetting("palette", p)} /><span class="pic" data-palette={p}><i></i></span>{name}</label>
    {/each}
  </div>
  <h3 id="tk-layout">The menu <span class="tk-sub">on a computer; a phone has it at the bottom</span></h3>
  <div class="tk-looks" role="radiogroup" aria-labelledby="tk-layout">
    {#each [["side", "At the side"], ["top", "On top"]] as [l, name]}
      <label class:on={settings.layout === l}><input type="radio" name="layout" checked={settings.layout === l} onchange={() => setSetting("layout", l)} /><span class={`pic ${l}`}><i></i></span>{name}</label>
    {/each}
  </div>
  <h3 id="tk-view">Videos in the library</h3>
  <div class="tk-looks" role="radiogroup" aria-labelledby="tk-view">
    {#each [["list", "As a list", "rows"], ["grid", "As pictures", "tiles"]] as [l, name, pic]}
      <label class:on={settings.view === l}><input type="radio" name="view" checked={settings.view === l} onchange={() => setSetting("view", l)} /><span class={`pic ${pic}`}></span>{name}</label>
    {/each}
  </div>
</section>

<section class="tk-card-box tk-settings" id="playback">
  <h2>Playback</h2>
  <div class="tk-setting">
    <span>Speed</span>
    <select class="tk-input" value={settings.speed} onchange={(e) => setSetting("speed", +e.currentTarget.value)} aria-label="Default speed">
      {#each SPEEDS as s}<option value={s}>{s === 1 ? "Normal" : `${s}×`}</option>{/each}
    </select>
  </div>
  <div class="tk-setting">
    <span>Play the next video when one ends</span>
    <input type="checkbox" checked={settings.autoplay} onchange={(e) => setSetting("autoplay", e.currentTarget.checked)} aria-label="Autoplay" />
  </div>
</section>

<section class="tk-card-box tk-settings" id="captions">
  <h2>Captions</h2>
  <div class="tk-setting">
    <span>Show captions when a video opens<span class="tk-sub">The player's captions button changes this too.</span></span>
    <input type="checkbox" checked={settings.captionsOn} onchange={(e) => setSetting("captionsOn", e.currentTarget.checked)} aria-label="Captions on" data-testid="captions-on" />
  </div>
  <div class="tk-setting">
    <span>Languages, in order<span class="tk-sub">The first one a video has is shown, a track written by a person before an automatic one. A language chosen in the player moves to the front. Empty: this browser's languages ({captionLangs([]).join(", ") || "none"}).</span></span>
    <input class="tk-input" value={settings.captionLangs.join(", ")} placeholder={captionLangs([]).join(", ") || "es, en"}
      onchange={(e) => { const l = langList(e.currentTarget.value); try { setSetting("captionLangs", l); } catch { e.currentTarget.value = settings.captionLangs.join(", "); } }} data-testid="caption-order" />
  </div>
  <div class="tk-setting">
    <span>Size</span>
    <div class="tk-seg">
      {#each ["small", "medium", "large", "huge"] as c}
        <label class:on={settings.captionSize === c}><input type="radio" name="capsize" checked={settings.captionSize === c} onchange={() => setSetting("captionSize", c)} />{c[0].toUpperCase() + c.slice(1)}</label>
      {/each}
    </div>
  </div>
  <div class="tk-setting">
    <span>Backdrop</span>
    <div class="tk-seg">
      {#each CAPTION_BGS as [c, name]}
        <label class:on={settings.captionBg === c}><input type="radio" name="capbg" checked={settings.captionBg === c} onchange={() => setSetting("captionBg", c)} />{name}</label>
      {/each}
    </div>
  </div>
</section>

<section class="tk-card-box tk-settings" id="sponsorblock">
  <h2>SponsorBlock</h2>
  <p class="tk-sub">What the player does in each kind of segment. Skips show an Undo; “Ask” shows a Skip button.</p>
  {#each CATEGORIES as c}
    <div class="tk-setting">
      <span class="tk-sb-cat"><i style:background={c.color}></i>{c.name}</span>
      {#if c.id === "poi_highlight"}
        <span class="tk-sub">a “Jump to the highlight” button</span>
      {:else}
        <div class="tk-seg">
          {#each ["skip", "mute", "ask", "show"] as a}
            <label class:on={settings[`sb_${c.id}`] === a}><input type="radio" name={`sb_${c.id}`} checked={settings[`sb_${c.id}`] === a} onchange={() => setSetting(`sb_${c.id}`, a)} />{ACTION_NAMES[a]}</label>
          {/each}
        </div>
      {/if}
    </div>
  {/each}
</section>

<section class="tk-card-box tk-settings" id="account">
  <h2>Account</h2>
  <div class="tk-setting"><span>Signed in as <strong>{session.me?.name}</strong>{session.me?.admin ? " (administrator)" : ""}</span>
    {#if login}<button class="tk-btn" onclick={signOut}><Icon name="logout" size={16} />Sign out</button>{:else}<span class="tk-sub">through your sign-in proxy</span>{/if}
  </div>
  {#if login}
    <form class="tk-setting" onsubmit={changePassword}>
      <span>New password<span class="tk-sub">8 characters at least; signs you out everywhere</span></span>
      <div class="tk-inline">
        <input class="tk-input" type="password" autocomplete="new-password" bind:value={pw.now} placeholder="new password" minlength="8" required />
        <input class="tk-input" type="password" autocomplete="new-password" bind:value={pw.again} placeholder="again" required />
        <button class="tk-btn">Change</button>
      </div>
    </form>
    {#if msg.pw}<p class={msg.pw.bad ? "tk-error" : "tk-ok"}>{msg.pw.text}</p>{/if}
  {/if}
</section>

<section class="tk-card-box tk-settings" id="tokens">
  <h2>API tokens</h2>
  <p class="tk-hint">For the browser extension and scripts: they send <code>Authorization: Bearer tk_…</code> and act as you.</p>
  {#each tokens as t (t.id)}
    <div class="tk-setting"><span>{t.label} <span class="tk-sub">{t.scope === "queue" ? "queue only · " : ""}made {ago(t.created_at)} · {t.last_used_at ? `used ${ago(t.last_used_at)}` : "never used"}</span></span>
      <button class="tk-btn" onclick={() => try_("tok", () => del(`/tokens/${t.id}`))}>Revoke</button></div>
  {/each}
  {#if made}
    <div class="tk-secret">
      <p>Copy the token for “{made.label}” now: it is not shown again.</p>
      <code>{made.token}</code>
      <div class="tk-inline">
        <button class="tk-btn" onclick={(e) => copy(e, made.token)}>Copy</button>
        <button class="tk-btn" onclick={() => (made = null)}>Done</button>
      </div>
    </div>
  {/if}
  <form class="tk-setting" onsubmit={makeToken}>
    <span>New token</span>
    <div class="tk-inline"><input class="tk-input" bind:value={label} placeholder="what it is for: firefox" maxlength="100" required />
      <select class="tk-input" bind:value={scope} title="queue: may only add to the queue and read it (a plugin that sends links)"><option value="full">acts as you</option><option value="queue">queue only</option></select>
      <button class="tk-btn">Create</button></div>
  </form>
  {#if msg.tok}<p class={msg.tok.bad ? "tk-error" : "tk-ok"}>{msg.tok.text}</p>{/if}
</section>

{#if login && session.me?.admin}
  <section class="tk-card-box tk-settings" id="accounts">
    <h2>Accounts</h2>
    {#each users as u (u.name)}
      <div class="tk-setting"><span>{u.name} <span class="tk-sub">{u.admin ? "administrator" : "user"} · since {u.created_at.slice(0, 10)}</span></span>
        {#if u.name !== session.me.name}<button class="tk-btn" onclick={() => deleteUser(u)}>Delete</button>{/if}
      </div>
    {/each}
    <form class="tk-setting" onsubmit={addUser}>
      <span>New account</span>
      <div class="tk-inline">
        <input class="tk-input" bind:value={nu.name} placeholder="name" autocapitalize="none" required />
        <input class="tk-input" type="password" autocomplete="new-password" bind:value={nu.password} placeholder="password" minlength="8" required />
        <label class="tk-check"><input type="checkbox" bind:checked={nu.admin} /> administrator</label>
        <button class="tk-btn">Create</button>
      </div>
    </form>
    {#if msg.users}<p class={msg.users.bad ? "tk-error" : "tk-ok"}>{msg.users.text}</p>{/if}
  </section>
{/if}

{#if session.me?.admin && lib}
  {@const c = lib.downloads.comments}
  <form class="tk-card-box tk-settings" id="comments" onsubmit={saveLib("lib")}>
    <h2>Comments</h2>
    <p class="tk-sub">A light pass with each download, then one deeper pass at the first refresh after the video has
      settled, merged in: nothing kept is ever dropped. Top-level comments are cheap (~20 per request to YouTube);
      replies cost a request per thread, so they are capped per thread when a video has more comments than the pass takes.</p>
    <div class="tk-setting"><span>At download, up to<span class="tk-sub">0: no comments</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="100000" step="100" bind:value={c.max} /></div>
    <div class="tk-setting"><span>When<span class="tk-sub">After: a call of its own once the video is filed (TubeArchivist's way); a comment problem never fails the video</span></span>
      <select class="tk-input" bind:value={c.when}><option value="with_download">With the download</option><option value="after_filing">After the video is filed</option></select></div>
    <div class="tk-setting"><span>Replies per thread<span class="tk-sub">10 = one request each; all replies when everything fits</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="10000" bind:value={c.replies_per_thread} /></div>
    <div class="tk-setting"><span>Deeper pass, up to<span class="tk-sub">0: never</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="500000" step="1000" bind:value={c.deep_max} /></div>
    <div class="tk-setting"><span>Deeper pass after<span class="tk-sub">Days after publication</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="3650" bind:value={c.deep_after_days} /></div>
    <div class="tk-setting"><span>Deeper passes per night<span class="tk-sub">Youngest videos first; the rest wait for the next nights</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="1000" bind:value={c.deep_per_night} /></div>
    <div class="tk-setting"><span>Deeper pass for videos imported from TubeArchivist<span class="tk-sub">Off: TA's comments stay as they came</span></span>
      <input type="checkbox" bind:checked={c.deep_imported} aria-label="Deeper pass for imported videos" /></div>
    <div class="tk-setting"><span>Pause between requests<span class="tk-sub">ms; slower is kinder to rate limits</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="60000" step="100" bind:value={c.pause_ms} /></div>
    <div class="tk-setting"><span>Order</span>
      <select class="tk-input" bind:value={c.sort}><option value="top">Top (YouTube's ranking)</option><option value="new">Newest</option></select></div>
    <p class="tk-sub">Per video with many comments: download pass {passCost(c.max, c.replies_per_thread, c.pause_ms)}{#if c.deep_max}; deeper pass {passCost(c.deep_max, c.replies_per_thread, c.pause_ms)}{/if}.</p>
    <div class="tk-setting"><span></span><button class="tk-btn primary">Save</button></div>
    {#if msg.lib}<p class={msg.lib.bad ? "tk-error" : "tk-ok"}>{msg.lib.text}</p>{/if}
  </form>
{/if}

{#if session.me?.admin && lib}
  {@const sub = lib.subscriptions}
  <form class="tk-card-box tk-settings" id="subscriptions" onsubmit={saveLib("subs")}>
    <h2>Subscriptions</h2>
    <p class="tk-sub">How much of each subscribed channel a scan looks at, newest first: a number, <code>all</code>, or <code>off</code>.
      A subscription can have its own sizes (<a class="tk-link" href="/subscriptions">Subscriptions</a>). Each size is one request per ~30–100 videos.</p>
    <div class="tk-setting"><span>Videos</span><input class="tk-input tk-num" bind:value={sub.videos} /></div>
    <div class="tk-setting"><span>Shorts</span><input class="tk-input tk-num" bind:value={sub.shorts} /></div>
    <div class="tk-setting"><span>Past live streams</span><input class="tk-input tk-num" bind:value={sub.streams} /></div>
    <div class="tk-setting"><span>Playlist entries</span><input class="tk-input tk-num" bind:value={sub.playlist} /></div>
    <div class="tk-setting"><span>Download what a scan finds right away</span><input type="checkbox" bind:checked={sub.auto_start} aria-label="Auto-start" /></div>
    <div class="tk-setting"><span></span><button class="tk-btn primary">Save</button></div>
    {#if msg.subs}<p class={msg.subs.bad ? "tk-error" : "tk-ok"}>{msg.subs.text}</p>{/if}
  </form>

  <form class="tk-card-box tk-settings" id="schedule" onsubmit={saveLib("sched")}>
    <h2>Schedule</h2>
    <p class="tk-sub">What the server does on its own, in its local time. Nothing starts while YouTube has asked us to slow down.</p>
    <div class="tk-setting"><span>Scan the subscriptions every<span class="tk-sub">Hours; 0: only by hand</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="720" bind:value={lib.schedule.scan_every_hours} /></div>
    <div class="tk-setting"><span>Refresh what is due, daily at</span>
      <select class="tk-input" value={lib.schedule.refresh_at_hour ?? ""} onchange={(e) => (lib.schedule.refresh_at_hour = e.currentTarget.value === "" ? null : +e.currentTarget.value)}>
        <option value="">only by hand</option>{#each hourOptions as h}<option value={h}>{hourText(h)}</option>{/each}</select></div>
    <h3>How much a refresh does</h3>
    <p class="tk-sub">Every number here is requests to YouTube in one night; the defaults follow TubeArchivist's pace. What each group is: the Background page's Refresh card.</p>
    <div class="tk-setting"><span>Look at every video again every<span class="tk-sub">Days (TubeArchivist: 90); young videos are looked at 1, 7 and 30 days after publication too</span></span>
      <input class="tk-input tk-num" type="number" min="1" max="3650" bind:value={lib.schedule.refresh.interval_days} /></div>
    <div class="tk-setting"><span>Look at gone videos again every<span class="tk-sub">Days: a video that comes back is believed</span></span>
      <input class="tk-input tk-num" type="number" min="1" max="365" bind:value={lib.schedule.refresh.gone_days} /></div>
    <div class="tk-setting"><span>Subtitle fetches a night<span class="tk-sub">Young videos first, then videos whose tracks or comments YouTube refused lately</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="1000" bind:value={lib.schedule.refresh.subtitles_per_night} /></div>
    <div class="tk-setting"><span>Slow lane, videos a night<span class="tk-sub">Older videos that never had a track the settings now want (a language added later, machine translations)</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="1000" bind:value={lib.schedule.refresh.slow_per_night} /></div>
    <div class="tk-setting"><span>Back up the index, daily at</span>
      <select class="tk-input" value={lib.schedule.backup_at_hour ?? ""} onchange={(e) => (lib.schedule.backup_at_hour = e.currentTarget.value === "" ? null : +e.currentTarget.value)}>
        <option value="">never</option>{#each hourOptions as h}<option value={h}>{hourText(h)}</option>{/each}</select></div>
    <div class="tk-setting"><span>Backups to keep<span class="tk-sub">Daily copies of the index in .tubekeep/backups; the videos and sidecars are already plain files</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="365" bind:value={lib.backups.keep} /></div>
    <div class="tk-setting"><span></span><button class="tk-btn primary">Save</button></div>
    {#if msg.sched}<p class={msg.sched.bad ? "tk-error" : "tk-ok"}>{msg.sched.text}</p>{/if}
  </form>

  <form class="tk-card-box tk-settings" id="sharing" onsubmit={saveLib("sharing")}>
    <h2>Sharing</h2>
    <p class="tk-sub">Public pages under <code>{location.origin}/s/</code>: read only, no sign-in, no script. Nothing is public until it is listed here or has a share link,
      and “Never public” always wins. Anything not allowed answers “not found”, the same as what does not exist.</p>
    <div class="tk-setting"><span>Public pages<span class="tk-sub">Off: every page under /s/ is “not found”, share links included</span></span><input type="checkbox" bind:checked={lib.sharing.enabled} aria-label="Public pages" /></div>
    <div class="tk-setting"><span>Public list at /s/<span class="tk-sub">Everything on the “Public” list, newest first. Off: only direct pages and share links</span></span><input type="checkbox" bind:checked={lib.sharing.catalogue} aria-label="Public list" /></div>
    <div class="tk-setting"><span>The list's title</span><input class="tk-input" maxlength="120" bind:value={lib.sharing.title} /></div>
    <div class="tk-setting"><span>A shared video shows<span class="tk-sub">Always: the video, its title, channel and date</span></span>
      <span class="tk-inline">
        <label class="tk-check"><input type="checkbox" bind:checked={lib.sharing.show_description} /> description</label>
        <label class="tk-check"><input type="checkbox" bind:checked={lib.sharing.show_subtitles} /> subtitles</label>
        <label class="tk-check"><input type="checkbox" bind:checked={lib.sharing.show_comments} /> comments</label></span></div>
    <div class="tk-setting tk-tall"><span>Public<span class="tk-sub">One per line: a video, channel or playlist (its id or YouTube link). A channel or playlist makes all its videos public</span></span>
      <textarea class="tk-input" rows="4" bind:value={allowText} placeholder="https://www.youtube.com/channel/UC…"></textarea></div>
    <div class="tk-setting tk-tall"><span>Never public<span class="tk-sub">The same kinds of lines; beats “Public” and every link</span></span>
      <textarea class="tk-input" rows="3" bind:value={denyText} placeholder="a video of that channel to keep private"></textarea></div>
    <div class="tk-setting"><span></span><button class="tk-btn primary">Save</button></div>
    {#if msg.sharing}<p class={msg.sharing.bad ? "tk-error" : "tk-ok"}>{msg.sharing.text}</p>{/if}
    <h3>Share links</h3>
    {#if !links.length}<p class="tk-sub">None yet: a video's page has a Share button (administrators).</p>{/if}
    <ul class="tk-links">
      {#each links as l (l.token)}
        <li><a href={l.path} target="_blank" rel="noreferrer">{l.label}</a> <span class="tk-sub">{l.kind} · by {l.created_by} {ago(new Date(l.created_at * 1000).toISOString())} · {l.views.toLocaleString()} views{l.expires_at ? ` · until ${new Date(l.expires_at * 1000).toLocaleDateString()}` : ""}{l.working ? "" : " · not working now (sharing off, or never public)"}</span>
          <button type="button" class="tk-btn" onclick={(e) => copy(e, location.origin + l.path)}>Copy</button>
          <button type="button" class="tk-btn" onclick={() => removeLink(l)}>Remove</button></li>
      {/each}
    </ul>
  </form>

  <form class="tk-card-box tk-settings" id="notifications" onsubmit={saveLib("notify")}>
    <h2>Notifications</h2>
    <p class="tk-sub">Sent through <a class="tk-link" href="https://github.com/caronc/apprise/wiki" target="_blank" rel="noreferrer">Apprise</a> (installed next to tubekeep): one URL per line, such as <code>ntfy://host/topic</code> or <code>tgram://token/chat</code>.</p>
    <textarea class="tk-input" rows="3" bind:value={urlsText} placeholder="ntfy://ntfy.example/tubekeep"></textarea>
    <div class="tk-setting"><span>When downloads finish</span><input type="checkbox" bind:checked={lib.notifications.on_downloads} aria-label="On downloads" /></div>
    <div class="tk-setting"><span>When a scan finds new videos</span><input type="checkbox" bind:checked={lib.notifications.on_scan} aria-label="On scan" /></div>
    <div class="tk-setting"><span>When something needs you<span class="tk-sub">Bot check, failed videos, YouTube slowing us down</span></span><input type="checkbox" bind:checked={lib.notifications.on_problems} aria-label="On problems" /></div>
    <div class="tk-setting"><span></span><button class="tk-btn primary">Save</button></div>
    {#if msg.notify}<p class={msg.notify.bad ? "tk-error" : "tk-ok"}>{msg.notify.text}</p>{/if}
  </form>

  {@const j = lib.jellyfin}
  <form class="tk-card-box tk-settings" id="jellyfin" onsubmit={saveLib("jf")}>
    <h2>Jellyfin <span class="tk-sub">(optional)</span></h2>
    <p class="tk-sub">Keeps watched and resume position the same here and in Jellyfin, both ways, for each pair of users below.
      Jellyfin's items are matched by the video id in the file name, so its library can point at this one or at TubeArchivist's.
      Jellyfin plays the library without any of this; leave the address empty and nothing here runs.</p>
    <p class="tk-sub" data-testid="jf-state">{#if !j.url}<b>Off.</b>
      {:else if !jf}Checking…
      {:else if !jf.token}<b>Waiting for an API key:</b> make one in Jellyfin (Dashboard → API Keys) and give it to tubekeep as <code>{jf.token_env}</code>; until then nothing is sent to Jellyfin.
      {:else if !j.users.length}<b>No user pairs:</b> nothing is synced{j.scan_after_downloads ? "; Jellyfin is still asked to scan after downloads" : ""}.
      {:else}<b>On:</b> {j.every_minutes ? `syncs every ${j.every_minutes} minutes` : "syncs only by hand"}{j.scan_after_downloads ? ", and asks Jellyfin to scan after downloads" : ""}.{/if}</p>
    <div class="tk-setting"><span>Address<span class="tk-sub">As tubekeep reaches it; empty: no sync</span></span>
      <input class="tk-input" bind:value={j.url} placeholder="http://jellyfin:8096" /></div>
    <div class="tk-setting"><span>Only the library<span class="tk-sub">Its name in Jellyfin; empty: every library</span></span>
      <input class="tk-input" bind:value={j.library} placeholder="YouTube" /></div>
    <div class="tk-setting"><span>Sync every<span class="tk-sub">Minutes; 0: only by hand</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="1440" bind:value={j.every_minutes} /></div>
    <div class="tk-setting"><span>Ask Jellyfin to scan after downloads<span class="tk-sub">New videos show up without waiting for its next scan</span></span>
      <input type="checkbox" bind:checked={j.scan_after_downloads} aria-label="Scan after downloads" /></div>
    {#each j.users as pair, i}
      <div class="tk-setting"><span>{i === 0 ? "Users" : ""}</span>
        <div class="tk-inline">
          <input class="tk-input" bind:value={pair.tubekeep} placeholder="tubekeep user" list="tk-users" autocapitalize="none" required aria-label="tubekeep user" />
          <span>↔</span>
          <input class="tk-input" bind:value={pair.jellyfin} placeholder="Jellyfin user" list="jf-users" autocapitalize="none" required aria-label="Jellyfin user" />
          <button type="button" class="tk-btn" onclick={() => j.users.splice(i, 1)} aria-label="Remove the pair"><Icon name="x" /></button>
        </div></div>
    {/each}
    <datalist id="jf-users">{#each jfNames as n}<option value={n}></option>{/each}</datalist>
    <datalist id="tk-users">{#each users as u}<option value={u.name}></option>{/each}{#if session.me}<option value={session.me.name}></option>{/if}</datalist>
    <div class="tk-setting"><span>{j.users.length ? "" : "Users"}</span>
      <button type="button" class="tk-btn" onclick={() => j.users.push({ tubekeep: session.me?.name ?? "", jellyfin: "" })}>Add a pair</button></div>
    <div class="tk-setting"><span></span>
      <div class="tk-inline">
        <button type="button" class="tk-btn" disabled={!jf?.token || !j.url || !j.users.length || jf?.running} onclick={() => jfSync(true)} title="Reads both sides and says what a sync would change; changes nothing">Check</button>
        <button type="button" class="tk-btn" disabled={!jf?.token || !j.url || !j.users.length || jf?.running} onclick={() => jfSync(false)}>Sync now</button>
        <button class="tk-btn primary">Save</button>
      </div></div>
    {#if msg.jf}<p class={msg.jf.bad ? "tk-error" : "tk-ok"}>{msg.jf.text}</p>{/if}
    {#if jfReport ?? jf?.last}
      {@const r = jfReport ?? jf.last}
      <p class="tk-sub">{r.dry_run ? "Check" : "Last sync"} {ago(r.at)}{r.dry_run ? " (nothing changed)" : ""}:</p>
      {#if r.error}<p class="tk-error">{r.error}</p>{/if}
      {#each r.pairs ?? [] as p}<p class={p.error || p.failed.length ? "tk-error" : "tk-sub"}>{jfLine(p)}</p>{/each}
    {/if}
  </form>

  <form class="tk-card-box tk-settings" id="downloads" onsubmit={saveLib("dl")}>
    <h2>Downloads</h2>
    <div class="tk-setting"><span>Video quality<span class="tk-sub">The largest at or under it; a bigger one only when a video has nothing smaller. Changes new downloads, not files already here</span></span>
      <select class="tk-input" value={quality ? quality.height : "custom"} onchange={(e) => pickQuality(e.currentTarget.value, quality?.codec ?? "")} data-testid="quality">
        {#each HEIGHTS as h}<option value={h}>{HEIGHT_NAMES[h]}</option>{/each}
        <option value="custom">Custom (yt-dlp options)</option>
      </select></div>
    {#if quality}
      <div class="tk-setting"><span>Codec<span class="tk-sub">A codec chosen here wins over the size: another is taken only when a video has none in it. Largest first takes AV1, then VP9 at the same size. AV1 + Opus is the smallest for the same picture; H.264 + AAC plays everywhere, Safari and old TVs too</span></span>
        <select class="tk-input" value={quality.codec} onchange={(e) => pickQuality(quality.height, e.currentTarget.value)} data-testid="codec">
          <option value="">Largest first (yt-dlp's order)</option>
          <option value="av1">AV1 + Opus first</option>
          <option value="h264">H.264 + AAC first</option>
        </select></div>
    {:else}
      <div class="tk-setting"><span>Format<span class="tk-sub">yt-dlp <code>-f</code>: which streams; <code>/</code> separates fallbacks. Default <code>bv*+ba/b</code></span></span>
        <input class="tk-input tk-wide" bind:value={lib.downloads.format} spellcheck="false" autocapitalize="none" required data-testid="format" /></div>
      {#if /\[codec[!^$*~=<>]/.test(lib.downloads.format)}
        <p class="tk-error" data-testid="codec-warning">yt-dlp has no <code>codec</code> field, so a <code>[codec…]</code> filter never matches and that choice is skipped (TubeArchivist's default string has this). Use <code>vcodec</code>, or pick “AV1 + Opus first” in the simple choices.</p>
      {/if}
      <div class="tk-setting"><span>Sort<span class="tk-sub">yt-dlp <code>-S</code>: which is best, e.g. <code>res:1080,vcodec:av01</code>; empty: yt-dlp's order. <a href="https://github.com/yt-dlp/yt-dlp#sorting-formats" target="_blank" rel="noreferrer">yt-dlp's guide</a></span></span>
        <input class="tk-input tk-wide" bind:value={lib.downloads.format_sort} spellcheck="false" autocapitalize="none" placeholder="yt-dlp's order" data-testid="format-sort" /></div>
      <div class="tk-setting"><span></span><button type="button" class="tk-btn" onclick={() => pickQuality("", "")}>Back to the simple choices</button></div>
    {/if}
    <div class="tk-setting"><span>Long videos<span class="tk-sub">Talks and still pictures take a lot of disk at full resolution. Changes new downloads, not files already here</span></span>
      <select class="tk-input" value={lib.downloads.long_video_minutes} onchange={(e) => (lib.downloads.long_video_minutes = +e.currentTarget.value)} data-testid="long-minutes">
        {#each [...new Set([0, 30, 60, 90, 120, 180, lib.downloads.long_video_minutes])].sort((x, y) => x - y) as m}<option value={m}>{m === 0 ? "Same as the others" : `Over ${m < 60 ? `${m} min` : `${m / 60} h`}`}</option>{/each}
      </select></div>
    {#if lib.downloads.long_video_minutes > 0}
      <div class="tk-setting"><span>Long videos get<span class="tk-sub">The largest at or under it; a bigger one only when there is nothing smaller</span></span>
        <select class="tk-input" value={lib.downloads.long_video_audio_only ? "audio" : String(lib.downloads.long_video_max_height)} data-testid="long-get"
          onchange={(e) => { const v = e.currentTarget.value; lib.downloads.long_video_audio_only = v === "audio"; if (v !== "audio") lib.downloads.long_video_max_height = +v; }}>
          {#each [1440, 1080, 720, 480, 360] as h}<option value={String(h)}>At most {h}p</option>{/each}
          <option value="audio">Only the audio</option>
        </select></div>
    {/if}
    <div class="tk-setting"><span>New videos in the queue<span class="tk-sub">Where a newly added video goes, and so when it is downloaded; videos made "next" come first either way</span></span>
      <select class="tk-input" value={lib.downloads.queue_newest_first ? "top" : "end"} onchange={(e) => (lib.downloads.queue_newest_first = e.currentTarget.value === "top")} data-testid="queue-order">
        <option value="end">At the end (oldest first)</option>
        <option value="top">At the top (newest first)</option>
      </select></div>
    <div class="tk-setting"><span>Pause between requests<span class="tk-sub">Seconds, ±50 %: between two videos and two channel listings</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="3600" value={lib.downloads.pause_seconds} oninput={(e) => (lib.downloads.pause_seconds = +e.currentTarget.value)} /></div>
    <div class="tk-setting"><span>Speed limit<span class="tk-sub">KiB/s; empty: none</span></span>
      <input class="tk-input tk-num" type="number" min="1" value={lib.downloads.rate_limit_kib ?? ""} oninput={(e) => (lib.downloads.rate_limit_kib = e.currentTarget.value === "" ? null : +e.currentTarget.value)} /></div>
    <div class="tk-setting"><span>Throttled below<span class="tk-sub">KiB/s: slower than this, yt-dlp fetches a fresh stream URL; empty: never</span></span>
      <input class="tk-input tk-num" type="number" min="1" value={lib.downloads.throttled_rate_kib ?? ""} oninput={(e) => (lib.downloads.throttled_rate_kib = e.currentTarget.value === "" ? null : +e.currentTarget.value)} /></div>
    <div class="tk-setting"><span>File type<span class="tk-sub">MKV keeps YouTube's streams as they are; MP4 also plays in Safari and on iPhone, where YouTube's best streams may not fit it</span></span>
      <select class="tk-input" value={lib.downloads.container} onchange={(e) => (lib.downloads.container = e.currentTarget.value)} data-testid="container">
        <option value="mkv">MKV (recommended)</option>
        <option value="mp4">MP4</option>
      </select></div>
    <div class="tk-setting"><span>Bundle everything inside the video file too<span class="tk-sub">Subtitles as tracks, title, channel, date, description and thumbnail as tags, and in an MKV the full YouTube metadata as an attachment; the separate files stay</span></span>
      <input type="checkbox" checked={lib.downloads.embed_subtitles && lib.downloads.embed_metadata}
        onchange={(e) => (lib.downloads.embed_subtitles = lib.downloads.embed_metadata = e.currentTarget.checked)} data-testid="bundle" /></div>
    <div class="tk-setting"><span>Other audio languages<span class="tk-sub">Dubs, kept next to the original; this player plays the original, Jellyfin and VLC switch</span></span>
      <select class="tk-input" value={lib.downloads.dubs} onchange={(e) => (lib.downloads.dubs = e.currentTarget.value)} data-testid="dubs">
        <option value="off">None</option>
        <option value="human">Dubs made by people</option>
        <option value="all">All, YouTube's AI dubs too</option>
      </select></div>
    {#if lib.downloads.dubs !== "off"}
      <div class="tk-setting"><span>Only in<span class="tk-sub">Languages, e.g. es, fr; empty: every language</span></span>
        <input class="tk-input" value={lib.downloads.dub_langs.join(", ")} placeholder="every language" onchange={(e) => (lib.downloads.dub_langs = langList(e.currentTarget.value))} /></div>
    {/if}
    <div class="tk-setting"><span>Subtitles written by people<span class="tk-sub">Only in these languages, plus the video's own; e.g. es, en; empty: every one the video has — each language is one request</span></span>
      <input class="tk-input" value={(lib.downloads.subtitle_langs ?? []).join(", ")} placeholder="every language" onchange={(e) => (lib.downloads.subtitle_langs = langList(e.currentTarget.value))} data-testid="sub-langs" /></div>
    <div class="tk-setting"><span>Automatic captions in the video's language</span>
      <input type="checkbox" checked={lib.downloads.auto_captions_original_language} onchange={(e) => (lib.downloads.auto_captions_original_language = e.currentTarget.checked)} /></div>
    <div class="tk-setting"><span>Automatic captions also in<span class="tk-sub">YouTube's translation, where no person wrote one; e.g. es, en, fr — each language is one more request</span></span>
      <input class="tk-input" value={lib.downloads.auto_caption_langs.join(", ")} placeholder="none" onchange={(e) => (lib.downloads.auto_caption_langs = langList(e.currentTarget.value))} data-testid="caption-langs" /></div>
    <div class="tk-setting"><span>PO token provider<span class="tk-sub">A bgutil HTTP server of your own, e.g. the brainicism/bgutil-ytdlp-pot-provider container; the extension's tokens need none</span></span>
      <input class="tk-input" value={lib.downloads.pot_provider_url ?? ""} placeholder="http://bgutil:4416" oninput={(e) => (lib.downloads.pot_provider_url = e.currentTarget.value.trim() || null)} /></div>
    <div class="tk-setting"><span></span><button class="tk-btn primary">Save</button></div>
    {#if msg.dl}<p class={msg.dl.bad ? "tk-error" : "tk-ok"}>{msg.dl.text}</p>{/if}
  </form>
{/if}
{#if session.me?.admin && lib}
  {@const f = lib.files}
  <form class="tk-card-box tk-settings" id="files" onsubmit={saveLib("files")}>
    <h2>Existing files</h2>
    <p class="tk-sub">Brings the videos already kept in line with the Downloads settings above, one file at a time, in the
      background: the file type (an MP4 becomes an MKV when MKV is chosen; an MKV is never made an MP4), everything
      inside when “Bundle everything” is on, and SponsorBlock's segments as chapters, with a <code>.edl</code> skip
      list beside the video for Kodi and mpv. Nothing is re-encoded; each copy is checked before it replaces the
      original. It waits while downloads run and rests between files. <a class="tk-link" href="/background">See how far it is</a>.</p>
    <div class="tk-setting"><span>Update existing files<span class="tk-sub">Off: files stay as they were downloaded.</span></span>
      <input type="checkbox" bind:checked={f.update_existing} aria-label="Update existing files" data-testid="files-on" /></div>
    <div class="tk-setting"><span>Disk traffic, on average<span class="tk-sub">MiB/s, reading and writing counted; the job rests between files to stay under it.</span></span>
      <input class="tk-input tk-num" type="number" min="1" max="2000" bind:value={f.max_mib_per_s} /></div>
    <div class="tk-setting"><span>Keep free<span class="tk-sub">GiB left on the disk after a copy; a file that would go under waits.</span></span>
      <input class="tk-input tk-num" type="number" min="0" max="100000" bind:value={f.reserve_gib} /></div>
    <div class="tk-setting"><span></span><button class="tk-btn primary">Save</button></div>
    {#if msg.files}<p class={msg.files.bad ? "tk-error" : "tk-ok"}>{msg.files.text}</p>{/if}
  </form>
{/if}
{#if session.me?.admin && cookies}
  <form class="tk-card-box tk-settings" id="cookies" onsubmit={saveCookies}>
    <h2>Cookies and PO tokens</h2>
    <p class="tk-sub">When YouTube asks to “confirm you're not a bot”, a browser can vouch for tubekeep. The easiest way is the
      tubekeep browser extension's options: <b>Make PO tokens</b> (YouTube's own code in your browser makes a token whenever
      yt-dlp needs one; with them yt-dlp also gets every format, AV1 and VP9 included) and <b>Send my YouTube cookies</b>.
      Or upload a <code>cookies.txt</code> (Netscape format) here, exported from a private window signed in to a spare account.
      tubekeep uses the cookies only when YouTube asks for a sign-in (age-restricted, members-only or private videos, or that check);
      everything else goes without your account.</p>
    <p class="tk-sub"><b>Why cookies stop working:</b> a browser you keep using renews its YouTube cookies every few minutes,
      and Google then treats any other copy as replaced (“rotated as a security measure”). Cookies from your everyday
      browser therefore go stale on the server soon; tubekeep then sets them aside by itself and goes on without them.
      Cookies that last: open a private window, sign in, export them, then close that window without visiting YouTube
      again. Nothing renews that session but tubekeep, which keeps the copy current.</p>
    {#if pot}
      <div class="tk-setting"><span>PO tokens from a browser: {#if pot.browser_ready}<b>a browser is standing by</b> ({pot.browser_user}){:else}no browser standing by{pot.browser_seen_at ? `, last seen ${ago(new Date(pot.browser_seen_at * 1000).toISOString())}` : ""}{/if}.
        {pot.minted} made since the server started{pot.last_minted_at ? `, the last ${ago(new Date(pot.last_minted_at * 1000).toISOString())}` : ""}.
        {#if pot.last_error}<br /><span class="tk-error">Last problem, {ago(new Date(pot.last_error.at * 1000).toISOString())}: {pot.last_error.message}</span>{/if}</span></div>
    {/if}
    <div class="tk-setting"><span>{#if cookies.present}There is a cookies file, for when YouTube asks for a sign-in: {cookies.youtube_cookies} YouTube cookies, changed {ago(cookies.modified)}.{:else}No cookies file.{/if}</span>
      {#if cookies.present}<span class="tk-inline">
        <button type="button" class="tk-btn" disabled={checking} onclick={checkCookies} title="One request to YouTube: does it treat them as signed in?">{checking ? "Checking…" : "Check"}</button>
        <button type="button" class="tk-btn" onclick={removeCookies}>Remove</button></span>{/if}</div>
    <div class="tk-setting"><span>New file</span>
      <div class="tk-inline"><input type="file" accept=".txt,text/plain" onchange={uploadCookies} />
        <button class="tk-btn primary" disabled={!cookieText}>Save</button></div></div>
    {#if msg.cookies}<p class={msg.cookies.bad ? "tk-error" : "tk-ok"}>{msg.cookies.text}</p>{/if}
  </form>
{/if}
{#if stats}
  <section class="tk-card-box tk-settings" id="library">
    <h2>Library</h2>
    <div class="tk-stats">
      <div><b>{stats.videos}</b>videos</div>
      <div><b>{stats.channels}</b>channels</div>
      <div><b>{stats.shorts}</b>shorts</div>
      <div><b>{stats.live}</b>streams</div>
      <div><b>{stats.gone}</b>gone from YouTube</div>
      <div><b>{hours(stats.seconds)}</b>to watch</div>
      <div><b>{stats.queue_pending}</b>waiting</div>
      <div><b>{stats.queue_failed}</b>failed</div>
    </div>
  </section>
{/if}
<div class="tk-settings-end" bind:this={end} aria-hidden="true"></div>
</div>
</div>
