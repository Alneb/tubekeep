<script>
  // The user's own videos into the library (docs/MANUAL.md): drop a folder, look over what was guessed, send it. Under
  // it what is on its way, and for administrators the library's own folder for this.
  import { post } from "../lib/api.js";
  import { allChannels, destination } from "../lib/channels.js";
  import ChannelField from "../lib/ChannelField.svelte";
  import Head from "../lib/Head.svelte";
  import Icon from "../lib/Icon.svelte";
  import { sure } from "../lib/dialogs.svelte.js";
  import { count } from "../lib/format.js";
  import { bytes as size } from "../lib/mediainfo.js";
  import { dropped, left, picked, sendable, wishes } from "../lib/own.js";
  import { session } from "../lib/session.svelte.js";
  import { shell } from "../lib/shell.svelte.js";
  import { loadUploads, removeUpload, resume, retryUpload, startUpload, uploads } from "../lib/uploads.svelte.js";

  let groups = $state([]); // one per folder: { folder, channel, videos, channel_picture, left, name }
  let files = {}; // path → the chosen file
  let channels = $state([]);
  let error = $state(null);
  let over = $state(false);
  let reading = $state(false);
  let folderInput = $state();
  let fileInput = $state();
  let again = null; // the upload whose files are being chosen again
  const canFolders = "webkitdirectory" in HTMLInputElement.prototype;
  const admin = $derived(!!session.me?.admin);

  const safe = (fn) => async (...a) => {
    error = null;
    try {
      await fn(...a);
    } catch (e) {
      error = e.message;
    }
  };
  const load = safe(loadUploads);
  const readChannels = () => allChannels().then((l) => (channels = l), () => {});
  $effect(() => {
    load();
    readChannels();
    // What was sent is taken in by the server a moment later.
    const t = setInterval(() => document.visibilityState === "visible" && loadUploads().catch(() => {}), 4000);
    return () => clearInterval(t);
  });

  const take = safe(async (chosen) => {
    if (again) {
      const u = again;
      again = null;
      if (!resume(u, chosen)) throw new Error("None of these files is missing from that upload: it needs the same ones as before.");
      return;
    }
    if (!chosen.length) return;
    reading = true;
    try {
      readChannels(); // an upload may have made one since
      const plan = await post("/own/plan", { files: chosen.map(({ name, size, modified }) => ({ name, size, modified })) });
      for (const f of chosen) files[f.name] = f;
      const fresh = plan.map((g) => ({
        ...g, name: g.channel?.name ?? (g.folder || "My videos"),
        videos: g.videos.map((v) => ({ ...v, date: v.date ?? "", guess: { title: v.title, date: v.date }, notYoutube: false })),
      }));
      // The same folder dropped twice is one.
      groups = [...groups.filter((g) => !fresh.some((n) => n.folder === g.folder)), ...fresh];
    } finally {
      reading = false;
    }
  });
  function drop(e) {
    e.preventDefault();
    over = false;
    again = null;
    dropped(e.dataTransfer).then(take, (x) => (error = x.message));
  }
  function chosen(e) {
    take(picked(e.currentTarget.files));
    e.currentTarget.value = ""; // choosing the same again is a change too
  }
  const choose = (input, u = null) => {
    again = u;
    input.click();
  };
  const send = (g) => safe(async (e) => {
    e.preventDefault();
    const list = sendable(g).map((n) => files[n]);
    await startUpload(destination(channels, g.name), list, wishes(g.videos));
    groups = groups.filter((x) => x !== g);
  });
  const without = (g, v) => {
    g.videos = g.videos.filter((x) => x !== v);
    if (!g.videos.length) groups = groups.filter((x) => x !== g);
  };
  const total = (g) => g.videos.reduce((n, v) => n + v.size, 0);
  const beside = (v) => [v.picture && "thumbnail", v.subtitles.length && count(v.subtitles.length, "subtitle"), (v.info_json || v.nfo || v.description) && "details"].filter(Boolean);

  const have = (u) => u.files.reduce((n, f) => n + f.have, 0);
  const whole = (u) => u.files.reduce((n, f) => n + f.size, 0);
  const isDone = (u) => u.videos.length > 0 && u.videos.every((v) => v.outcome);
  const failed = (u) => u.videos.filter((v) => v.outcome?.failed);
  const nameOf = (u) => u.into.name ?? channels.find((c) => c.id === u.into.channel)?.name ?? "a channel";
  const base = (n) => n.slice(n.lastIndexOf("/") + 1);
  async function remove(u) {
    if (!isDone(u) && !(await sure("Stop this upload?", "What has arrived so far is thrown away. Your own files are not touched.", "Stop"))) return;
    if (failed(u).length && !(await sure("Remove it from the list?", "The uploaded copy of what could not be added is thrown away. Your own files are not touched.", "Remove"))) return;
    await removeUpload(u.id);
  }
</script>

<svelte:window ondragover={(e) => { e.preventDefault(); over = true; }} ondragleave={(e) => !e.relatedTarget && (over = false)} ondrop={drop} />

<Head title="Add your own videos" />
{#if error}<p class="tk-error" role="alert">{error}</p>{/if}

<section class="tk-drop" class:over class:small={groups.length > 0}>
  <Icon name="film" size={groups.length ? 26 : 40} />
  <h2>{reading ? "Reading the names" : over ? "Let go to add" : shell.phone ? "Choose the videos to add" : "Drop a folder or some videos here"}</h2>
  {#if !groups.length}<p class="tk-sub">A folder becomes a channel, its files the videos. Everything can be changed later.</p>{/if}
  <div class="tk-inline">
    {#if canFolders}<button class="tk-btn primary" onclick={() => choose(folderInput)}>Choose a folder</button>{/if}
    <button class="tk-btn" class:primary={!canFolders} onclick={() => choose(fileInput)}>Choose files</button>
  </div>
  <input type="file" webkitdirectory multiple hidden bind:this={folderInput} onchange={chosen} aria-label="A folder" />
  <input type="file" multiple hidden bind:this={fileInput} onchange={chosen} aria-label="Files" />
</section>

{#each groups as g (g.folder)}
  <form class="tk-card-box tk-own" onsubmit={send(g)} data-testid="group">
    {#if g.videos.length}
      <ChannelField bind:value={g.name} {channels} />
      <ul>
        {#each g.videos as v (v.file)}
          <li>
            <div class="line">
              <input class="tk-input title" bind:value={v.title} required maxlength="300" aria-label={`Title of ${base(v.file)}`} />
              <input class="tk-input date" type="date" bind:value={v.date} aria-label={`Date of ${base(v.file)}`} title="Empty: taken from the file" />
              <button type="button" class="tk-icon-btn" onclick={() => without(g, v)} aria-label={`Leave out ${base(v.file)}`} title="Leave out"><Icon name="x" size={18} /></button>
            </div>
            <p class="tk-sub">{[base(v.file), size(v.size), ...beside(v)].join(" · ")}</p>
            {#if v.youtube}<label class="tk-check" title={`The name holds the YouTube id ${v.youtube}`}><input type="checkbox" checked={!v.notYoutube} onchange={(e) => (v.notYoutube = !e.currentTarget.checked)} /> This is a YouTube video: use its title, date and channel</label>{/if}
          </li>
        {/each}
      </ul>
      {#if g.videos.some((v) => !v.date)}<p class="tk-sub">Without a date, the file's own is used.</p>{/if}
    {:else}<p>No videos in “{g.folder || "these files"}”.</p>{/if}
    {#if g.left.length}
      <details><summary class="tk-sub">{count(g.left.length, "file")} not used</summary>
        <ul class="left">{#each g.left as l}<li class="tk-sub">{base(l.file)}: {l.why}</li>{/each}</ul></details>
    {/if}
    <div class="end">
      {#if g.channel_picture}<span class="tk-sub">Channel picture: {base(g.channel_picture)}</span>{/if}
      <span class="tk-grow"></span>
      <button type="button" class="tk-btn" onclick={() => (groups = groups.filter((x) => x !== g))}>Cancel</button>
      {#if g.videos.length}<button class="tk-btn primary"><Icon name="plus" size={18} />Add {count(g.videos.length, "video")} ({size(total(g))})</button>{/if}
    </div>
  </form>
{/each}

{#each [...uploads.list].reverse() as u (u.id)}
  {@const now = uploads.now?.id === u.id ? uploads.now : null}
  {@const bad = failed(u)}
  <section class="tk-card-box tk-own" data-testid="upload">
    <header>
      <h3>{count(u.videos.length, "video")} for {nameOf(u)}</h3>
      {#if isDone(u)}<span class="tk-pill" class:ok={!bad.length} class:warn={bad.length}>{bad.length ? `${bad.length} not added` : "Done"}</span>
      {:else if have(u) >= whole(u)}<span class="tk-pill accent">Adding</span>
      {:else if now}<span class="tk-pill accent">Uploading</span>
      {:else if uploads.held[u.id]}<span class="tk-pill">Waiting</span>
      {:else}<span class="tk-pill warn">Stopped</span>{/if}
      <button class="tk-icon-btn" onclick={safe(() => remove(u))} aria-label={isDone(u) ? "Remove from the list" : "Stop the upload"} title={isDone(u) ? "Remove from the list" : "Stop the upload"}><Icon name="x" size={18} /></button>
    </header>
    {#if !isDone(u) && have(u) < whole(u)}
      <div class="tk-bar" role="progressbar" aria-label="Uploaded" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.floor((100 * have(u)) / whole(u))}><i style:width={`${(100 * have(u)) / whole(u)}%`}></i></div>
      <p class="tk-sub tk-num-text">{size(have(u))} of {size(whole(u))}{#if now?.waiting}{" "}· no connection, trying again{:else if now?.speed}{" "}· {size(now.speed)}/s · {left(whole(u) - have(u), now.speed)}{/if}</p>
      {#if now || uploads.held[u.id]}<p class="tk-sub">Keep this page open until it is uploaded.</p>
      {:else}
        {#if uploads.errors[u.id]}<p class="tk-error">{uploads.errors[u.id]}</p>{/if}
        <div class="tk-inline"><span>Choose the same files again to go on where it stopped.</span>
          {#if canFolders}<button class="tk-btn small" onclick={() => choose(folderInput, u)}>Choose the folder</button>{/if}
          <button class="tk-btn small" onclick={() => choose(fileInput, u)}>Choose files</button></div>
      {/if}
    {/if}
    <ul class="results">
      {#each u.videos as v (v.file)}
        <li>
          {#if v.outcome?.failed}<Icon name="alert" size={17} /><span><b>{v.title}</b><span class="tk-error">{v.outcome.failed}</span></span>
          {:else if v.outcome}<Icon name="check" size={17} /><span><a class="tk-link" href={`/watch/${v.outcome.id}`}>{v.outcome.title}</a>{#if v.outcome.state === "already"}{" "}<span class="tk-sub">was already in the library</span>{/if}</span>
          {:else}<Icon name="clock" size={17} /><span>{v.title}</span>{/if}
        </li>
      {/each}
    </ul>
    {#if bad.length}
      <div class="tk-inline">
        <button class="tk-btn small" onclick={safe(() => retryUpload(u.id))}>Try again</button>
        {#if bad.some((v) => /youtube/i.test(v.outcome.failed))}<button class="tk-btn small" onclick={safe(() => retryUpload(u.id, true))}>They are not from YouTube</button>{/if}
      </div>
    {/if}
  </section>
{/each}

{#if admin && uploads.folder}
  {@const f = uploads.folder}
  <section class="tk-card-box tk-own" data-testid="folder">
    <header><h3>Files already on the server?</h3>
      {#if f.folders.some((x) => x.left.length)}<button class="tk-btn small" onclick={safe(async () => { await post("/own/folder/look"); await loadUploads(); })}><Icon name="refresh" size={16} />Look again</button>{/if}
    </header>
    <p>Put a folder with videos into <code>{f.name}</code> in the library. It becomes a channel by itself, a minute after the last file has been copied.</p>
    {#if f.folders.length}
      <ul class="results">
        {#each f.folders as x (x.name)}
          <li><Icon name={x.state === "left" ? "alert" : "clock"} size={17} />
            <span><b>{x.name}</b> <span class="tk-sub">{x.state === "settling" ? `${count(x.videos, "video")}, waiting until it stops changing` : x.state === "taking" ? `Adding ${count(x.videos, "video")}` : "These files stay where they are:"}</span>
              {#each x.left as l}<span class="tk-sub why">{base(l.file)}: {l.why}</span>{/each}</span></li>
        {/each}
      </ul>
    {/if}
  </section>
{/if}
