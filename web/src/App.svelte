<script>
  // The frame: the bar on top (search, add, tasks, you), the places and channels at the side (or the places in the bar,
  // by choice), and the page. On a phone the page is alone with the main places as tabs under it; its heading
  // (lib/Head.svelte) has the search and the menu. Signed out: the sign-in page instead.
  import Icon from "./lib/Icon.svelte";
  import Avatar from "./lib/Avatar.svelte";
  import { untrack } from "svelte";
  import { get, qs } from "./lib/api.js";
  import Dialogs from "./lib/Dialogs.svelte";
  import Edit from "./lib/Edit.svelte";
  import { editing } from "./lib/edit.svelte.js";
  import { VIDEO_ID } from "./lib/own.js";
  import VideoMenu from "./lib/VideoMenu.svelte";
  import { shell, toggleMenu } from "./lib/shell.svelte.js";
  import { now } from "./lib/player/now.svelte.js";
  import { duration } from "./lib/format.js";
  import { go, param, route } from "./lib/router.svelte.js";
  import { loadSession, session } from "./lib/session.svelte.js";
  import { settings } from "./lib/settings.svelte.js";
  import { connectTasks, tasks, trouble, unseenProblems } from "./lib/tasks.svelte.js";
  import Head from "./lib/Head.svelte";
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
  import AddOwn from "./pages/AddOwn.svelte";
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

  const WATCH = new RegExp(`^/watch/(${VIDEO_ID})$`);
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
    if (WATCH.test(p)) return [Watch, {}]; // drawn below, from `watch`
    if (p === "/search") return [Search, {}];
    if (p === "/add") return [AddOwn, {}];
    if (p === "/downloads") return [Downloads, {}];
    if (p === "/subscriptions") return [Subscriptions, {}];
    if (p === "/settings") return [Settings, {}];
    if (p === "/share") return [Share, {}];
    if (p === "/problems") return [Problems, {}];
    if (p === "/background") return [Background, {}];
    if (p === "/statistics") return [Statistics, {}];
    return [null, {}];
  });

  // The video open: the page's own, and on a phone still there on the other pages while it plays (or until its strip
  // is closed), so the sound goes on while one looks around.
  let watch = $state(null); // { id, list, start }
  const watching = $derived(view[0] === Watch);
  let was = false; // on the watch page a moment ago
  $effect.pre(() => {
    const on = watching;
    if (on) {
      const t = Number(param("t"));
      watch = { id: route.path.slice(7), list: param("list"), start: Number.isFinite(t) && t > 0 ? t : null };
    } else if (was && !untrack(() => shell.phone && now.playing)) watch = null;
    was = on;
  });
  const watchHref = (w) => `/watch/${w.id}${w.list ? qs({ list: w.list }) : ""}`;
  const open1 = (w) => (watching ? go(watchHref(w)) : (watch = { start: null, ...w }));

  const places = $derived([
    ["home", "Home", "/", null],
    ["library", "Library", "/library", stats?.videos],
    ["channels", "Channels", "/channels", stats?.channels],
    ["subs", "Subscriptions", "/subscriptions", null, "Subs"],
    ["list", "Playlists", "/playlists", null],
    ["clock", "Watch later", "/later", null, "Later"],
    ["history", "History", "/history", null],
    ["gone", "Gone from YouTube", "/gone", stats?.gone || null, "Gone"],
  ]);
  const tools = $derived([
    ["download", "Downloads", "/downloads", stats ? stats.queue_pending + stats.queue_failed || null : null],
    ["tasks", "Background", "/background", null, "Jobs"],
    ["chart", "Statistics", "/statistics", null, "Stats"],
    ["settings", "Settings", "/settings", null],
  ]);
  const queued = $derived(stats ? stats.queue_pending + stats.queue_failed : 0);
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
    if (e.key === "Escape") shell.drawer = false;
    const t = e.target;
    if (e.key === "/" && !(t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement || t.isContentEditable)) {
      e.preventDefault();
      box?.focus();
    }
  }
  $effect(() => {
    route.n;
    shell.drawer = false;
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
  <div class="tk-login"><div class="box"><h1>tubekeep</h1><p class="tk-error">{session.error}</p><button class="tk-btn primary" onclick={() => location.reload()}>Try again</button></div></div>
{:else if !signedIn}
  <Login />
{:else}
  {#snippet logo()}<span class="tk-logo"><Icon name="mark" size={12} /></span>{/snippet}
  {#snippet place([icon, label, href, count, short])}
    <a {href} class:on={here(href)} aria-current={here(href) ? "page" : undefined} title={settings.navCollapsed ? label : undefined}><span class="ico"><Icon name={icon} size={19} />{#if icon === "download" && running}<span class="tk-badge dot tk-spin" title="Something is running"></span>{:else if icon === "download" && stuck}<span class="tk-badge tk-bad" title={stuck.title}>!</span>{/if}</span><span class="label">{label}</span><span class="short">{short ?? label}</span>{#if count}<span class="count">{count.toLocaleString()}</span>{/if}</a>
  {/snippet}
  <div class="tk-app" class:bar={settings.layout === "top"} class:collapsed={settings.layout === "side" && settings.navCollapsed && !shell.drawer} class:drawer={shell.drawer}>
    <header class="tk-top ground">
      <div class="tk-brand">
        <button class="tk-icon-btn" aria-label="Menu" aria-expanded={settings.layout === "top" ? shell.drawer : !settings.navCollapsed} onclick={toggleMenu}><Icon name="menu" size={20} /></button>
        <a href="/" class="tk-home" aria-label="tubekeep, home">{@render logo()}{#if settings.layout === "top" || !settings.navCollapsed}<span class="name">tubekeep</span>{/if}</a>
      </div>
      {#if settings.layout === "top"}
        <nav class="tk-places" aria-label="Places">{#each places as [, label, href, , short]}<a {href} class:on={here(href)} aria-current={here(href) ? "page" : undefined}>{short === "Gone" ? short : label}</a>{/each}</nav>
      {/if}
      <form class="tk-search" onsubmit={search} role="search">
        <Icon name="search" size={18} />
        <input bind:this={box} bind:value={q} oninput={typed} onfocus={() => (open = true)} onblur={() => (open = false)}
          onkeydown={(e) => e.key === "Escape" && (open = false)} placeholder={settings.layout === "top" ? "Search" : "Search the library and channels"} aria-label="Search the library and channels" autocomplete="off" />
        <span class="tk-kbd">/</span>
        {#if showSug}
          <ul class="tk-suggest" role="listbox">
            {#each sug.channels as c (c.id)}
              <li role="option" aria-selected="false"><button type="button" onmousedown={(e) => { e.preventDefault(); choose(`/channel/${encodeURIComponent(c.id)}`); }}><Avatar id={c.id} name={c.name} size={22} /><span>{c.name}</span></button></li>
            {/each}
            {#each sug.videos as v (v.id)}
              <li role="option" aria-selected="false"><button type="button" onmousedown={(e) => { e.preventDefault(); choose(`/watch/${v.id}`); }}><Icon name="play" size={16} /><span>{v.name}</span></button></li>
            {/each}
          </ul>
        {/if}
      </form>
      <div class="tk-actions">
        <a class="tk-btn primary" href="/downloads#add"><Icon name="plus" size={18} />Add</a>
        {#if settings.layout === "top"}<a class="tk-icon-btn" href="/downloads" aria-label="Downloads" title={running ? "Something is running" : stuck ? stuck.title : "Downloads"}>
          <Icon name="download" size={20} />{#if running}<span class="tk-badge dot tk-spin"></span>{:else if stuck}<span class="tk-badge tk-bad" title={stuck.title}>!</span>{/if}
        </a>{/if}
        {#if session.me.admin && unseen}
          <a class="tk-icon-btn" href="/problems" aria-label={`${unseen} new problems`} title={`${unseen} new ${unseen === 1 ? "problem" : "problems"} in the background`}>
            <Icon name="alert" size={20} /><span class="tk-badge tk-bad">{unseen > 99 ? "99+" : unseen}</span>
          </a>
        {/if}
        <a class="tk-icon-btn" href="/settings" aria-label="Settings" title={session.me.name}><Avatar id={session.me.name} name={session.me.name} size={30} /></a>
      </div>
    </header>

    {#if shell.drawer}<div class="tk-drawer-back" role="presentation" onclick={() => (shell.drawer = false)}></div>{/if}
    <nav class="tk-nav ground" aria-label="Menu">
      <div class="tk-nav-brand"><button class="tk-icon-btn" aria-label="Close the menu" onclick={() => (shell.drawer = false)}><Icon name="menu" size={20} /></button><a href="/">{@render logo()}tubekeep</a></div>
      {#each places as p}{@render place(p)}{/each}
      <hr />
      {#each tools as p}{@render place(p)}{/each}
      {#if channels.length}
        <div class="chans">
        <h6>Channels</h6>
        {#each allShown ? channels : channels.slice(0, SHOWN) as c (c.id)}
          <a href={`/channel/${c.id}`} class:on={route.path === `/channel/${c.id}`} title={c.name}><Avatar id={c.id} name={c.name} size={24} /><span class="label">{c.name}</span></a>
        {/each}
        {#if channelTotal > SHOWN}
          <button class="tk-nav-more" onclick={() => (allShown = !allShown)}>
            <Icon name={allShown ? "up" : "down"} size={19} /><span class="label">{allShown ? "Show fewer" : `Show ${channelTotal - SHOWN} more`}</span></button>
        {/if}
        </div>
      {/if}
    </nav>

    <main class="tk-main" class:watching>
      <div class="tk-content">
        {#if stuck && session.me.admin && dismissed !== stuck.key && !here("/downloads")}
          <div class="tk-alert tk-alert-bar" role="alert">
            <span class="tk-grow"><strong>{stuck.title}:</strong> {stuck.text}</span>
            <a class="tk-btn small" href="/downloads">Details</a>
            <button class="tk-icon-btn" aria-label="Dismiss" title="Dismiss" onclick={dismiss}><Icon name="x" size={18} /></button>
          </div>
        {/if}
        {#if watch}<div hidden={!watching}><Watch {...watch} away={!watching} onopen={open1} /></div>{/if}
        {#if watching}
          <!-- drawn above -->
        {:else if view[0]}
          {@const Page = view[0]}
          <!-- another channel or playlist is another page: nothing said about the one before stays -->
          {#key view[1].id}<Page {...view[1]} />{/key}
        {:else}
          <Head title="No such page" />
          <p class="tk-empty"><Icon name="search" size={34} />There is nothing at this address. <a class="tk-btn" href="/">Home</a></p>
        {/if}
      </div>
    </main>

    {#if watch && !watching && now.video}
      <div class="tk-strip ground">
        <a class="what" href={watchHref(watch)}><img src={`${now.video.thumb_url}?w=320`} alt="" /><span><b>{now.video.title}</b><small>{now.video.channel_name} · {duration(now.time)} / {duration(now.duration)}</small></span></a>
        <button class="tk-icon-btn" aria-label={now.playing ? "Pause" : "Play"} onclick={() => now.toggle?.()}><Icon name={now.playing ? "pause" : "mark"} size={24} /></button>
        <button class="tk-icon-btn" aria-label="Close the video" onclick={() => (watch = null)}><Icon name="x" size={22} /></button>
        <div class="at"><i style:width={`${now.duration ? (100 * now.time) / now.duration : 0}%`}></i></div>
      </div>
    {/if}
    <nav class="tk-tabs ground" aria-label="Main places">
      <a href="/" class:on={route.path === "/"}><span><Icon name="home" size={23} /></span>Home</a>
      <a href="/library" class:on={here("/library")}><span><Icon name="library" size={23} /></span>Library</a>
      <a href="/downloads#add"><span><Icon name="plus" size={23} /></span>Add</a>
      <a href="/channels" class:on={here("/channel")}><span><Icon name="channels" size={23} /></span>Channels</a>
      <a href="/downloads" class:on={here("/downloads")}><span><Icon name="download" size={23} />{#if running}<span class="tk-badge dot tk-spin"></span>{:else if queued}<span class="tk-badge">{queued > 99 ? "99+" : queued}</span>{/if}</span>Queue</a>
    </nav>
  </div>
  <VideoMenu />
  {#if editing.open}{#key editing.open}<Edit />{/key}{/if}
{/if}
<Dialogs />
