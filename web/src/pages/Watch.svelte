<script>
  // The watch page. The picture is as wide as the page allows with the title still in view; under it, on the same
  // sheet, the title, what one can do, the chapters as a strip of pictures, the description and the comments, and
  // beside those what comes next (the playlist it was opened from, more of the channel). The transcript and a stream's
  // chat open beside the picture when asked for, and follow it. Theater mode gives the picture the window's whole
  // height. On a phone the picture stays on top, everything is one column under it, and the comments, the transcript
  // and the chat open as sheets under the picture.
  import { untrack } from "svelte";
  import { api, get } from "../lib/api.js";
  import { go } from "../lib/router.svelte.js";
  import { session } from "../lib/session.svelte.js";
  import { setSetting, settings } from "../lib/settings.svelte.js";
  import Avatar from "../lib/Avatar.svelte";
  import Head from "../lib/Head.svelte";
  import Icon from "../lib/Icon.svelte";
  import { editVideo } from "../lib/edit.svelte.js";
  import { isOwn } from "../lib/own.js";
  import Menu from "../lib/Menu.svelte";
  import { shell } from "../lib/shell.svelte.js";
  import { myPlaylists, newPlaylist, removeVideo, setLater, setQueued, setWatched, shareLink, toggleInPlaylist } from "../lib/actions.js";
  import VideoCard from "../lib/VideoCard.svelte";
  import Player from "../lib/player/Player.svelte";
  import Rich from "../lib/watch/Rich.svelte";
  import Chapters from "../lib/watch/Chapters.svelte";
  import Under from "../lib/watch/Under.svelte";
  import Comments from "../lib/watch/Comments.svelte";
  import LiveChat from "../lib/watch/LiveChat.svelte";
  import Transcript from "../lib/watch/Transcript.svelte";
  import { ago, availabilityText, count, day, isGone } from "../lib/format.js";
  import { lines as fileLines, summary as fileSummary } from "../lib/mediainfo.js";
  import { changeText as sbChangeText } from "../lib/player/sponsorblock.js";

  // readonly: a share link's page (Shared.svelte): the same page, without anything that saves or leads elsewhere.
  // list: opened from this playlist, which "next" follows. start: a moment (a transcript hit, a shared one) instead of
  // the saved position. away: not shown, it only goes on playing (App.svelte); `onopen({id, list})` changes the video.
  let { id, readonly = false, list = null, start = null, away = false, onopen = (w) => go(`/watch/${w.id}${w.list ? `?list=${encodeURIComponent(w.list)}` : ""}`) } = $props();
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
  let pl = $state(null);
  let panel = $state(null); // beside the picture, or a sheet on a phone: "transcript" | "chat" | "comments" | null
  let menu = $state(null); // "save" | "more", with { sheet }
  let saveButton = $state();
  let moreButton = $state();
  let mine = $state(null); // the user's own playlists, for the Save menu
  let top = $state(); // the picture's box: a phone's sheets start under it
  let goesOn = $state(null); // the id of the video that plays by itself, coming from the one before

  const video = $derived(id); // the same id given again is not another video (coming back from the strip)
  $effect(() => {
    const want = video;
    v = null;
    error = null;
    time = 0;
    open = false;
    timeline = { chapters: [], heatmap: [] };
    more = [];
    moreMine = {};
    menu = null;
    if (untrack(() => goesOn) !== want) goesOn = null;
    played.add(want);
    get(`/videos/${want}`).then(
      (x) => {
        if (want !== id) return;
        v = x;
        // A chat is there from the start, as part of the stream; an open transcript stays open on the next video.
        panel = untrack(() => (panel === "transcript" && x.subtitles.length ? panel : x.has_live_chat && !shell.phone ? "chat" : null));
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
      (e) => want === id && (error = e.message),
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
  const open1 = (n) => ((goesOn = n.id), onopen({ id: n.id, list: pl && here >= 0 ? pl.id : null }));

  // A button's request failed: say so above the page instead of nothing happening.
  const safe = (fn) => async (...a) => {
    error = null;
    try {
      await fn(...a);
    } catch (e) {
      error = e.message;
    }
  };

  const openMenu = (which) => (e) => {
    menu = menu ? null : { which, sheet: shell.phone || e.pointerType === "touch" };
    if (which === "save" && menu) myPlaylists().then((l) => (mine = l), (x) => (error = x.message));
  };
  const saveRows = $derived([
    ...(mine ?? []).map((p) => ({
      label: p.title, toggle: v?.playlists.some((x) => x.id === p.id) ?? false,
      on: safe(async () => {
        const now = await toggleInPlaylist(v.id, p.id);
        v.playlists = now ? [...v.playlists, { id: p.id, title: p.title }] : v.playlists.filter((x) => x.id !== p.id);
      }),
    })),
    ...(mine && !mine.length ? [{ note: "No playlists of yours yet." }] : []),
    { icon: "plus", label: "New playlist…", on: safe(async () => { const p = await newPlaylist([v.id]); if (p) v.playlists = [...v.playlists, p]; }) },
  ]);
  const moreRows = $derived(!v ? [] : [
    ...(v.media_url ? [{ icon: "download", label: "Download the file", href: v.media_url, download: true }] : []),
    ...(isOwn(v.id) ? [] : [{ icon: "external", label: "Open on YouTube", href: `https://www.youtube.com/watch?v=${v.id}`, out: true }]),
    ...(session.me?.admin && !readonly ? [
      { icon: "share", label: "Share link…", on: share },
      ...(isOwn(v.id) ? [{ icon: "edit", label: "Edit details", on: edit }] : [
      { icon: "refresh", label: v.refresh.queued ? "In the refresh queue" : "Refresh from YouTube", toggle: v.refresh.queued, on: toggleQueued },
      { note: v.refresh.queued ? "Waits for the next nightly refresh." : "Looks at it again with the next nightly refresh: details, picture, subtitles, comments." }]),
      { line: true },
      { icon: "trash", label: "Delete…", danger: true, on: remove },
    ] : []),
  ]);
  // Back from the player's touch controls: where one came from, or home when the video was opened directly.
  const back = () => (history.length > 1 ? history.back() : go("/"));
  const seek = (t) => {
    player?.seek(t);
    if (!shell.phone) document.querySelector(".tk-main")?.scrollTo({ top: 0, behavior: "smooth" });
  };

  async function saveProgress(t, vid) {
    const r = await api("POST", `/videos/${vid}/progress`, { position_s: t }, { keepalive: true });
    if (r?.watched && v?.id === vid && !v.me.watched_at) v.me.watched_at = new Date().toISOString();
  }

  const toggleWatched = safe(async function () {
    const watched = !v.me.watched_at;
    await setWatched(v.id, watched);
    v.me.watched_at = watched ? new Date().toISOString() : null;
    if (!watched) v.me.position_s = 0;
  });

  // Only the words change on the page: the player goes on.
  const edit = () => editVideo(v, async () => {
    const x = await get(`/videos/${id}`).catch(() => null);
    if (x && v?.id === x.id) Object.assign(v, { title: x.title, description: x.description, upload_date: x.upload_date, channel_id: x.channel_id, channel_name: x.channel_name });
  }, time);

  // The next nightly refresh takes queued videos first (administrators: it asks YouTube).
  const toggleQueued = safe(async function () {
    const queued = !v.refresh.queued;
    await setQueued(v.id, queued);
    v.refresh.queued = queued;
  });

  // A share link (administrators): a public page of this video only, no sign-in (Settings, Sharing).
  let shared = $state(null);
  const share = safe(async () => (shared = (await shareLink(v.id, "this video")) ?? shared));

  const toggleLater = safe(async function () {
    const later = !v.later;
    await setLater(v.id, later);
    v.later = later;
  });
  const remove = safe(async () => (await removeVideo(v)) && go("/", { replace: true }));

  const days = (d) => day(d) || "";
  const has = $derived(v ? { transcript: v.subtitles.length > 0, chat: v.has_live_chat } : {});
  const show = (what) => () => (panel = panel === what ? null : what);
  const facts = $derived(!v ? [] : [
    { text: days(v.upload_date), tip: ago(v.upload_date) },
    v.counts.views != null && { text: `${v.counts.views.toLocaleString()} views` },
    v.votes && { text: `${v.votes.likes.toLocaleString()} likes`, tip: `${v.votes.dislikes.toLocaleString()} dislikes` },
    file && !file.error && { text: fileSummary(file), id: "file-summary" },
    { text: `archived ${ago(v.added_at)}`, tip: days(v.added_at) },
  ].filter((f) => f && f.text));
</script>

{#snippet transcript()}<Transcript subtitles={v.subtitles} language={v.language} {time} onseek={seek} />{/snippet}
{#snippet chat()}<LiveChat id={v.id} {time} />{/snippet}

{#if error && v}
  <p class="tk-error" role="alert">{error}</p>
{:else if error}
  <div class="tk-lost"><Head title="Video" /><p class="tk-empty"><Icon name="film" size={34} /><span class="tk-error" role="alert">{error}</span>{#if !readonly}<a class="tk-btn" href="/library">Library</a>{/if}</p></div>
{/if}
{#if v}
  <div class="tk-watch" class:theater={settings.theater} class:beside={panel === "transcript" || panel === "chat"} class:nofile={!v.media_url}>
    <div class="tk-watch-player" bind:this={top}>
      {#if v.media_url}
        {#key v.id}
          <Player bind:this={player} bind:time {v} {start} {away} autostart={goesOn === v.id} chapters={timeline.chapters} heatmap={timeline.heatmap} onprogress={readonly ? undefined : saveProgress}
            {next} onback={readonly ? undefined : back} onnext={() => next && open1(next)} onended={() => settings.autoplay && next && open1(next)} />
        {/key}
      {:else}
        {#if shell.phone && !readonly}<Head title="" />{/if}
        <div class="tk-nofile"><Icon name="film" size={34} />The file of this video is missing; only its details are kept.</div>
      {/if}
    </div>

    {#if !shell.phone && (panel === "transcript" || panel === "chat")}
      <section class="tk-beside" aria-label={panel === "chat" ? "Live chat" : "Transcript"}>
        <div>
          <header><h2>{panel === "chat" ? "Live chat" : "Transcript"}</h2>
            {#if has.chat && has.transcript}<button class="tk-link" onclick={() => (panel = panel === "chat" ? "transcript" : "chat")}>{panel === "chat" ? "Transcript" : "Live chat"}</button>{/if}
            <button class="tk-icon-btn" aria-label="Close" onclick={() => (panel = null)}><Icon name="x" size={19} /></button></header>
          {#if panel === "chat"}{@render chat()}{:else}{@render transcript()}{/if}
        </div>
      </section>
    {/if}

    <div class="tk-watch-main">
      <h1 class="tk-watch-title">{v.title}</h1>
      <div class="tk-watch-bar">
        <svelte:element this={readonly ? "span" : "a"} class="tk-watch-channel" href={readonly ? undefined : `/channel/${v.channel_id}`}><Avatar id={readonly ? null : v.channel_id} name={v.channel_name} size={42} /><b>{v.channel_name}</b></svelte:element>
        <div class="tk-watch-actions">
          {#if !readonly}
            <button class="tk-btn" class:on={v.me.watched_at} aria-pressed={!!v.me.watched_at} onclick={toggleWatched}><Icon name="check" size={17} />{#if v.me.watched_at || shell.phone}Watched{:else}Mark watched{/if}</button>
            <button class="tk-btn" class:on={v.later} aria-pressed={v.later} onclick={toggleLater} title={v.later ? "On your Watch later list: take it off" : "Put it on your Watch later list"}><Icon name="clock" size={17} />Later</button>
            <button class="tk-btn" class:on={v.playlists.some((x) => x.id.startsWith("tk-"))} bind:this={saveButton} onclick={openMenu("save")} aria-haspopup="menu" aria-expanded={menu?.which === "save"} title="Save to a playlist"><Icon name="list" size={17} />Save</button>
          {/if}
          {#if has.transcript}<button class="tk-btn" class:on={panel === "transcript"} aria-pressed={panel === "transcript"} onclick={show("transcript")}><Icon name="text" size={17} />Transcript</button>{/if}
          {#if has.chat}<button class="tk-btn" class:on={panel === "chat"} aria-pressed={panel === "chat"} onclick={show("chat")}><Icon name="chat" size={17} />Chat</button>{/if}
          <button class="tk-btn" bind:this={moreButton} onclick={openMenu("more")} aria-label="More" title="More" aria-haspopup="menu" aria-expanded={menu?.which === "more"}><Icon name="more" size={18} />{#if shell.phone}More{/if}</button>
        </div>
      </div>
      {#if menu}<Menu anchor={menu.which === "save" ? saveButton : moreButton} sheet={menu.sheet} width={270} onclose={() => (menu = null)}
        pages={{ main: menu.which === "save" ? { title: "Save to a playlist", rows: saveRows } : { title: v.title, rows: moreRows } }} />{/if}

      {#if shared}<p class="tk-ok">{shared.copied ? "Link copied" : "Link made"}: <a class="tk-link" href={shared.url} target="_blank" rel="noreferrer">{shared.url}</a></p>{/if}
      {#if isGone(v)}<p class="tk-gone"><Icon name="gone" size={18} />No longer on YouTube: {availabilityText[v.availability].toLowerCase()}{v.availability_since ? ` since ${days(v.availability_since)}` : ""}. This copy is yours.</p>{/if}

      {#if timeline.chapters.length}<Chapters chapters={timeline.chapters} {time} onseek={seek} pictures={readonly || v.audio || !v.media_url ? null : v.thumb_url} />{/if}

      <div class="tk-facts">{#each facts as f}<span title={f.tip} data-testid={f.id}>{f.text}</span>{/each}</div>
      <div class="tk-desc" class:open>
        <p class="text"><Rich text={v.description || "No description."} max={v.duration_s ?? Infinity} onseek={seek} /></p>
        {#if open}
          {#if v.tags.length}<p class="tk-tags">{#each v.tags as t}<span>#{t}</span>{/each}</p>{/if}
          {#if v.counts.comments != null || v.votes || (!readonly && !isOwn(v.id))}<p class="tk-sub">{[v.counts.comments != null && `${v.counts.comments.toLocaleString()} comments on YouTube`, v.votes && `${v.votes.dislikes.toLocaleString()} dislikes`, !readonly && !isOwn(v.id) && (v.refresh.checked_at ? `looked at on YouTube ${ago(new Date(v.refresh.checked_at * 1000).toISOString())}` : "not looked at on YouTube since the download")].filter(Boolean).join(" · ")}</p>{/if}
          {#if v.sponsorblock}<p class="tk-sub">SponsorBlock: {count(Array.isArray(v.sponsorblock.segments) ? v.sponsorblock.segments.length : 0, "segment")} (fetched {ago(v.sponsorblock.fetched_at)}){#if !readonly}{" · "}<a class="tk-link" href="/settings#sponsorblock">what each kind does</a>{/if}</p>{/if}
          {#if file}
            <h3>File</h3>
            {#if file.error}<p class="tk-sub">Could not read the file: {file.error}</p>
            {:else}<ul class="tk-file" data-testid="file-lines">{#each fileLines(file) as l}<li>{l}</li>{/each}</ul>{/if}
          {/if}
          {#if v.history.length}
            <h3>What changed on YouTube</h3>
            <ul class="tk-file">
              {#each v.history as h}
                <li><span class="tk-sub">{days(h.at)}</span>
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
        {/if}
        <button class="tk-link" aria-expanded={open} onclick={() => (open = !open)}>{open ? "Less" : "More"}</button>
      </div>

      {#if v.has_comments}
        {#key v.id}<Comments id={v.id} channel={v.channel_name} channelId={readonly ? null : v.channel_id} max={v.duration_s ?? Infinity} onseek={seek} under={shell.phone ? top : null} />{/key}
      {:else}
        <p class="tk-sub tk-nocomments">No comments were kept for this video.</p>
      {/if}
    </div>

    {#if !readonly && (pl || more.length)}
    <aside class="tk-watch-next">
      {#if pl}
        <section class="tk-next">
          <header>
            <h2><a href={`/playlist/${encodeURIComponent(pl.id)}`}>{pl.title}</a></h2>
            <span class="tk-sub">{here >= 0 ? `${here + 1} of ${pl.entries.length}` : count(pl.entries.length, "video")}{pl.held < pl.items ? `, ${pl.held} archived` : ""}</span>
          </header>
          <ol class="tk-next-list long">
            {#each pl.entries as e, i (e.pos)}
              {#if e.card}
                <li class:here={i === here} aria-current={i === here ? "true" : undefined}><span class="n">{#if i === here}<Icon name="mark" size={13} />{:else}{i + 1}{/if}</span><VideoCard v={e.card} compact href={`/watch/${e.id}?list=${encodeURIComponent(pl.id)}`} /></li>
              {/if}
            {/each}
          </ol>
        </section>
      {/if}
      {#if more.length}
        <section class="tk-next">
          <header>
            <h2>{pl ? `More from ${v.channel_name}` : "Up next"}</h2>
            <label class="tk-check" title="Play the next one when this one ends"><input type="checkbox" class="switch" checked={settings.autoplay} onchange={(e) => setSetting("autoplay", e.currentTarget.checked)} /> Autoplay</label>
          </header>
          <div class="tk-next-list">
            {#each pl ? more : [...(fresh ? [fresh] : []), ...more.filter((m) => m !== fresh)] as m (m.id)}<VideoCard v={m} mine={moreMine[m.id]} compact changed={(what, x) => { if (what === "deleted") more = more.filter((y) => y.id !== x.id); else if (what !== "later") moreMine[x.id] = { position_s: 0, watched_at: what === "watched" ? new Date().toISOString() : null }; }} />{/each}
          </div>
        </section>
      {/if}
    </aside>
    {/if}
  </div>
  {#if shell.phone && !away && (panel === "transcript" || panel === "chat")}
    <Under title={panel === "chat" ? "Live chat" : "Transcript"} {top} onclose={() => (panel = null)}>
      {#if panel === "chat"}{@render chat()}{:else}{@render transcript()}{/if}
    </Under>
  {/if}
{/if}
