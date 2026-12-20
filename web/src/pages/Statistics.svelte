<script>
  // The library in numbers: GET /api/v1/stats/library. Sizes and codecs cover the files whose details the
  // upkeep pass has read; the page says so while it is not done.
  import { onMount } from "svelte";
  import { get, post } from "../lib/api.js";
  import { session } from "../lib/session.svelte.js";
  import { hours } from "../lib/format.js";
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
  const yearMax = $derived(Math.max(1, ...years.map((y) => y[metric])));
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
    if (!confirm(`Download ${n} videos again at most ${big.above}p? Each new file takes the old one's place once it is in; subtitles, comments and history stay.`)) return;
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
    <h3>{title}</h3>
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
<div class="tk-section-head"><h2>Statistics</h2></div>
{#if error}
  <p class="tk-error">The numbers could not be loaded: {error}</p>
{:else if !s}
  <p class="tk-empty">Loading…</p>
{:else}
  <div class="tk-tiles">
    <div><span>Videos</span><b>{s.videos.toLocaleString()}</b><small>{s.videos ? `${Math.round(s.seconds / s.videos / 60)} min on average` : ""}</small></div>
    <div><span>To watch</span><b>{longHours(s.seconds)}</b><small>{Math.round(s.seconds / 86400).toLocaleString()} days without a break</small></div>
    <div><span>On disk{s.files_read < withFile ? " so far" : ""}</span><b>{bytes(s.bytes)}</b><small>{s.files_read ? `${bytes(s.bytes / s.files_read)} a video` : ""}</small></div>
    <div><span>With subtitles</span><b>{share(s.with_subtitles, s.videos)}</b><div class="meter"><i style:width={`${pct(s.with_subtitles, s.videos)}%`}></i></div><small>{s.with_manual_subtitles.toLocaleString()} written by people</small></div>
    <div><span>With comments</span><b>{share(s.with_comments, s.videos)}</b><div class="meter"><i style:width={`${pct(s.with_comments, s.videos)}%`}></i></div><small>{s.with_live_chat ? `${s.with_live_chat.toLocaleString()} with live chat` : "no live chats"}</small></div>
  </div>
  {#if s.files_read < withFile}
    <p class="tk-hint">Sizes and codecs cover {s.files_read.toLocaleString()} of {withFile.toLocaleString()} files so far: the background job “File details” reads the rest (<a href="/background">Background</a>).</p>
  {/if}
  {#if s.without_file}<p class="tk-hint">{s.without_file.toLocaleString()} videos have no media file (only their metadata is kept).</p>{/if}

  <div class="tk-chips tk-metric" role="radiogroup" aria-label="Measure shares by">
    <span class="lbl">Shares by</span>
    {#each METRICS as [k, label] (k)}
      <button class="tk-chip" class:on={metric === k} role="radio" aria-checked={metric === k} onclick={() => (metric = k)}>{label}</button>
    {/each}
  </div>

  <div class="tk-stats-grid">
    {@render mix("Video codec", s.video_codecs, codecName, cat)}
    {@render mix("Resolution", byRes(s.resolutions), (k) => k, ramp)}
    {@render mix("Audio codec", s.audio_codecs, codecName, cat)}
    {@render mix("Container", s.containers, (k) => k.toUpperCase(), cat)}

    <section class="tk-card-box tk-wide">
      <h3>Uploaded in</h3>
      <p class="tk-sub">{METRICS.find((m) => m[0] === metric)[1]} by the year YouTube got the video.</p>
      <div class="cols" role="img" aria-label="By upload year">
        {#each years as y (y.key)}
          <div class="col" data-tip={`${y.key}: ${y.videos.toLocaleString()} videos · ${bytes(y.bytes)} · ${hours(y.seconds)}`}>
            <span class="v">{y[metric] === yearMax ? fmt(y[metric]) : ""}</span>
            <i style:height={`${(y[metric] / yearMax) * 100}%`}></i>
            <span class="y">{+y.key % 5 === 0 || y === years[0] || y === years.at(-1) ? y.key : ""}</span>
          </div>
        {/each}
      </div>
      <details class="tk-sub"><summary>As a table</summary>
        <table class="tk-ntable">
          <thead><tr><th>Year</th><th>Videos</th><th>Size</th><th>Hours</th></tr></thead>
          <tbody>{#each [...years].reverse() as y (y.key)}<tr><td>{y.key}</td><td>{y.videos.toLocaleString()}</td><td>{bytes(y.bytes)}</td><td>{longHours(y.seconds)}</td></tr>{/each}</tbody>
        </table>
      </details>
    </section>

    <section class="tk-card-box">
      <h3>Biggest channels</h3>
      <p class="tk-sub">The {s.channels.length} channels that take the most space.</p>
      <ol class="rank">
        {#each s.channels as c (c.id)}
          <li data-tip={tip(c, c.name)}>
            <a href={`/channel/${c.id}`}>{c.name}</a>
            <span class="n">{fmt(c[metric])}</span>
            <div class="bar"><i style:width={`${(c[metric] / chanMax) * 100}%`}></i></div>
            <small>{c.videos.toLocaleString()} videos · {bytes(c.bytes)} · {hours(c.seconds)}</small>
          </li>
        {/each}
      </ol>
    </section>

    <section class="tk-card-box">
      <h3>Subtitles</h3>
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
      {#if s.languages.length > 8}<button class="tk-btn tk-more" onclick={() => (allLangs = !allLangs)}>{allLangs ? "Fewer languages" : `All ${s.languages.length} languages`}</button>{/if}
    </section>

    <section class="tk-card-box">
      <h3>Comments and chat</h3>
      <p class="tk-sub">{s.with_comments.toLocaleString()} videos with kept comments{s.missing.videos_without_comments ? `; ${s.missing.videos_without_comments.toLocaleString()} more show comments on YouTube that are not kept yet` : ""}. {s.with_live_chat.toLocaleString()} streams with their live chat.</p>
    </section>
    {#if session.me?.admin}
      <section class="tk-card-box tk-big tk-wide">
        <h3>Big files</h3>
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
{#if tipText}<div class="tk-viztip" style:left={`${tipX}px`} style:top={`${tipY}px`}>{tipText}</div>{/if}
</div>

<style>
  /* Chart colors: six categorical slots and a six-step ramp, validated against the card surface in each theme. */
  .tk-statpage {
    --viz-1: #338ced; --viz-2: #e76624; --viz-3: #00a888; --viz-4: #d28e05; --viz-5: #e24d8b; --viz-6: #0aac23;
    --viz-other: #5c6370;
    --viz-r1: #cce3fd; --viz-r2: #9dc8f7; --viz-r3: #6aabf1; --viz-r4: #338ced; --viz-r5: #2370cd; --viz-r6: #1757ac;
  }
  :global(:root[data-theme="light"]) .tk-statpage {
    --viz-1: #257de0; --viz-2: #f47230; --viz-3: #00b894; --viz-4: #f2a600; --viz-5: #ee7fac; --viz-6: #008a17;
    --viz-other: #a3a8b2;
    --viz-r1: #0e3d7e; --viz-r2: #1757ac; --viz-r3: #2370cd; --viz-r4: #338ced; --viz-r5: #6aabf1; --viz-r6: #84b9f3;
  }
  .tk-tiles { display: grid; grid-template-columns: repeat(auto-fit, minmax(10rem, 1fr)); gap: 8px; margin-bottom: 12px; max-width: 80rem; }
  .tk-tiles > div { background: var(--card-bg); border-radius: var(--radius); box-shadow: var(--shadow-card); padding: 12px 14px; display: flex; flex-direction: column; gap: 2px; }
  .tk-tiles span { font-size: 12px; color: var(--txt-dim); }
  .tk-tiles b { font-size: 1.6rem; color: var(--heading); font-weight: 600; font-variant-numeric: tabular-nums; line-height: 1.2; }
  .tk-tiles small { font-size: 12px; color: var(--txt-faint); }
  .meter { height: 4px; border-radius: 2px; background: var(--bg-active); margin: 4px 0 2px; overflow: hidden; }
  .meter i { display: block; height: 100%; background: var(--accent); border-radius: 2px; }
  .tk-metric { margin: 4px 0 10px; }
  .tk-metric .lbl { font-size: .84rem; color: var(--txt-dim); margin-right: 2px; }
  .tk-stats-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 28rem), 1fr)); gap: 8px; max-width: 80rem; align-items: start; }
  .tk-stats-grid section { margin: 0; }
  .tk-stats-grid h3 { margin: 0 0 .5rem; font-size: 1rem; }
  .tk-wide { grid-column: 1 / -1; }
  .stack { display: flex; gap: 2px; height: 14px; margin: .6rem 0 .7rem; }
  .stack i { min-width: 3px; height: 100%; }
  .stack i:first-child { border-radius: 4px 0 0 4px; }
  .stack i:last-child { border-radius: 0 4px 4px 0; }
  .stack i:only-child { border-radius: 4px; }
  .sw { display: inline-block; width: 10px; height: 10px; border-radius: 3px; margin-right: 8px; vertical-align: -1px; }
  .tk-ntable { width: 100%; border-collapse: collapse; font-size: 13px; }
  .tk-ntable th { text-align: right; font-weight: 500; color: var(--txt-dim); font-size: 12px; padding: 2px 6px; }
  .tk-ntable td { text-align: right; padding: 4px 6px; font-variant-numeric: tabular-nums; white-space: nowrap; border-top: 1px solid var(--line-soft); }
  .tk-ntable tbody tr:hover td { background: var(--bg-hover); }
  .tk-ntable td:first-child, .tk-ntable th:first-child { text-align: left; white-space: normal; overflow-wrap: break-word; min-width: 7rem; }
  .tk-ntable td.share { color: var(--heading); font-weight: 600; }
  .cols { display: grid; grid-auto-flow: column; grid-auto-columns: 1fr; gap: 2px; height: 180px; margin: .8rem 0 .3rem; padding-top: 1.1rem; }
  .col { display: grid; grid-template-rows: 1fr auto; align-items: end; position: relative; cursor: default; }
  .col i { display: block; min-height: 1px; background: var(--viz-1); border-radius: 4px 4px 0 0; grid-row: 1; }
  .col:hover i { filter: brightness(1.25); }
  .col .v { position: absolute; top: -1.1rem; left: 50%; transform: translateX(-50%); font-size: 11px; color: var(--heading); white-space: nowrap; font-variant-numeric: tabular-nums; }
  .col .y { grid-row: 2; font-size: 11px; color: var(--txt-dim); text-align: center; padding-top: 4px; border-top: 1px solid var(--line); box-sizing: border-box; height: 1.3rem; line-height: 1; white-space: nowrap; }
  details summary { cursor: pointer; margin-top: .3rem; }
  .rank { list-style: none; margin: .5rem 0 0; padding: 0; display: grid; gap: 8px; }
  .rank li { display: grid; grid-template-columns: 1fr auto; column-gap: 8px; row-gap: 3px; font-size: 13px; }
  .rank li > :first-child { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .rank .n { font-variant-numeric: tabular-nums; color: var(--heading); font-weight: 600; }
  .rank .bar { grid-column: 1 / -1; }
  .rank small { grid-column: 1 / -1; color: var(--txt-faint); font-size: 11.5px; display: none; }
  .rank li:hover small { display: block; }
  .bar { height: 8px; border-radius: 4px; background: var(--bg-active); overflow: hidden; }
  .bar i { display: block; height: 100%; background: var(--viz-1); border-radius: 4px; }
  .bar.two { display: flex; gap: 2px; background: none; }
  .bar.two i { border-radius: 0; min-width: 2px; }
  .bar.two i:first-child { border-radius: 4px 0 0 4px; }
  .bar.two i:last-child { border-radius: 0 4px 4px 0; }
  .bar.two i:only-child { border-radius: 4px; }
  .legend { display: flex; gap: 14px; font-size: 12px; color: var(--txt-dim); margin: .5rem 0 0; }
  .legend .sw { margin-right: 6px; }
  .tk-more { margin-top: .7rem; }
  .tk-viztip { position: fixed; z-index: 50; pointer-events: none; transform: translate(12px, -120%); background: var(--bg-elev); color: var(--txt); box-shadow: var(--shadow-pop); border-radius: var(--radius-sm); padding: 5px 9px; font-size: 12px; max-width: 22rem; font-variant-numeric: tabular-nums; }
  .tk-big form { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin: 6px 0; }
  .tk-big .tk-num { width: 5rem; }
  .tk-big td:first-child { max-width: 32rem; }
  @media (max-width: 600px) { .tk-stats-grid { grid-template-columns: 1fr; } .tk-tiles { grid-template-columns: 1fr 1fr; } .cols { height: 140px; } }
  @media (hover: none) { .rank small { display: block; } }
</style>
