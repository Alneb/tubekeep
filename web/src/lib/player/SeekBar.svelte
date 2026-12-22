<script>
  // The one seek bar: what is buffered, what was played, SponsorBlock segments in their colours, gaps between
  // chapters, the "most replayed" curve above it, and the time + chapter under the pointer. The mouse seeks as it
  // drags; a finger seeks once, where it lets go: every step of a drag was a request to the server.
  import { duration as fmt } from "../format.js";
  import { BY_ID, isPoint } from "./sponsorblock.js";

  let { duration = 0, time = 0, buffered = [], chapters = [], heatmap = [], segments = [], onseek, onscrub } = $props();

  let bar = $state();
  let hover = $state(null); // seconds under the pointer
  let dragging = $state(false);
  let finger = false;
  // Where the bar stands: under the finger while it drags, else at the playhead.
  let held = $state(null);
  const shown = $derived(held ?? time);

  const pct = (t) => (duration > 0 ? Math.min(100, Math.max(0, (t / duration) * 100)) : 0);
  const at = (e) => {
    const r = bar.getBoundingClientRect();
    return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)) * duration;
  };
  const chapterAt = (t) => chapters.findLast?.((c) => c.start_s <= t) ?? [...chapters].reverse().find((c) => c.start_s <= t);

  // The curve as one SVG path over a 1000×100 box: x by time, y up for "replayed more".
  const curve = $derived.by(() => {
    if (!heatmap.length || !duration) return "";
    const pts = heatmap.map((h) => [((h.start_s + h.end_s) / 2 / duration) * 1000, 100 - h.value * 90]);
    return `M0,100 L0,${pts[0][1].toFixed(1)} ${pts.map(([x, y]) => `L${x.toFixed(1)},${y.toFixed(1)}`).join(" ")} L1000,${pts[pts.length - 1][1].toFixed(1)} L1000,100 Z`;
  });

  function down(e) {
    if (!duration || e.button > 0) return;
    bar.setPointerCapture(e.pointerId);
    dragging = true;
    finger = e.pointerType !== "mouse";
    onscrub?.(true);
    hover = at(e);
    if (finger) held = hover;
    else onseek(hover);
  }
  function move(e) {
    hover = at(e);
    if (!dragging) return;
    if (finger) held = hover;
    else onseek(hover);
  }
  function up(e) {
    if (!dragging) return;
    dragging = false;
    held = null;
    if (finger) hover = null;
    // Taken away (a call, the phone's own gesture): stay where the video was.
    if (e.type !== "pointercancel") onseek(at(e));
    onscrub?.(false);
  }
</script>

<div class="tk-seek" class:active={hover !== null || dragging} class:dragging>
  {#if curve}
    <svg class="tk-seek-heat" viewBox="0 0 1000 100" preserveAspectRatio="none" aria-hidden="true"><path d={curve} /></svg>
  {/if}
  <div bind:this={bar} class="tk-seek-hit" role="slider" tabindex="0" aria-label="Seek"
    aria-valuemin="0" aria-valuemax={Math.round(duration)} aria-valuenow={Math.round(time)} aria-valuetext={`${fmt(time)} of ${fmt(duration)}`}
    onpointerdown={down} onpointermove={move} onpointerup={up} onpointercancel={up} onpointerleave={() => !dragging && (hover = null)}>
    <div class="tk-seek-track">
      {#each buffered as [s, e]}<div class="tk-seek-buf" style:left="{pct(s)}%" style:width="{pct(e) - pct(s)}%"></div>{/each}
      <div class="tk-seek-played" style:width="{pct(shown)}%"></div>
      {#if hover !== null}<div class="tk-seek-ghost" style:width="{pct(hover)}%"></div>{/if}
      {#each segments as s (s.uuid)}
        {#if isPoint(s)}
          <div class="tk-seek-point" style:left="{pct(s.start_s)}%" style:background={BY_ID[s.category]?.color} title={BY_ID[s.category]?.name}></div>
        {:else}
          <div class="tk-seek-sb" style:left="{pct(s.start_s)}%" style:width="{pct(s.end_s) - pct(s.start_s)}%" style:background={BY_ID[s.category]?.color}></div>
        {/if}
      {/each}
      {#each chapters as c}{#if c.start_s > 0}<div class="tk-seek-gap" style:left="{pct(c.start_s)}%"></div>{/if}{/each}
    </div>
    <div class="tk-seek-knob" style:left="{pct(shown)}%"></div>
    {#if hover !== null}
      {@const ch = chapterAt(hover)}
      {@const sb = segments.find((s) => !isPoint(s) && hover >= s.start_s && hover < s.end_s)}
      <div class="tk-seek-tip" style:left="clamp(3rem, {pct(hover)}%, calc(100% - 3rem))">
        {#if sb}<span class="tk-seek-tip-sb" style:color={BY_ID[sb.category]?.color}>{BY_ID[sb.category]?.name}</span>{/if}
        {#if ch?.title}<span>{ch.title}</span>{/if}
        <b>{fmt(hover)}</b>
      </div>
    {/if}
  </div>
</div>
