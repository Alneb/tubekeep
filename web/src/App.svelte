<script>
  // The shell: top bar (search, add, tasks, you), the left column (places, channels), the page, and on a phone the
  // bottom tabs. Signed out → the sign-in page instead.
  import Icon from "./lib/Icon.svelte";
  import Avatar from "./lib/Avatar.svelte";
  import { get, qs } from "./lib/api.js";
  import { go, param, route } from "./lib/router.svelte.js";
  import { loadSession, session } from "./lib/session.svelte.js";
  import { settings, setSetting } from "./lib/settings.svelte.js";
  import { connectTasks, tasks, trouble, unseenProblems } from "./lib/tasks.svelte.js";
  import Home from "./pages/Home.svelte";
  import Library from "./pages/Library.svelte";
  import History from "./pages/History.svelte";
  import Later from "./pages/Later.svelte";
  import Playlists from "./pages/Playlists.svelte";
  import Playlist from "./pages/Playlist.svelte";
  import Channels from "./pages/Channels.svelte";
  import Channel from "./pages/Channel.svelte";
  import Search from "./pages/Search.svelte";
  import Watch from "./pages/Watch.svelte";
  import Downloads from "./pages/Downloads.svelte";
  import Subscriptions from "./pages/Subscriptions.svelte";
  import Settings from "./pages/Settings.svelte";
  import Login from "./pages/Login.svelte";
  import Share from "./pages/Share.svelte";
  import Problems from "./pages/Problems.svelte";
  import Background from "./pages/Background.svelte";
  import Statistics from "./pages/Statistics.svelte";

  loadSession();
  const signedIn = $derived(session.ready && session.me && !session.signedOut);
  let channels = $state([]);
  let channelTotal = $state(0);
  let allShown = $state(false);
  const SHOWN = 7; // channels in the column before "Show more", as on YouTube
  // The column shows the first few channels; every one (a page of 200 at a time, the server's cap) only once
  // "Show more" is open. Hundreds of channels on every page load and every finished download were most of the
  // shell's requests.
  async function loadChannels(all) {
    let out = [];
    for (let n = 1; ; n++) {
      const p = await get(`/channels?page=${n}&size=${all ? 200 : SHOWN}`);
      out = out.concat(p.items);
      channelTotal = p.total;
      if (!all || !p.items.length || out.length >= p.total) return out;
    }
  }
  let stats = $state(null);
  // Re-read after a run brought or removed something, at most once every few seconds: a run reports every item.
  let changed = $state(0);
  let seen = tasks.changes;
  $effect(() => {
    if (tasks.changes === seen) return;
    seen = tasks.changes;
    const calm = setTimeout(() => changed++, 3000);
    return () => clearTimeout(calm);
  });
  $effect(() => {
    if (!signedIn) return;
    connectTasks();
  });
  $effect(() => {
    if (!signedIn) return;
    changed;
    loadChannels(allShown).then((l) => (channels = l), () => {});
    get("/stats").then((s) => (stats = s), () => {});
  });

  // path → [page, props]
  const view = $derived.by(() => {
    const p = route.path;
    let m;
    if (p === "/") return [Home, {}];
    if (p === "/library") return [Library, {}];
    if (p === "/gone") return [Library, { gone: true }];
    if (p === "/history") return [History, {}];
    if (p === "/later") return [Later, {}];
    if (p === "/playlists") return [Playlists, {}];
    if ((m = p.match(/^\/playlist\/([^/]+)$/))) return [Playlist, { id: decodeURIComponent(m[1]) }];
    if (p === "/channels") return [Channels, {}];
    if ((m = p.match(/^\/channel\/([^/]+)$/))) return [Channel, { id: decodeURIComponent(m[1]) }];
    if ((m = p.match(/^\/watch\/([\w-]{11})$/))) return [Watch, { id: m[1] }];
    if (p === "/search") return [Search, {}];
    if (p === "/downloads") return [Downloads, {}];
    if (p === "/subscriptions") return [Subscriptions, {}];
    if (p === "/settings") return [Settings, {}];
    if (p === "/share") return [Share, {}];
    if (p === "/problems") return [Problems, {}];
    if (p === "/background") return [Background, {}];
    if (p === "/statistics") return [Statistics, {}];
    return [null, {}];
  });

  const places = $derived([
    ["home", "Home", "/", null],
    ["library", "Library", "/library", stats?.videos],
    ["channels", "Channels", "/channels", stats?.channels],
    ["subs", "Subscriptions", "/subscriptions", null, "Subs"],
    ["list", "Playlists", "/playlists", null],
    ["clock", "Watch later", "/later", null, "Later"],
    ["history", "History", "/history", null],
    ["gone", "Gone from YouTube", "/gone", stats?.gone || null, "Gone"],
    ["download", "Downloads", "/downloads", stats ? stats.queue_pending + stats.queue_failed || null : null],
    ["tasks", "Background", "/background", null, "Jobs"],
    ["sliders", "Statistics", "/statistics", null, "Stats"],
    ["settings", "Settings", "/settings", null],
  ]);
  const here = (href) => (href === "/" ? route.path === "/" : route.path.startsWith(href));

  let q = $state("");
  let box = $state();
  $effect(() => {
    if (route.path === "/search") q = param("q") || "";
  });
  function search(e) {
    e.preventDefault();
    open = false;
    if (q.trim()) go(`/search${qs({ q: q.trim() })}`);
  }

  // Suggestions while typing: channels and titles, a quarter second after the last key.
  let sug = $state({ channels: [], videos: [] });
  let open = $state(false);
  let timer;
  function typed() {
    open = true;
    clearTimeout(timer);
    const text = q.trim();
    if (text.length < 2) {
      sug = { channels: [], videos: [] };
      return;
    }
    timer = setTimeout(async () => {
      try {
        const r = await get(`/suggest${qs({ q: text })}`);
        if (q.trim() === text) sug = r;
      } catch {
        sug = { channels: [], videos: [] };
      }
    }, 250);
  }
  function choose(href) {
    open = false;
    go(href);
  }
  const showSug = $derived(open && (sug.channels.length > 0 || sug.videos.length > 0));
  function keys(e) {
    if (e.key === "Escape") drawer = false;
    const t = e.target;
    if (e.key === "/" && !(t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement || t.isContentEditable)) {
      e.preventDefault();
      box?.focus();
    }
  }
  // On a phone the left column is hidden (the bottom tabs hold the main places): the menu button slides it in.
  const phone = matchMedia("(max-width: 860px)");
  let drawer = $state(false);
  const menu = () => (phone.matches ? (drawer = !drawer) : setSetting("navCollapsed", !settings.navCollapsed));
  $effect(() => {
    route.path;
    drawer = false;
  });
  $effect(() => {
    const off = () => (drawer = false);
    phone.addEventListener("change", off);
    return () => phone.removeEventListener("change", off);
  });
  const running = $derived(!!tasks.status?.running);
  // Anything that failed without a place on its page to say so (a click whose error nobody caught) is said here,
  // instead of nothing at all.
  let oops = $state(null);
  let oopsTimer;
  function unhandled(e) {
    const err = e.reason ?? e.error;
    if (!err) return;
    oops = err.message || String(err);
    clearTimeout(oopsTimer);
    oopsTimer = setTimeout(() => (oops = null), 12000);
  }
  // A stopped runner is said on every page (administrators can fix it), until dismissed or something new happens.
  const stuck = $derived(trouble(tasks.status));
  const unseen = $derived(unseenProblems(tasks.status));
  let dismissed = $state(localStorage.getItem("tubekeep-dismissed-trouble"));
  function dismiss() {
    dismissed = stuck?.key ?? null;
    if (dismissed) localStorage.setItem("tubekeep-dismissed-trouble", dismissed);
  }
</script>

<svelte:window onkeydown={keys} onunhandledrejection={unhandled} />
{#if oops}
  <div class="tk-toast" role="alert"><span class="tk-grow">Something failed: {oops}</span><button class="tk-icon-btn" aria-label="Dismiss" onclick={() => (oops = null)}><Icon name="x" size={16} /></button></div>
{/if}

{#if !session.ready}
  <div class="tk-splash"><span role="status">Loading…</span></div>
{:else if session.error && !session.me}
  <div class="tk-login"><p class="tk-error">{session.error}</p><button class="tk-btn" onclick={() => location.reload()}>Try again</button></div>
{:else if !signedIn}
  <Login />
{:else}
  <div class="tk-app" class:collapsed={settings.navCollapsed && !drawer} class:drawer>
    <header class="tk-top">
      <div class="tk-brand">
        <button class="tk-icon-btn" aria-label="Menu" aria-expanded={drawer} onclick={menu}><Icon name="menu" /></button>
        <a href="/" class="tk-home"><span class="tk-logo"><svg width="10" height="10" viewBox="0 0 10 10"><path d="M2 1l7 4-7 4z" fill="currentColor" /></svg></span>tubekeep</a>
      </div>
      <form class="tk-search" onsubmit={search} role="search">
        <Icon name="search" size={16} />
        <input bind:this={box} bind:value={q} oninput={typed} onfocus={() => (open = true)} onblur={() => (open = false)}
          onkeydown={(e) => e.key === "Escape" && (open = false)} placeholder="Search the library and channels" aria-label="Search" autocomplete="off" />
        <span class="tk-kbd">/</span>
        {#if showSug}
          <ul class="tk-suggest" role="listbox">
            {#each sug.channels as c (c.id)}
              <li role="option" aria-selected="false"><button type="button" onmousedown={(e) => { e.preventDefault(); choose(`/channel/${encodeURIComponent(c.id)}`); }}><Icon name="channels" size={14} />{c.name}</button></li>
            {/each}
            {#each sug.videos as v (v.id)}
              <li role="option" aria-selected="false"><button type="button" onmousedown={(e) => { e.preventDefault(); choose(`/watch/${v.id}`); }}><Icon name="play" size={14} />{v.name}</button></li>
            {/each}
          </ul>
        {/if}
      </form>
      <div class="tk-actions">
        <a class="tk-btn primary" href="/downloads#add"><Icon name="plus" size={16} /> Add</a>
        <a class="tk-icon-btn" href="/search" aria-label="Search" data-phone><Icon name="search" /></a>
        <a class="tk-icon-btn" href="/downloads" aria-label="Downloads" title={running ? "Something is running" : stuck ? stuck.title : "Downloads"}>
          <Icon name="tasks" />{#if running}<span class="tk-badge tk-spin">•</span>{:else if stuck}<span class="tk-badge tk-bad" title={stuck.title}>!</span>{/if}
        </a>
        {#if session.me.admin && unseen}
          <a class="tk-icon-btn" href="/problems" aria-label={`${unseen} new problems`} title={`${unseen} new ${unseen === 1 ? "problem" : "problems"} in the background`}>
            <Icon name="alert" /><span class="tk-badge tk-bad">{unseen > 99 ? "99+" : unseen}</span>
          </a>
        {/if}
        <a class="tk-icon-btn" href="/settings" aria-label="Settings" title={session.me.name}><Avatar id={session.me.name} name={session.me.name} size={30} /></a>
      </div>
    </header>

    {#if drawer}<div class="tk-drawer-back" role="presentation" onclick={() => (drawer = false)}></div>{/if}
    <nav class="tk-nav">
      {#each places as [icon, label, href, count, short]}
        <a {href} class:on={here(href)} title={label}><Icon name={icon} /><span class="label">{label}</span><span class="short">{short ?? label}</span>{#if count}<span class="count">{count}</span>{/if}</a>
      {/each}
      {#if channels.length}
        <div class="chans">
        <hr />
        <h6>Channels</h6>
        {#each allShown ? channels : channels.slice(0, SHOWN) as c (c.id)}
          <a href={`/channel/${c.id}`} class:on={route.path === `/channel/${c.id}`} title={c.name}><Avatar id={c.id} name={c.name} size={22} /><span class="label">{c.name}</span></a>
        {/each}
        {#if channelTotal > SHOWN}
          <button class="tk-nav-more" onclick={() => (allShown = !allShown)}>
            <Icon name={allShown ? "up" : "down"} /><span class="label">{allShown ? "Show fewer" : `Show ${channelTotal - SHOWN} more`}</span></button>
        {/if}
        </div>
      {/if}
    </nav>

    <main class="tk-main">
      <div class="tk-content">
        {#if stuck && session.me.admin && dismissed !== stuck.key && !here("/downloads")}
          <div class="tk-alert tk-alert-bar" role="alert">
            <span class="tk-grow"><strong>{stuck.title}:</strong> {stuck.text}</span>
            <a class="tk-btn" href="/downloads">Details</a>
            <button class="tk-icon-btn" aria-label="Dismiss" title="Dismiss" onclick={dismiss}><Icon name="x" size={16} /></button>
          </div>
        {/if}
        {#if view[0]}
          {@const Page = view[0]}
          <Page {...view[1]} />
        {:else}
          <p class="tk-empty">No such page. <a class="tk-link" href="/">Home</a></p>
        {/if}
      </div>
    </main>

    <nav class="tk-tabs">
      <a href="/" class:on={route.path === "/"}><Icon name="home" /><span>Home</span></a>
      <a href="/library" class:on={here("/library")}><Icon name="library" /><span>Library</span></a>
      <a href="/downloads#add" class="add" aria-label="Add videos"><span class="b"><Icon name="plus" /></span></a>
      <a href="/channels" class:on={here("/channel")}><Icon name="channels" /><span>Channels</span></a>
      <a href="/downloads" class:on={here("/downloads")}><Icon name="download" /><span>Queue</span></a>
    </nav>
  </div>
{/if}
