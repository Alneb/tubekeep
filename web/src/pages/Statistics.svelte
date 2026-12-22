<script>
  // The library in numbers: GET /api/v1/stats/library. Sizes and codecs cover the files whose details the
  // upkeep pass has read; the page says so while it is not done.
  import { onMount } from "svelte";
  import { get, post } from "../lib/api.js";
  import { session } from "../lib/session.svelte.js";
  import Head from "../lib/Head.svelte";
  import { sure } from "../lib/dialogs.svelte.js";
  import { count, hours } from "../lib/format.js";
  import { bytes, codecName } from "../lib/mediainfo.js";

  let s = $state(null);
  let error = $state("");
  onMount(async () => {
    try {
      s = await get("/stats/library");
    } catch (e) {
      error = e.message;
    }
  });
  const pct = (a, b) => (b ? Math.round((a / b) * 100) : 0);
  const share = (a, b) => (!b ? "–" : a && a / b < 0.005 ? "<1 %" : `${pct(a, b)} %`);
  const withFile = $derived(s ? s.videos - s.without_file : 0);

  // What the shares are measured in: one switch for every chart on the page.
  const METRICS = [["bytes", "Size"], ["videos", "Videos"], ["seconds", "Hours"]];
  let metric = $state("bytes");
  const total = $derived(s ? (metric === "bytes" ? s.bytes : metric === "videos" ? s.files_read : s.seconds) : 0);
  const fmt = (v, m = metric) => (m === "bytes" ? bytes(v) : m === "videos" ? v.toLocaleString() : hours(v));
  const longHours = (sec) => `${Math.round(sec / 3600).toLocaleString()} h`;
  const tip = (r, name) => `${name}: ${r.videos.toLocaleString()} videos · ${bytes(r.bytes)} · ${hours(r.seconds)}`;

  // Categorical slots in a fixed order (validated for both themes); past the sixth, rows fold into "Other" (gray).
  const SLOTS = 6;
  const RES_ORDER = ["2160p", "1440p", "1080p", "720p", "480p", "lower", "audio only"];
  const byRes = (rows) => [...rows].sort((a, b) => RES_ORDER.indexOf(a.key) - RES_ORDER.indexOf(b.key));
  /** Segments for a part-to-whole bar: one per row up to SLOTS, then one "Other". Colors follow the row, not the metric. */
  function segments(rows, color) {
    const segs = rows.slice(0, SLOTS).map((r, i) => ({ r, c: color(r, i) }));
    const rest = rows.slice(SLOTS);
    if (rest.length) segs.push({ r: rest.reduce((a, r) => ({ key: "Other", videos: a.videos + r.videos, bytes: a.bytes + r.bytes, seconds: a.seconds + r.seconds }), { key: "Other", videos: 0, bytes: 0, seconds: 0 }), c: "var(--viz-other)" });
    return segs;
  }
  const cat = (r, i) => (i < SLOTS ? `var(--viz-${i + 1})` : "var(--viz-other)");
  const ramp = (r) => (r.key === "audio only" ? "var(--viz-other)" : `var(--viz-r${RES_ORDER.indexOf(r.key) + 1})`);

  // Uploaded in: oldest year first, every year between present (a year with nothing is an empty column).
  const years = $derived.by(() => {
    if (!s?.years.length) return [];
    const have = new Map(s.years.map((y) => [+y.key, y]));
    const ks = [...have.keys()];
    const out = [];
    for (let y = Math.min(...ks); y <= Math.max(...ks); y++) out.push(have.get(y) ?? { key: String(y), videos: 0, bytes: 0, seconds: 0 });
    return out;
  });
  /** A round number at or over `v` for the top of an axis: one or two figures of its unit. */
  function top(v, m) {
    const unit = m === "bytes" ? 1024 ** Math.max(0, Math.floor(Math.log(v) / Math.log(1024))) : m === "seconds" ? 3600 : 1;
    const x = v / unit;
    const ten = 10 ** Math.floor(Math.log10(x));
    return ([1, 1.5, 2, 3, 4, 5, 6, 8, 10].find((k) => k * ten >= x) ?? 10) * ten * unit;
  }
  const yearMax = $derived(Math.max(1, ...years.map((y) => y[metric])));
  const axis = $derived(top(yearMax, metric));
  const chanMax = $derived(Math.max(1, ...(s?.channels ?? []).map((c) => c[metric])));

  let langNames;
  const lang = (l) => {
    try {
      langNames ??= new Intl.DisplayNames(["en"], { type: "language" });
      return langNames.of(l) ?? l;
    } catch {
      return l;
    }
  };
  let allLangs = $state(false);
  const langMax = $derived(Math.max(1, ...(s?.languages ?? []).map((l) => l.manual + l.auto)));

  // One tooltip for the page: any mark with data-tip shows it while the pointer is over it.
  let tipText = $state("");
  let tipX = $state(0);
  let tipY = $state(0);
  function hover(e) {
    const t = e.target.closest?.("[data-tip]");
    tipText = t ? t.dataset.tip : "";
    tipX = e.clientX;
    tipY = e.clientY;
  }

  // Big files (administrators): kept files above a resolution, downloaded again smaller; only the media file changes.
  let big = $state(null);
  let crit = $state({ above: 1080, min_gib: 2, min_minutes: 0 });
  let bigMsg = $state(null);
  const query = () => `above=${crit.above}&min_gib=${crit.min_gib}&min_minutes=${crit.min_minutes}`;
  async function findBig() {
    try {
      big = await get(`/files/big?${query()}`);
      bigMsg = null;
    } catch (e) {
      bigMsg = { text: e.message, bad: true };
    }
  }
  async function queueBig() {
    const n = big.files.filter((f) => !f.queued).length;
    if (!(await sure(`Download ${n} videos again, at most ${big.above}p?`, "Each new file takes the old one's place once it is in. Subtitles, comments and history stay.", "Download again", false))) return;
    try {
      const r = await post(`/files/big?${query()}`);
      bigMsg = { text: `${r.queued} queued: they download one at a time, at the queue's usual pace (Downloads).`, bad: false };
      await findBig();
    } catch (e) {
      bigMsg = { text: e.message, bad: true };
    }
  }
  onMount(() => {
    if (session.me?.admin) findBig();
  });
</script>

{#snippet mix(title, rows, name, color, note = "")}
  {@const segs = segments(rows, color)}
  <section class="tk-card-box">
    <h2>{title}</h2>
    {#if note}<p class="tk-sub">{note}</p>{/if}
    <div class="stack" role="img" aria-label={`${title}, share of ${METRICS.find((m) => m[0] === metric)[1].toLowerCase()}`}>
      {#each segs as g (g.r.key)}
        {#if g.r[metric]}<i style:flex-grow={g.r[metric]} style:background={g.c} data-tip={`${tip(g.r, g.r.key === "Other" ? "Other" : name(g.r.key))} (${share(g.r[metric], total)})`}></i>{/if}
      {/each}
    </div>
    <table class="tk-ntable">
      <thead><tr><th></th><th>Share</th><th>Videos</th><th>Size</th><th>Hours</th></tr></thead>
      <tbody>
        {#each rows as r, i (r.key)}
          <tr data-tip={tip(r, name(r.key))}><td><span class="sw" style:background={i < SLOTS || color === ramp ? color(r, i) : "var(--viz-other)"}></span>{name(r.key)}</td><td class="share">{share(r[metric], total)}</td><td>{r.videos.toLocaleString()}</td><td>{bytes(r.bytes)}</td><td>{longHours(r.seconds)}</td></tr>
        {/each}
      </tbody>
    </table>
  </section>
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="tk-statpage" onpointermove={hover} onpointerleave={() => (tipText = "")}>
<Head title="Statistics" />
{#if error}
  <p class="tk-error">The numbers could not be loaded: {error}</p>
{:else if !s}
  <p class="tk-empty">Loading…</p>
{:else}
  <div class="tk-tiles">
    <div><span>Videos</span><b>{s.videos.toLocaleString()}</b><small>{s.videos ? `${Math.round(s.seconds / s.videos / 60)} min on average` : ""}</small></div>
    <div><span>To watch</span><b>{longHours(s.seconds)}</b><small>{s.seconds >= 172800 ? `${Math.round(s.seconds / 86400).toLocaleString()} days without a break` : ""}</small></div>
    <div><span>On disk{s.files_read < withFile ? " so far" : ""}</span><b>{bytes(s.bytes)}</b><small>{s.files_read ? `${bytes(s.bytes / s.files_read)} a video` : ""}</small></div>
    <div><span>With subtitles</span><b>{share(s.with_subtitles, s.videos)}</b><div class="meter"><i style:width={`${pct(s.with_subtitles, s.videos)}%`}></i></div><small>{s.with_manual_subtitles.toLocaleString()} written by people</small></div>
    <div><span>With comments</span><b>{share(s.with_comments, s.videos)}</b><div class="meter"><i style:width={`${pct(s.with_comments, s.videos)}%`}></i></div><small>{s.with_live_chat ? `${s.with_live_chat.toLocaleString()} with live chat` : "no live chats"}</small></div>
  </div>
  {#if s.files_read < withFile}
    <p class="tk-hint">Sizes and codecs cover {s.files_read.toLocaleString()} of {withFile.toLocaleString()} files so far: the background job “File details” reads the rest (<a href="/background">Background</a>).</p>
  {/if}
  {#if s.without_file}<p class="tk-hint">{s.without_file.toLocaleString()} videos have no media file (only their metadata is kept).</p>{/if}

  <div class="tk-metric" role="radiogroup" aria-label="Measure by">
    <span>Measured by</span>
    <div class="tk-seg">{#each METRICS as [k, label] (k)}<button class:on={metric === k} role="radio" aria-checked={metric === k} onclick={() => (metric = k)}>{label}</button>{/each}</div>
  </div>

  <div class="tk-stats-grid">
    <section class="tk-card-box tk-wide">
      <h2>Uploaded in</h2>
      <p class="tk-sub">{METRICS.find((m) => m[0] === metric)[1]} by the year YouTube got the video.</p>
      <div class="plot">
        <div class="grid" aria-hidden="true">{#each [1, 0.5, 0] as g}<span style:bottom={`${g * 100}%`}>{g ? fmt(axis * g) : ""}</span>{/each}</div>
        <div class="cols" role="img" aria-label="By upload year; the table below has the numbers">
          {#each years as y (y.key)}<div class="col" data-tip={`${y.key}: ${y.videos.toLocaleString()} videos · ${bytes(y.bytes)} · ${hours(y.seconds)}`}><i style:height={`${(y[metric] / axis) * 100}%`}></i></div>{/each}
        </div>
        <div class="names" aria-hidden="true">{#each years as y (y.key)}<span>{years.length < 14 || +y.key % 5 === 0 ? y.key : ""}</span>{/each}</div>
      </div>
      <details><summary>As a table</summary>
        <table class="tk-ntable">
          <thead><tr><th>Year</th><th>Videos</th><th>Size</th><th>Hours</th></tr></thead>
          <tbody>{#each [...years].reverse() as y (y.key)}<tr><td>{y.key}</td><td>{y.videos.toLocaleString()}</td><td>{bytes(y.bytes)}</td><td>{longHours(y.seconds)}</td></tr>{/each}</tbody>
        </table>
      </details>
    </section>

    {@render mix("Video codec", s.video_codecs, codecName, cat)}
    {@render mix("Resolution", byRes(s.resolutions), (k) => k, ramp)}
    {@render mix("Audio codec", s.audio_codecs, codecName, cat)}
    {@render mix("Container", s.containers, (k) => k.toUpperCase(), cat)}

    <section class="tk-card-box">
      <h2>Biggest channels</h2>
      <p class="tk-sub">The {s.channels.length} channels that take the most space.</p>
      <ol class="rank">
        {#each s.channels as c (c.id)}
          <li data-tip={tip(c, c.name)}>
            <a href={`/channel/${c.id}`}>{c.name}</a>
            <span class="n">{fmt(c[metric])}</span>
            <div class="bar"><i style:width={`${(c[metric] / chanMax) * 100}%`}></i></div>
            <small>{count(c.videos, "video")} · {bytes(c.bytes)} · {hours(c.seconds)}</small>
          </li>
        {/each}
      </ol>
    </section>

    <div>
    <section class="tk-card-box">
      <h2>Subtitles</h2>
      <p class="tk-sub">{s.with_subtitles.toLocaleString()} videos have subtitles ({s.with_manual_subtitles.toLocaleString()} written by people), {s.subtitle_tracks.toLocaleString()} tracks in all.
        {#if s.missing.videos}{s.missing.videos.toLocaleString()} videos still lack {s.missing.tracks.toLocaleString()} tracks the settings want{s.missing.slow ? ` (${s.missing.slow.toLocaleString()} older ones in the slow lane)` : ""}; the nightly refresh brings them.{/if}</p>
      <div class="legend"><span><i class="sw" style:background="var(--viz-1)"></i>By people</span><span><i class="sw" style:background="var(--viz-2)"></i>Automatic</span></div>
      <ol class="rank langs">
        {#each allLangs ? s.languages : s.languages.slice(0, 8) as l (l.lang)}
          <li data-tip={`${lang(l.lang)}: ${l.manual.toLocaleString()} by people · ${l.auto.toLocaleString()} automatic · ${share(l.manual + l.auto, s.videos)} of the videos`}>
            <span>{lang(l.lang)}</span>
            <span class="n">{(l.manual + l.auto).toLocaleString()}</span>
            <div class="bar two" style:width={`${((l.manual + l.auto) / langMax) * 100}%`}>
              {#if l.manual}<i style:flex-grow={l.manual} style:background="var(--viz-1)"></i>{/if}{#if l.auto}<i style:flex-grow={l.auto} style:background="var(--viz-2)"></i>{/if}
            </div>
            <small>{l.manual.toLocaleString()} by people · {l.auto.toLocaleString()} automatic</small>
          </li>
        {/each}
      </ol>
      {#if s.languages.length > 8}<button class="tk-btn small more" onclick={() => (allLangs = !allLangs)}>{allLangs ? "Fewer languages" : `All ${s.languages.length} languages`}</button>{/if}
    </section>

    <section class="tk-card-box">
      <h2>Comments and chat</h2>
      <p class="tk-sub">{s.with_comments.toLocaleString()} videos with kept comments{s.missing.videos_without_comments ? `; ${s.missing.videos_without_comments.toLocaleString()} more show comments on YouTube that are not kept yet` : ""}. {s.with_live_chat.toLocaleString()} streams with their live chat.</p>
    </section>
    </div>
    {#if session.me?.admin}
      <section class="tk-card-box tk-big tk-wide">
        <h2>Big files</h2>
        <p class="tk-sub">Kept files above a resolution, downloaded again smaller: only the media file changes (the smaller side counts, so a portrait 1080×1920 video is 1080p).</p>
        <form class="tk-inline" onsubmit={(e) => (e.preventDefault(), findBig())}>
          <label>above <select class="tk-input" bind:value={crit.above}>{#each [720, 1080, 1440] as h}<option value={h}>{h}p</option>{/each}</select></label>
          <label>bigger than <input class="tk-input tk-num" type="number" min="0" step="0.5" bind:value={crit.min_gib} /> GiB</label>
          <label>at least <input class="tk-input tk-num" type="number" min="0" bind:value={crit.min_minutes} /> min</label>
          <button class="tk-btn">Find</button>
        </form>
        {#if big}
          <p class="tk-sub">{big.files.length.toLocaleString()} files, {bytes(big.bytes)}{big.unread ? ` (${big.unread.toLocaleString()} files not read yet are not counted)` : ""}.</p>
          {#if big.files.length}
            <table class="tk-ntable">
              <tbody>
                {#each big.files.slice(0, 12) as f (f.id)}
                  <tr><td><a href={`/watch/${f.id}`}>{f.title}</a> <span class="tk-sub">{f.channel_name}</span></td><td>{f.res}p</td><td>{hours(f.seconds)}</td><td>{bytes(f.bytes)}</td><td>{f.queued ? "queued" : ""}</td></tr>
                {/each}
              </tbody>
            </table>
            {#if big.files.length > 12}<p class="tk-sub">… and {(big.files.length - 12).toLocaleString()} more.</p>{/if}
            <button class="tk-btn primary" disabled={!big.files.some((f) => !f.queued)} onclick={queueBig}>Download them again at most {big.above}p</button>
          {/if}
        {/if}
        {#if bigMsg}<p class={bigMsg.bad ? "tk-error" : "tk-ok"}>{bigMsg.text}</p>{/if}
      </section>
    {/if}
  </div>
{/if}
{#if tipText}<div class="tk-viztip" style:left={`${tipX}px`} style:top={`${tipY}px`} style:translate={tipX > innerWidth / 2 ? "calc(-100% - 12px) -120%" : "12px -120%"}>{tipText}</div>{/if}
</div>

<style>
  /* The six colours of the parts and their order are checked for each brightness: neighbours stay apart for every kind
     of colour vision. Everything that is one thing (years, channels, resolution from large to small) takes the
     palette's own colour. */
  .tk-statpage {
    --viz-1: light-dark(#257de0, #338ced); --viz-2: light-dark(#f47230, #e76624); --viz-3: light-dark(#00b894, #00a888);
    --viz-4: light-dark(#f2a600, #d28e05); --viz-5: light-dark(#ee7fac, #e24d8b); --viz-6: light-dark(#008a17, #0aac23);
    --viz-other: color-mix(in oklab, var(--ink) 38%, var(--panel));
    --viz-r1: color-mix(in oklab, var(--accent), var(--ink) 45%); --viz-r2: color-mix(in oklab, var(--accent), var(--ink) 15%);
    --viz-r3: color-mix(in oklab, var(--accent) 84%, var(--panel)); --viz-r4: color-mix(in oklab, var(--accent) 66%, var(--panel));
    --viz-r5: color-mix(in oklab, var(--accent) 50%, var(--panel)); --viz-r6: color-mix(in oklab, var(--accent) 35%, var(--panel));
    max-width: 1320px;
  }
  .tk-tiles { display: grid; grid-template-columns: repeat(auto-fit, minmax(170px, 1fr)); gap: 20px 0; margin: 6px 0 26px; }
  .tk-tiles > div { display: flex; flex-direction: column; padding: 0 22px; border-left: 1px solid var(--line); }
  .tk-tiles > div:first-child { padding-left: 0; border: 0; }
  .tk-tiles span { color: var(--soft); font-weight: 600; }
  .tk-tiles b { font: 800 34px/1.2 var(--title); letter-spacing: -.03em; white-space: nowrap; }
  .tk-tiles small { color: var(--soft); font-size: 13.5px; }
  .meter { height: 6px; margin: 5px 0 6px; border-radius: 3px; background: var(--press); overflow: hidden; }
  .meter i { display: block; height: 100%; border-radius: 3px; background: var(--fill); }
  .tk-metric { position: sticky; top: 0; z-index: 3; display: flex; align-items: center; gap: 12px; margin: 0 -4px 6px; padding: 8px 4px; background: var(--panel); font-weight: 600; }
  .tk-stats-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 14px; align-items: start; }
  .tk-stats-grid > section, .tk-stats-grid > div > :last-child { margin: 0; }
  .tk-wide { grid-column: 1 / -1; }
  .stack { display: flex; gap: 2px; height: 22px; margin: 14px 0 12px; }
  .stack i { min-width: 3px; }
  .stack i:first-child { border-radius: 5px 0 0 5px; }
  .stack i:last-child { border-radius: 0 5px 5px 0; }
  .stack i:only-child { border-radius: 5px; }
  .sw { display: inline-block; width: 11px; height: 11px; margin-right: 9px; border-radius: 3px; vertical-align: -1px; }
  td.share { font-weight: 700; }
  .plot { position: relative; margin: 26px 0 14px; padding-left: 76px; }
  .grid { position: absolute; inset: 0 0 26px; }
  .grid span { position: absolute; left: 0; right: 0; height: 0; color: var(--soft); font-size: 12.5px; line-height: 0; font-variant-numeric: tabular-nums; }
  .grid span::after { content: ""; position: absolute; inset: 0 0 auto 76px; height: 1px; background: var(--line); }
  .cols, .names { position: relative; display: grid; grid-auto-flow: column; grid-auto-columns: minmax(0, 1fr); gap: 2px; }
  .cols { height: 230px; }
  .col { display: flex; align-items: flex-end; justify-content: center; }
  .col i { width: 100%; max-width: 56px; border-radius: 4px 4px 0 0; background: var(--fill); }
  .col:hover { background: var(--hover); }
  .names { height: 26px; align-items: end; color: var(--soft); font-size: 12.5px; text-align: center; font-variant-numeric: tabular-nums; }
  .names span { display: flex; justify-content: center; white-space: nowrap; }
  summary { color: var(--soft); font-weight: 600; font-size: 14px; }
  .rank { display: grid; gap: 13px; margin: 14px 0 0; padding: 0; list-style: none; }
  .rank li { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 5px 12px; }
  .rank li > :first-child { overflow: hidden; font-weight: 600; text-overflow: ellipsis; white-space: nowrap; }
  .rank a:hover { color: var(--accent); }
  .rank .n { font-weight: 700; font-variant-numeric: tabular-nums; }
  .rank :is(.bar, small) { grid-column: 1 / -1; }
  .rank small { color: var(--soft); font-size: 13px; margin-top: -3px; }
  .bar { height: 10px; }
  .bar i { display: block; height: 100%; min-width: 3px; border-radius: 0 4px 4px 0; background: var(--fill); }
  .bar.two { display: flex; gap: 2px; }
  .bar.two i:not(:last-child) { border-radius: 0; }
  .legend { display: flex; gap: 18px; margin-top: 10px; color: var(--soft); font-size: 13.5px; }
  .more { margin-top: 16px; }
  .tk-viztip { position: fixed; z-index: 50; max-width: 340px; padding: 7px 11px; border-radius: 9px; background: var(--ink); color: var(--panel); font-size: 13.5px; font-weight: 550; pointer-events: none; font-variant-numeric: tabular-nums; }
  .tk-big form { margin: 12px 0; gap: 10px 16px; }
  .tk-big form label { display: flex; align-items: center; gap: 8px; }
  .tk-big .tk-num { width: 80px; }
  .tk-big .tk-btn.primary { margin-top: 14px; }
  @media (max-width: 1000px) { .tk-stats-grid { grid-template-columns: minmax(0, 1fr); } }
  @media (max-width: 860px) {
    .tk-tiles { grid-template-columns: 1fr 1fr; gap: 18px 16px; }
    .tk-tiles > div { padding: 0; border: 0; }
    .tk-tiles b { font-size: 28px; }
    .cols { height: 170px; }
    .plot { padding-left: 62px; }
    .grid span::after { left: 62px; }
    .tk-ntable { font-size: 13px; }
    .tk-ntable :is(th, td) { padding-inline: 4px; }
    .tk-big td:nth-child(3) { display: none; }
  }
</style>
