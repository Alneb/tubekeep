<script>
  // The watch page: tubekeep's player (lib/player/), then the title, actions, the description with live
  // timestamps and the chapters, and tabs for comments and the transcript. The side column has the live chat
  // replay (streams) and more from the channel, with "autoplay the next one". Theater mode puts the player
  // across the whole width; on a phone everything is one column.
  import { api, del, get, post, put } from "../lib/api.js";
  import { go, param, route } from "../lib/router.svelte.js";
  import { session } from "../lib/session.svelte.js";
  import { setSetting, settings } from "../lib/settings.svelte.js";
  import Avatar from "../lib/Avatar.svelte";
  import Icon from "../lib/Icon.svelte";
  import VideoCard from "../lib/VideoCard.svelte";
  import Player from "../lib/player/Player.svelte";
  import Rich from "../lib/watch/Rich.svelte";
  import Comments from "../lib/watch/Comments.svelte";
  import LiveChat from "../lib/watch/LiveChat.svelte";
  import Transcript from "../lib/watch/Transcript.svelte";
  import { ago, availabilityText, count, duration, isGone } from "../lib/format.js";
  import { lines as fileLines, summary as fileSummary } from "../lib/mediainfo.js";
  import { changeText as sbChangeText } from "../lib/player/sponsorblock.js";

  // readonly: a share link's page (Shared.svelte): the same page, without anything that saves or leads elsewhere.
  let { id, readonly = false } = $props();
  // Videos played in this tab, so "next" never goes back to one (two videos would take turns forever).
  const played = (globalThis.__tkPlayed ??= new Set());
  let v = $state(null);
  let timeline = $state({ chapters: [], heatmap: [] });
  let more = $state([]);
  let moreMine = $state({}); // the user's state for the side column: watched ones are not "next"
  let error = $state(null);
  let player = $state();
  let time = $state(0);
  let open = $state(false);
  let file = $state(null); // what the media file holds (ffprobe), or { error }
  let tab = $state("comments");
  let confirming = $state(false);
  let ignore = $state(false);
  let busy = $state(false);
  // Opened from a playlist (`?list=`): its entries in the side column, and "next" follows it.
  let pl = $state(null);
  const list = $derived((route.search, param("list")));
  // `?t=83` (a transcript hit, a shared moment): start there instead of the saved position.
  const startAt = $derived.by(() => {
    route.search;
    const t = Number(param("t"));
    return Number.isFinite(t) && t > 0 ? t : null;
  });
  // The Save menu: the user's own playlists, ticked when they hold this video.
  let saving = $state(false);
  let saveBox = $state();
  let mine = $state([]);
  let newTitle = $state("");

  $effect(() => {
    const want = id;
    v = null;
    error = null;
    time = 0;
    open = false;
    timeline = { chapters: [], heatmap: [] };
    more = [];
    moreMine = {};
    played.add(want);
    get(`/videos/${want}`).then(
      (x) => {
        if (want !== id) return;
        v = x;
        tab = x.has_comments ? "comments" : x.subtitles.length ? "transcript" : "comments";
        get(`/videos/${want}/timeline`).then((t) => want === id && (timeline = t), () => {});
        file = null;
        if (readonly) return;
        if (x.media_url) get(`/videos/${want}/file`).then((f) => want === id && (file = f), (e) => want === id && (file = { error: e.message }));
        get(`/videos?channel=${x.channel_id}&size=13`).then(async (p) => {
          if (want !== id) return;
          more = p.items.filter((i) => i.id !== want).slice(0, 12);
          if (more.length) moreMine = await get(`/mine?ids=${more.map((m) => m.id).join(",")}`).catch(() => ({}));
        }, () => {});
      },
      (e) => (error = e.message),
    );
  });

  $effect(() => {
    const want = readonly ? null : list;
    if (!want) return void (pl = null);
    if (pl?.id === want) return;
    get(`/playlists/${encodeURIComponent(want)}`).then((x) => want === list && (pl = x), () => (pl = null));
  });
  const here = $derived(pl ? pl.entries.findIndex((e) => e.id === id) : -1);
  const plNext = $derived(pl && here >= 0 ? (pl.entries.slice(here + 1).find((e) => e.card)?.card ?? null) : null);
  // Outside a playlist: the first one of the channel not watched and not played in this tab.
  const fresh = $derived(more.find((m) => !moreMine[m.id]?.watched_at && !played.has(m.id)) ?? null);
  const next = $derived(pl && here >= 0 ? plNext : fresh);
  const nextHref = (n) => (pl && here >= 0 ? `/watch/${n.id}?list=${encodeURIComponent(pl.id)}` : `/watch/${n.id}`);

  // A button's request failed: say so above the page instead of nothing happening.
  const safe = (fn) => async (...a) => {
    error = null;
    try {
      await fn(...a);
    } catch (e) {
      error = e.message;
    }
  };

  const openSave = safe(async function () {
    saving = !saving;
    if (saving) mine = (await get("/playlists")).filter((p) => p.mine);
  });
  const holds = (p) => v.playlists.some((x) => x.id === p.id);
  const toggleIn = safe(async function (p) {
    const cur = await get(`/playlists/${encodeURIComponent(p.id)}`);
    const ids = cur.entries.map((e) => e.id);
    const now = ids.includes(v.id) ? ids.filter((x) => x !== v.id) : [...ids, v.id];
    await put(`/playlists/${encodeURIComponent(p.id)}/items`, { videos: now });
    v.playlists = now.includes(v.id) ? [...v.playlists, { id: p.id, title: p.title }] : v.playlists.filter((x) => x.id !== p.id);
  });
  const saveToNew = safe(async function (e) {
    e.preventDefault();
    if (!newTitle.trim()) return;
    const r = await post("/playlists", { title: newTitle.trim(), videos: [v.id] });
    v.playlists = [...v.playlists, { id: r.id, title: newTitle.trim() }];
    mine = [...mine, { id: r.id, title: newTitle.trim(), mine: true }];
    newTitle = "";
  });
  const seek = (t) => {
    player?.seek(t);
    document.querySelector(".tk-main")?.scrollTo({ top: 0, behavior: "smooth" });
  };

  async function saveProgress(t, vid) {
    const r = await api("POST", `/videos/${vid}/progress`, { position_s: t }, { keepalive: true });
    if (r?.watched && v?.id === vid && !v.me.watched_at) v.me.watched_at = new Date().toISOString();
  }

  const toggleWatched = safe(async function () {
    const watched = !v.me.watched_at;
    await put(`/videos/${v.id}/watched`, { watched });
    v.me.watched_at = watched ? new Date().toISOString() : null;
    if (!watched) v.me.position_s = 0;
  });

  // The next nightly refresh takes queued videos first (administrators: it asks YouTube).
  const toggleQueued = safe(async function () {
    const queued = !v.refresh.queued;
    await put(`/videos/${v.id}/refresh`, { queued });
    v.refresh.queued = queued;
  });

  // A share link (administrators): a public page of this video only, no sign-in (Settings → Sharing).
  let shared = $state(null);
  const share = safe(async function () {
    const days = prompt("Share link: a public page of this video, no sign-in needed.\nDays until it stops working (empty: until you remove it):", "30");
    if (days === null) return;
    const l = await post("/shares", { target: v.id, expires_days: days.trim() ? +days : null });
    shared = location.origin + l.path;
    await navigator.clipboard?.writeText(shared).catch(() => {});
    if (!l.working) alert("The link is made, but public pages are off (or this video is never public): turn them on in Settings → Sharing.");
  });

  const toggleLater = safe(async function () {
    const later = !v.later;
    await put(`/videos/${v.id}/later`, { later });
    v.later = later;
  });


  async function remove() {
    busy = true;
    try {
      await del(`/videos/${v.id}${ignore ? "?ignore=true" : ""}`);
      go("/", { replace: true });
    } catch (e) {
      error = e.message;
      confirming = false;
    } finally {
      busy = false;
    }
  }
</script>

<svelte:window onpointerdown={(e) => saving && !saveBox?.contains(e.target) && (saving = false)} onkeydown={(e) => { if (e.key === "Escape") saving = confirming = false; }} />

{#if error}
  <p class="tk-error">{error}</p>
{/if}
{#if v}
  <div class="tk-watch" class:theater={settings.theater}>
    <div class="tk-watch-player">
      {#if v.media_url}
        {#key v.id}
          <Player bind:this={player} bind:time {v} start={startAt} chapters={timeline.chapters} heatmap={timeline.heatmap} onprogress={readonly ? undefined : saveProgress}
            {next} onnext={() => next && go(nextHref(next))} onended={() => settings.autoplay && next && go(nextHref(next))} />
        {/key}
      {:else}
        <div class="tk-pl"><div class="tk-nofile">The file of this video is missing; only its metadata is kept.</div></div>
      {/if}
    </div>

    <div class="tk-watch-main">
      <h1 class="tk-watch-title">{v.title}</h1>
      <div class="tk-watch-bar">
        <svelte:element this={readonly ? "span" : "a"} class="tk-watch-channel" href={readonly ? undefined : `/channel/${v.channel_id}`}><Avatar id={readonly ? null : v.channel_id} name={v.channel_name} size={36} /><span>{v.channel_name}</span></svelte:element>
        <div class="tk-watch-actions">
          {#if readonly}
            {#if v.media_url}<a class="tk-btn" href={v.media_url} download><Icon name="download" size={16} />File</a>{/if}
            <a class="tk-btn" href={`https://www.youtube.com/watch?v=${v.id}`} target="_blank" rel="noreferrer">YouTube</a>
          {:else}
          {#if isGone(v)}<span class="tk-pill danger">Gone: {availabilityText[v.availability]}{v.availability_since ? ` since ${v.availability_since.slice(0, 10)}` : ""}</span>{/if}
          <button class="tk-btn" class:on={v.me.watched_at} onclick={toggleWatched}><Icon name="check" size={16} />{v.me.watched_at ? "Watched" : "Mark watched"}</button>
          <button class="tk-btn" class:on={v.later} onclick={toggleLater}><Icon name="clock" size={16} />{v.later ? "In Watch later" : "Watch later"}</button>
          <div class="tk-save" bind:this={saveBox}>
            <button class="tk-btn" class:on={v.playlists.some((x) => x.id.startsWith("tk-"))} onclick={openSave} aria-expanded={saving}><Icon name="list" size={16} />Save</button>
            {#if saving}
              <div class="tk-save-menu">
                {#each mine as p (p.id)}
                  <label class="tk-check"><input type="checkbox" checked={holds(p)} onchange={() => toggleIn(p)} /> {p.title}</label>
                {/each}
                {#if !mine.length}<p class="tk-sub">No playlists of yours yet.</p>{/if}
                <form onsubmit={saveToNew}>
                  <input class="tk-input" bind:value={newTitle} placeholder="New playlist" aria-label="New playlist title" maxlength="200" />
                  <button class="tk-btn" disabled={!newTitle.trim()}>Add</button>
                </form>
              </div>
            {/if}
          </div>
          {#if v.media_url}<a class="tk-btn" href={v.media_url} download><Icon name="download" size={16} />File</a>{/if}
          <a class="tk-btn" href={`https://www.youtube.com/watch?v=${v.id}`} target="_blank" rel="noreferrer">YouTube</a>
          {#if session.me?.admin}<button class="tk-btn" class:on={v.refresh.queued} onclick={toggleQueued}
            title={v.refresh.queued ? "Waits for the next nightly refresh; click to take it out" : "Look at it again on YouTube with the next nightly refresh (metadata, thumbnail, subtitles, comments)"}><Icon name="refresh" size={16} />{v.refresh.queued ? "In refresh queue" : "Refresh"}</button>{/if}
          {#if session.me?.admin}<button class="tk-btn" onclick={share} title="A public link to this video (no sign-in)"><Icon name="share" size={16} />Share</button>{/if}
          {#if session.me?.admin}<button class="tk-btn" onclick={() => (confirming = true)}><Icon name="trash" size={16} />Delete</button>{/if}
          {/if}
        </div>
      </div>

      {#if shared}<p class="tk-ok">Copied: <a href={shared} target="_blank" rel="noreferrer">{shared}</a> (Settings → Sharing lists and removes links)</p>{/if}
      <div class="tk-desc" class:open>
        <div class="tk-sub">
          {#if v.counts.views != null}{`${v.counts.views.toLocaleString()} views · `}{/if}{v.upload_date ?? ""} ({ago(v.upload_date)}) · {duration(v.duration_s)} · downloaded {ago(v.added_at)}
          {#if !readonly}· {v.refresh.checked_at ? `checked on YouTube ${ago(new Date(v.refresh.checked_at * 1000).toISOString())}` : "not checked since the download"}{/if}
          {#if v.counts.comments != null} · {v.counts.comments.toLocaleString()} comments on YouTube{/if}
          {#if v.votes} · {v.votes.likes.toLocaleString()} likes · {v.votes.dislikes.toLocaleString()} dislikes{/if}
          {#if file && !file.error} · <span data-testid="file-summary">{fileSummary(file)}</span>{/if}
        </div>
        <p><Rich text={v.description || "No description."} max={v.duration_s ?? Infinity} onseek={seek} /></p>
        {#if open}
          {#if timeline.chapters.length}
            <h3>Chapters</h3>
            <ol class="tk-chapters">
              {#each timeline.chapters as c}
                <li class:on={time >= c.start_s && time < c.end_s}><button onclick={() => seek(c.start_s)}><span class="t">{duration(c.start_s)}</span>{c.title}</button></li>
              {/each}
            </ol>
          {/if}
          {#if v.tags.length}<p class="tk-tags">{#each v.tags as t}<span>#{t}</span>{/each}</p>{/if}
          {#if v.sponsorblock}<p class="tk-sub">SponsorBlock: {count(Array.isArray(v.sponsorblock.segments) ? v.sponsorblock.segments.length : 0, "segment")} (fetched {ago(v.sponsorblock.fetched_at)}){#if !readonly} · <a href="/settings#playback">what each kind does</a>{/if}</p>{/if}
          {#if file}
            <h3>File</h3>
            {#if file.error}<p class="tk-sub">Could not read the file: {file.error}</p>
            {:else}<ul class="tk-file" data-testid="file-lines">{#each fileLines(file) as l}<li>{l}</li>{/each}</ul>{/if}
          {/if}
          {#if v.history.length}
            <h3>What changed on YouTube</h3>
            <ul class="tk-history">
              {#each v.history as h}
                <li><span class="tk-sub">{h.at.slice(0, 10)}</span>
                  {#if h.changes.title} title “{h.changes.title.was}” → “{h.changes.title.now}”{/if}
                  {#if h.changes.availability} {h.changes.availability.was} → {h.changes.availability.now}{/if}
                  {#if h.changes.thumbnail} new thumbnail{/if}
                  {#if h.changes.description} new description{/if}
                  {#if h.changes.sponsorblock} {sbChangeText(h.changes.sponsorblock)}{/if}
                  {#if h.changes.subtitles} subtitles changed ({h.changes.subtitles.map((n) => n.split(".was-")[1]?.split(".").slice(1, -2).join(".")).join(", ")}; the old versions are kept){/if}
                </li>
              {/each}
            </ul>
          {/if}
        {:else if timeline.chapters.length}
          <p class="tk-sub">{count(timeline.chapters.length, "chapter")}</p>
        {/if}
        <button class="tk-link" onclick={() => (open = !open)}>{open ? "Less" : "More"}</button>
      </div>

      <div class="tk-watch-tabs" role="tablist">
        <button role="tab" aria-selected={tab === "comments"} class:on={tab === "comments"} onclick={() => (tab = "comments")}>Comments</button>
        {#if v.subtitles.length}<button role="tab" aria-selected={tab === "transcript"} class:on={tab === "transcript"} onclick={() => (tab = "transcript")}>Transcript</button>{/if}
      </div>
      {#if tab === "transcript" && v.subtitles.length}
        <Transcript subtitles={v.subtitles} language={v.language} {time} onseek={seek} />
      {:else if v.has_comments}
        <Comments id={v.id} max={v.duration_s ?? Infinity} onseek={seek} />
      {:else}
        <p class="tk-sub">No comments were kept for this video.</p>
      {/if}
    </div>

    <aside class="tk-watch-side">
      {#if v.has_live_chat}<LiveChat id={v.id} {time} />{/if}
      {#if pl}
        <section class="tk-pl-side">
          <header>
            <a href={`/playlist/${encodeURIComponent(pl.id)}`}><b>{pl.title}</b></a>
            <div class="tk-sub">{here >= 0 ? `${here + 1} / ${pl.entries.length}` : `${pl.entries.length} videos`}{pl.held < pl.items ? ` · ${pl.held} archived` : ""}</div>
          </header>
          <div class="tk-pl-entries">
            {#each pl.entries as e, i (e.pos)}
              {#if e.card}
                <div class="tk-pl-entry" class:here={i === here}><span class="n">{i === here ? "▶" : i + 1}</span><VideoCard v={e.card} compact href={`/watch/${e.id}?list=${encodeURIComponent(pl.id)}`} /></div>
              {/if}
            {/each}
          </div>
        </section>
      {/if}
      {#if more.length}
        <div class="tk-side-h">
          <b>More from {v.channel_name}</b>
          <label class="tk-check" title="Play the next one when this one ends"><input type="checkbox" checked={settings.autoplay} onchange={(e) => setSetting("autoplay", e.currentTarget.checked)} /> Autoplay</label>
        </div>
        <div class="tk-side-list">
          {#each more as m (m.id)}<VideoCard v={m} mine={moreMine[m.id]} compact />{/each}
        </div>
      {/if}
    </aside>
  </div>
{/if}

{#if confirming}
  <div class="tk-dialog-back" role="presentation" onclick={(e) => e.target === e.currentTarget && (confirming = false)}>
    <div class="tk-dialog" role="dialog" aria-modal="true" aria-labelledby="del-title">
      <h2 id="del-title">Delete this video?</h2>
      <p>The file and everything kept with it (subtitles, comments, thumbnails, history) are removed from the disk. This cannot be undone.</p>
      <label class="tk-check"><input type="checkbox" bind:checked={ignore} /> Ignore it from now on: never download it again</label>
      <div class="tk-dialog-buttons">
        <button class="tk-btn" onclick={() => (confirming = false)}>Cancel</button>
        <button class="tk-btn danger" disabled={busy} onclick={remove}>{ignore ? "Delete and ignore" : "Delete"}</button>
      </div>
    </div>
  </div>
{/if}
