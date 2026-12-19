<script>
  // The transcript: every cue of one subtitle track, the current line highlighted and kept in view (unless the
  // viewer scrolled the list in the last few seconds); a click seeks there.
  import { duration } from "../format.js";
  import { captionLangs, cueIndex, orderTracks, parseVtt, preferredTrack, trackName } from "../text.js";
  import { settings } from "../settings.svelte.js";
  let { subtitles = [], language = null, time = 0, onseek } = $props();

  const label = (s) => (s.auto ? `${s.lang}.auto` : s.lang);
  // The captions' track if any, else the best guess (the page remounts this per video).
  const first = () => preferredTrack(subtitles, language, captionLangs(settings.captionLangs));
  let chosen = $state(first());
  let cues = $state([]);
  let error = $state(null);
  let list = $state();
  let userScrolled = 0;

  $effect(() => {
    const s = subtitles.find((x) => label(x) === chosen);
    if (!s) return;
    error = null;
    cues = [];
    fetch(s.url, { credentials: "same-origin" })
      .then((r) => (r.ok ? r.text() : Promise.reject(new Error(r.status === 404 ? "this track was kept only in its original format" : `HTTP ${r.status}`))))
      .then((t) => (cues = parseVtt(t)), (e) => (error = e.message));
  });

  const current = $derived(cueIndex(cues, time));
  $effect(() => {
    const el = list?.children[current];
    if (!el || Date.now() - userScrolled < 4000) return;
    list.scrollTo({ top: el.offsetTop - list.clientHeight / 3, behavior: "smooth" });
  });
</script>

<div class="tk-transcript">
  {#if subtitles.length > 1}
    <select class="tk-input" bind:value={chosen} aria-label="Transcript language">
      {#each orderTracks(subtitles, captionLangs(settings.captionLangs)) as s}<option value={label(s)}>{trackName(s)}</option>{/each}
    </select>
  {/if}
  {#if error}<p class="tk-sub">Could not load the transcript: {error}.</p>{/if}
  <ol bind:this={list} onwheel={() => (userScrolled = Date.now())} ontouchmove={() => (userScrolled = Date.now())}>
    {#each cues as c, i}
      <li class:on={i === current}><button onclick={() => onseek(c.start)}><span class="t">{duration(c.start)}</span><span>{c.text}</span></button></li>
    {/each}
  </ol>
</div>
