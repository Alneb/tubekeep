<script>
  // Full results for the top bar's query, in TubeArchivist's syntax (video:, channel:, key:value …).
  import { get, qs } from "../lib/api.js";
  import { go, param, route } from "../lib/router.svelte.js";
  import Head from "../lib/Head.svelte";
  import Avatar from "../lib/Avatar.svelte";
  import Icon from "../lib/Icon.svelte";
  import VideoList from "../lib/VideoList.svelte";
  import { count, duration } from "../lib/format.js";

  const q = $derived((route.search, param("q") || ""));
  let input = $state("");
  $effect(() => {
    input = q;
  });
  let channels = $state(null);
  let playlists = $state(null);
  let videosAsked = $state(true); // false when the scope has no videos (channel:, playlist:, full:)
  // full:: subtitle lines, more pages on request.
  let lines = $state(null);
  let linesPage = 1;
  async function moreLines() {
    const r = await get(`/search${qs({ q, page: linesPage + 1, size: 48 })}`);
    linesPage += 1;
    lines = { ...r.transcripts, items: [...lines.items, ...r.transcripts.items] };
  }
  let notes = $state([]);
  let total = $state(null);
  let help = $state(false);
  function first(r) {
    channels = r.channels;
    playlists = r.playlists;
    lines = r.transcripts;
    linesPage = 1;
    videosAsked = r.videos != null;
    notes = r.notes;
  }
</script>

<Head title="Search" />
<form class="tk-search-page" role="search" onsubmit={(e) => (e.preventDefault(), go(`/search${qs({ q: input.trim() })}`))}>
  <!-- svelte-ignore a11y_autofocus -->
  <input class="tk-input" bind:value={input} placeholder="A title, a channel, words that are said" aria-label="Search" enterkeyhint="search" autofocus={!q} />
  <button class="tk-btn primary">Search</button>
  <button type="button" class="tk-btn" class:on={help} aria-expanded={help} onclick={() => (help = !help)}>Syntax</button>
</form>
{#if help}
  <div class="tk-card-box tk-syntax">
    <p>Start with a scope: <code>video:</code>, <code>channel:</code>, <code>playlist:</code> or <code>full:</code> (what is said: the subtitles; no scope: videos and channels).</p>
    <p><code>full:</code> takes <code>lang:en</code>, <code>source:manual|auto</code> and <code>channel:</code>; a line opens the video at that moment.</p>
    <p>Then <code>key:value</code>: <code>channel:</code> and <code>active:yes|no</code> for videos (<code>no</code> = gone from YouTube); <code>subscribed:yes|no</code> for channels. A key takes the words after it: <code>video: rust channel:linus tech tips</code>.</p>
    <p>Every word must be found. In videos a word also finds longer ones it starts (<code>elephant</code> finds “elephants”); channel and playlist names match any part.</p>
  </div>
{/if}
{#if q}
  {#each notes as n}<p class="tk-note">Not used: {n}</p>{/each}
  {#if channels?.items.length}
    <section class="tk-section">
      <div class="tk-section-head"><h2>Channels</h2><span class="n">{channels.total}</span></div>
      <div class="tk-channels">
        {#each channels.items as c (c.id)}
          <a class="tk-channel" href={`/channel/${c.id}`}><Avatar id={c.id} name={c.name} size={56} /><div><div class="name">{c.name}</div><div class="tk-sub">{count(c.videos, "video")}</div></div></a>
        {/each}
      </div>
    </section>
  {/if}
  {#if lines}
    <section class="tk-section">
      <div class="tk-section-head"><h2>In what is said</h2><span class="n">{count(lines.total, "line")}</span></div>
      {#if !lines.items.length}<p class="tk-empty small">No subtitle line matches.</p>{/if}
      <ul class="tk-lines">
        {#each lines.items as l, i (i)}
          <li><a href={`/watch/${l.video.id}?t=${Math.floor(l.start_s)}`}>
            <img src={`${l.video.thumb_url}?w=320`} srcset={`${l.video.thumb_url}?w=320 320w, ${l.video.thumb_url}?w=640 640w`} sizes="360px" alt="" loading="lazy" decoding="async" />
            <span class="t">{duration(l.start_s)}</span>
            <span class="text"><span class="line">{l.text}</span><span class="tk-sub">{l.video.title} · {l.video.channel_name}{l.auto ? " · automatic captions" : ""}{l.lang ? ` · ${l.lang}` : ""}</span></span>
          </a></li>
        {/each}
      </ul>
      {#if lines.items.length < lines.total}<button class="tk-btn" onclick={moreLines}>More lines</button>{/if}
    </section>
  {/if}
  {#if playlists}
    <section class="tk-section">
      <div class="tk-section-head"><h2>Playlists</h2><span class="n">{playlists.total}</span></div>
      {#if !playlists.items.length}<p class="tk-empty small">No playlist matches.</p>{/if}
      <div class="tk-channels">
        {#each playlists.items as p (p.id)}
          <a class="tk-channel" href={`/playlist/${encodeURIComponent(p.id)}`}><span class="tk-avatar tk-pl-icon"><Icon name="list" size={20} /></span><div><div class="name">{p.title}</div><div class="tk-sub">{p.mine ? "Yours" : p.channel_name || "YouTube playlist"} · {count(p.items, "video")}</div></div></a>
        {/each}
      </div>
    </section>
  {/if}
  <section class="tk-section" hidden={!videosAsked}>
    <div class="tk-section-head"><h2>Videos</h2>{#if total !== null}<span class="n">{total.toLocaleString()}</span>{/if}</div>
    <VideoList path={`/search${qs({ q })}`} pick={(r) => r.videos ?? { items: [], total: 0, page: 1 }} onfirst={first} bind:total icon="search" empty="No video matches. Every word must be found: try fewer of them." />
  </section>
{:else}
  <p class="tk-empty"><Icon name="search" size={34} /><span>Search the titles and channels, or start with <b>full:</b> to search what is said in the videos.</span></p>
{/if}
