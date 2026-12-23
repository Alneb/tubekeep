<script module>
  // Which player holds the page's one media session: shared by all players, so the old player's teardown (which may
  // run after the next video's player has mounted) never undoes the new one's.
  const media = { owner: null };
</script>

<script>
  // tubekeep's player: custom controls over the browser's <video>. What it adds over the browser's own:
  // - the seek bar with chapters, the heatmap and SponsorBlock segments (SeekBar.svelte);
  // - SponsorBlock acted on at every frame (requestVideoFrameCallback; timeupdate and seeked as fallback),
  //   per category: skip (with Undo), mute, ask, show;
  // - YouTube's keys (keys.js), speed 0.25–3× with the pitch kept, captions drawn by us (any style, the same
  //   cues as the transcript), theater / fullscreen / picture-in-picture, lock-screen controls (Media Session),
  //   full screen turned to the video's shape;
  // - two sets of controls over the same engine: the row below for a mouse, TouchControls.svelte for fingers. The
  //   pointer used last decides, not the width, so a laptop with a touch screen gets both. The choices of either are
  //   the app's menu (Menu.svelte): a popup, or a sheet;
  // - progress saved every 10 s of playback, on pause, when the tab is hidden and on leaving;
  // - a clear message, with the download, when the browser cannot play the file.
  import { onMount, untrack } from "svelte";
  import Icon from "../Icon.svelte";
  import Menu from "../Menu.svelte";
  import SeekBar from "./SeekBar.svelte";
  import TouchControls from "./TouchControls.svelte";
  import { duration as fmt } from "../format.js";
  import { captionLangs, cuesAt, orderTracks, parseVtt, pickTrack, preferredTrack, trackName } from "../text.js";
  import { KEYS, SPEEDS, keyAction, stepSpeed } from "./keys.js";
  import { BY_ID, askAt, highlight, muteAt, skipFrom } from "./sponsorblock.js";
  import { now as strip } from "./now.svelte.js";
  import { CAPTION_BGS, setSetting, settings } from "../settings.svelte.js";

  let {
    v, // the video, as GET /videos/{id} gives it
    chapters = [],
    heatmap = [],
    time = $bindable(0), // the playhead, updated ~4×/s (for the transcript and the chat)
    onprogress, // (seconds, video id) => Promise: save the position
    onended,
    next = null, // { id, title } of the video after this one
    start = null, // seconds to start at (`?t=`), over the saved position
    onnext,
    away = false, // the page is not shown (a phone, looking around while it plays): no keys, no picture
    autostart = false, // came from the video before: goes on playing
    onback, // the way back from the page, for the touch controls (none: only full screen can be left)
  } = $props();

  let root = $state();
  let video = $state();
  let now = $state(0); // the playhead at frame rate, for the seek bar and the captions
  // The page remounts the player per video ({#key}), so the first value is the right one.
  const indexed = () => v.duration_s || 0;
  let dur = $state(indexed());
  let playing = $state(false);
  let started = $state(false);
  let buffered = $state([]);
  let scrubbing = $state(false);
  let idle = $state(false);
  let menu = $state(null); // null | { page, anchor, sheet }
  let osd = $state(null); // { text, side, n }
  let toast = $state(null); // { text, undo }
  let error = $state(null);
  let noPicture = $state(false);
  let buffering = $state(false); // waiting for data: a spinner, shown after a short delay so quick seeks don't flash it
  let bufferTimer;
  function waitingOn() { clearTimeout(bufferTimer); bufferTimer = setTimeout(() => (buffering = true), 250); }
  function waitingOff() { clearTimeout(bufferTimer); buffering = false; }
  let full = $state(false);
  let sbMuted = $state(false);
  let ask = $state(null);
  let cues = $state([]);
  let lastSaved = 0;
  const me = {}; // this player, as the media session's owner (see the module script)
  // This player's video, fixed: the last save runs as the player goes, when the page may already show another.
  const vid = untrack(() => v.id);
  let undone = new Set();

  const segments = $derived(Array.isArray(v.sponsorblock?.segments) ? v.sponsorblock.segments : []);
  const hl = $derived(highlight(segments));
  const actionOf = (c) => settings[`sb_${c}`] ?? "show";
  const subs = $derived(v.subtitles ?? []);
  const label = (s) => (s.auto ? `${s.lang}.auto` : s.lang);
  const subName = (s) => (s ? trackName(s) : "");
  const wanted = $derived(captionLangs(settings.captionLangs));
  const menuSubs = $derived(orderTracks(subs, wanted));
  // The track shown: on opening, the first wanted language the video has, when captions are on.
  let capLabel = $state(untrack(() => (settings.captionsOn ? pickTrack(v.subtitles ?? [], captionLangs(settings.captionLangs)) : "")));
  const capText = $derived(capLabel ? cuesAt(cues, now).map((c) => c.text).join("\n") : "");
  const chapterNow = $derived(chapters.findLast?.((c) => c.start_s <= now) ?? null);
  const chapter = $derived(chapterNow?.title ?? "");

  // ---- captions: the chosen track's cues, fetched once per track
  const cueCache = new Map();
  $effect(() => {
    const s = subs.find((x) => label(x) === capLabel);
    if (!s) return void (cues = []);
    if (cueCache.has(s.url)) return void (cues = cueCache.get(s.url));
    fetch(s.url, { credentials: "same-origin" })
      .then((r) => (r.ok ? r.text() : Promise.reject(new Error(`HTTP ${r.status}`))))
      .then((t) => cueCache.set(s.url, parseVtt(t)) && capLabel === label(s) && (cues = cueCache.get(s.url)))
      .catch(() => flash(`Captions ${subName(s)} could not be loaded`));
  });

  // Picture-in-picture shows only the video element, never what we draw over it: while it is open, the same cues go
  // into a native track, which the browser draws in its small window (Firefox/Zen and Chrome do). An iPhone's full
  // screen is the same case: the video alone.
  let pip = $state(false);
  let pipTrack = null;
  $effect(() => {
    const show = pip && capLabel && cues.length;
    if (!video || (!show && !pipTrack)) return;
    pipTrack ??= video.addTextTrack("captions", "Captions", "");
    pipTrack.mode = "hidden"; // cues can only be changed on a track that is not disabled
    for (const c of [...(pipTrack.cues ?? [])]) pipTrack.removeCue(c);
    if (show) for (const c of cues) pipTrack.addCue(new VTTCue(c.start, c.end, c.text));
    pipTrack.mode = show ? "showing" : "disabled";
  });

  // Choosing here is remembered: captions on or off for the next videos, and the chosen language first.
  function setCaptions(l) {
    capLabel = l;
    setSetting("captionsOn", !!l);
    if (l) {
      const lang = l.split(".")[0];
      setSetting("captionLangs", [lang, ...wanted.filter((w) => w.toLowerCase() !== lang.toLowerCase())].slice(0, 20));
    }
    flash(l ? `Captions: ${subName(subs.find((s) => label(s) === l))}` : "Captions off");
  }
  function toggleCaptions() {
    if (!subs.length) return flash("No captions for this video");
    if (capLabel) return setCaptions("");
    setCaptions(preferredTrack(subs, v.language, wanted));
  }

  // ---- the per-frame check
  function tick() {
    if (!video) return;
    const t = video.currentTime;
    now = t;
    if (!scrubbing) {
      const r = skipFrom(segments, t, actionOf, undone);
      if (r) {
        const back = r.segments[0].start_s;
        video.currentTime = Math.min(r.to, video.duration || r.to);
        now = video.currentTime;
        const names = [...new Set(r.segments.map((s) => BY_ID[s.category]?.name ?? s.category))].join(" + ");
        showToast(`Skipped ${names.toLowerCase()}`, () => {
          r.segments.forEach((s) => undone.add(s.uuid));
          video.currentTime = back;
        });
      }
    }
    const m = muteAt(segments, now, actionOf, undone);
    if (m !== sbMuted) {
      sbMuted = m;
      video.muted = settings.muted || m;
    }
    ask = askAt(segments, now, actionOf, undone);
  }

  let frameHandle = 0;
  let lastFrame = 0; // when the frame callback last ran: it never does for a file without picture (audio only)
  function frameLoop() {
    lastFrame = performance.now();
    tick();
    frameHandle = video?.requestVideoFrameCallback(frameLoop) ?? 0;
  }

  // ---- progress
  async function save(force = false) {
    if (!video || !started) return;
    const t = video.currentTime;
    if (!force && Math.abs(t - lastSaved) < 10) return;
    lastSaved = t;
    try {
      await onprogress?.(t, vid);
    } catch {}
  }

  // ---- transient messages
  let osdTimer, toastTimer, idleTimer;
  function flash(text, side = 0) {
    osd = { text, side, n: (osd?.n ?? 0) + 1 };
    clearTimeout(osdTimer);
    osdTimer = setTimeout(() => (osd = null), 900);
  }
  function showToast(text, undo) {
    toast = { text, undo };
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = null), 5000);
  }
  function wake() {
    idle = false;
    clearTimeout(idleTimer);
    idleTimer = setTimeout(() => playing && !menu && !scrubbing && (idle = true), touch ? 3500 : 2500);
  }

  function scrub(on) {
    scrubbing = on;
    wake();
  }

  // ---- commands (buttons and keys alike)
  export function seek(t) {
    if (!video) return;
    video.currentTime = Math.max(0, Math.min(t, (video.duration || dur) - 0.01));
    now = video.currentTime;
    if (video.paused && !started) video.play().catch(() => {});
  }
  function toggle() {
    if (!video || error) return;
    if (video.paused) video.play().catch((e) => flash(e.name === "NotAllowedError" ? "Click to play" : e.message));
    else video.pause();
  }
  function setRate(r) {
    video.playbackRate = r;
    setSetting("speed", r);
    flash(`${r}×`);
  }
  function setVolume(x) {
    x = Math.round(Math.min(1, Math.max(0, x)) * 100) / 100;
    video.volume = x;
    setSetting("volume", x);
    if (x > 0 && settings.muted) toggleMute();
  }
  function toggleMute() {
    setSetting("muted", !settings.muted);
    video.muted = settings.muted || sbMuted;
  }
  async function toggleFull() {
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else if (root.requestFullscreen) {
        await root.requestFullscreen({ navigationUI: "hide" });
        // A phone held upright would show a wide video as a strip: turn with it. Only phones and tablets can.
        const upright = video.videoHeight > video.videoWidth;
        await screen.orientation?.lock?.(upright ? "portrait" : "landscape").catch(() => {});
      } else video.webkitEnterFullscreen?.(); // iPhone Safari: only the video element can go full screen
    } catch {}
  }
  // Cast: the browser's own (Remote Playback API: Chromecast in Chrome and Edge; AirPlay in Safari). The button
  // shows only while a device is in reach; where the browser cannot watch for one, it shows and the prompt says.
  let castable = $state(false);
  $effect(() => {
    const el = video;
    if (!el) return;
    if (el.remote?.watchAvailability) {
      let watch = null;
      el.remote.watchAvailability((a) => (castable = a)).then((id) => (watch = id)).catch(() => (castable = true));
      return () => { if (watch !== null) el.remote.cancelWatchAvailability(watch).catch(() => {}); };
    }
    if (el.webkitShowPlaybackTargetPicker) {
      const seen = (e) => (castable = e.availability === "available");
      el.addEventListener("webkitplaybacktargetavailabilitychanged", seen);
      return () => el.removeEventListener("webkitplaybacktargetavailabilitychanged", seen);
    }
  });
  async function cast() {
    try {
      if (video.remote?.prompt) await video.remote.prompt();
      else video.webkitShowPlaybackTargetPicker?.();
    } catch (e) {
      // Closing the device list is not an error worth showing.
      if (e.name !== "NotAllowedError" && e.name !== "AbortError") flash(`Cast: ${e.message}`);
    }
  }
  async function togglePip() {
    try {
      if (document.pictureInPictureElement) await document.exitPictureInPicture();
      else if (document.pictureInPictureEnabled) await video.requestPictureInPicture();
      else flash("Picture in picture is not available here");
    } catch (e) {
      flash(e.message);
    }
  }

  function run(a) {
    switch (a.do) {
      case "toggle": return toggle();
      case "seekBy": seek(video.currentTime + a.by); return flash(`${a.by > 0 ? "+" : "−"}${Math.abs(a.by)} s`, touch ? Math.sign(a.by) : 0);
      case "seekTo": return seek((video.duration || dur) * a.fraction);
      case "frame":
        if (!video.paused) return;
        return seek(video.currentTime + a.by / 30);
      case "volumeBy": setVolume(video.volume + a.by); return flash(`Volume ${Math.round(video.volume * 100)} %`);
      case "speed": return setRate(stepSpeed(video.playbackRate, a.dir));
      case "start": return seek(0);
      case "end": return seek(video.duration || dur);
      case "fullscreen": return toggleFull();
      case "theater": return setSetting("theater", !settings.theater);
      case "mute": toggleMute(); return flash(settings.muted ? "Muted" : "Sound on");
      case "captions": return toggleCaptions();
      case "pip": return togglePip();
      case "help": return openMenu("keys", gear);
    }
  }

  let engaged = false;
  let keyed = false; // the focus was last moved with the keyboard
  let onPicture = false; // the last press began on the picture, not on a control
  function pointed(e) {
    keyed = false;
    engaged = !!root?.contains(e.target);
    if (!engaged) return;
    const finger = e.pointerType !== "mouse";
    // A phone's browser gives a tap that just misses a button to that button. Here a miss is a tap on the picture,
    // which must never play or pause: what lies exactly under the finger counts.
    const hit = finger && e.target.closest("button") ? document.elementFromPoint(e.clientX, e.clientY) : e.target;
    const picture = !!surface?.contains(hit);
    onPicture = picture;
    // The first touch on a laptop with both: on the picture the finger's controls come at once; on one of the
    // mouse's buttons, only after it has done its work.
    if (finger && !touch) picture ? (touch = true) : setTimeout(() => menu || (touch = true), 400);
    // A finger on a control keeps the controls up; on the picture, the tap itself decides (surfaceUp).
    if (!picture) wake();
  }
  // The click of such a tap still goes to the button: only a press that began on it counts.
  function clicked(e) {
    if (touch && onPicture && e.detail > 0 && !surface?.contains(e.target)) {
      e.stopPropagation();
      e.preventDefault();
    }
  }
  function moved(e) {
    if (e.pointerType !== "mouse") return;
    if (!menu) touch = false;
    wake();
  }
  function onkey(e) {
    if (away || document.querySelector('dialog[open]')) return;
    if (e.key === "Tab") keyed = true;
    // Space plays and pauses also after a click on a button of the player, which keeps the focus. For somebody going
    // through the buttons with Tab, it presses them.
    const a = e.key === " " && !keyed && !menu && root?.contains(e.target) && e.target.tagName === "BUTTON" ? { do: "toggle" } : keyAction(e);
    if (!a || !video) return;
    // Up/Down are the volume only once the player was clicked or tapped (as on YouTube): otherwise they scroll
    // the page, to read the description and the comments.
    if (a.do === "volumeBy" && !engaged && !full) return;
    e.preventDefault();
    run(a);
    wake();
  }

  // ---- the picture. A mouse click plays and pauses, as everywhere on a desktop. A finger's tap only shows or hides
  // the controls, whatever plays; a double tap on a side skips 10 s, and each tap right after it 10 s more. What a tap
  // means is decided by what was on screen when the finger came down.
  const STILL_PX = 14; // a finger never keeps still
  const coarse = matchMedia("(pointer: coarse)");
  let touch = $state(coarse.matches);
  let surface = $state();
  let press = null; // the finger or button that is down: { id, x, y, hidden, closing }
  let lastTap = { t: 0, x: 0 };
  let seekingUntil = 0; // until then a single tap on the same side skips on
  let byMouse = true;
  let hideTimer;
  // For the moment in which a second tap may follow, the controls that the first one brought up let taps through:
  // the button under the finger would take it.
  let tapping = $state(false);
  let tapTimer;
  function expectTap(ms) {
    tapping = true;
    clearTimeout(tapTimer);
    tapTimer = setTimeout(() => (tapping = false), ms);
  }
  function surfaceDown(e) {
    if (!onPicture) return void (press = null);
    byMouse = e.pointerType === "mouse";
    press = e.isPrimary ? { id: e.pointerId, x: e.clientX, y: e.clientY, hidden: idle, closing: performance.now() - menuClosed < 100 } : null;
  }
  function surfaceUp(e) {
    const p = press;
    press = null;
    if (!p || p.id !== e.pointerId || p.closing) return; // the press that closes a menu does nothing else
    if (byMouse) {
      if (e.button === 0) toggle();
      return;
    }
    if (Math.hypot(e.clientX - p.x, e.clientY - p.y) > STILL_PX) return; // a swipe
    clearTimeout(hideTimer);
    const r = root.getBoundingClientRect();
    const x = (e.clientX - r.left) / r.width;
    const side = x < 0.4 ? -1 : x > 0.6 ? 1 : 0;
    const t = performance.now();
    const again = Math.abs(x - lastTap.x) < 0.2 && (t - lastTap.t < 300 || t < seekingUntil);
    lastTap = { t, x };
    expectTap(side && again ? 600 : 300);
    if (side && again) {
      seekingUntil = t + 600;
      run({ do: "seekBy", by: side * 10 });
      if (!p.hidden) wake();
    } else if (p.hidden || again) wake();
    else if (!started) return; // nothing plays yet: the play button stays
    else if (side) hideTimer = setTimeout(() => (idle = true), 280); // unless a second tap comes
    else idle = true;
  }

  // ---- the menu: the same pages for both sets of controls
  let gear = $state(); // the mouse's settings button
  let ctl = $state(); // the seek bar's row: the popup stays above it
  let menuClosed = 0;
  function openMenu(page, anchor) {
    if (menu) return closeMenu();
    wake();
    menu = { page, anchor: anchor?.isConnected ? anchor : root.querySelector('[aria-label="Settings"]'), sheet: touch };
  }
  function closeMenu() {
    menu = null;
    menuClosed = performance.now();
    wake();
  }
  const rateName = (x) => (x === 1 ? "Normal" : `${x}×`);
  const capital = (x) => x[0].toUpperCase() + x.slice(1);
  let height = $state(0); // of the picture, for the quality
  const pages = $derived({
    main: {
      title: "Settings",
      rows: [
        ...(menu?.sheet && next ? [{ icon: "next", label: "Next video", value: next.title, on: () => onnext?.() }] : []),
        { icon: "speed", label: "Speed", value: rateName(settings.speed), to: "speed" },
        { icon: "captions", label: "Captions", value: !subs.length ? "None" : capLabel ? subName(subs.find((s) => label(s) === capLabel)) : "Off", ...(subs.length ? { to: "captions" } : {}) },
        ...(subs.length ? [{ icon: "text", label: "Caption style", value: `${capital(settings.captionSize)}, ${CAPTION_BGS.find(([c]) => c === settings.captionBg)?.[1].toLowerCase() ?? ""}`, to: "style" }] : []),
        ...(chapters.length ? [{ icon: "list", label: "Chapters", value: chapter, to: "chapters" }] : []),
        // Not a choice: the library keeps one file per video.
        ...(height ? [{ icon: "film", label: "Quality", value: `${height}p` }] : []),
        { icon: "headphones", label: "Audio only", toggle: !!(v.audio || settings.audioMode), disabled: v.audio, on: () => setSetting("audioMode", !settings.audioMode) },
        ...(menu?.sheet
          ? [
              { icon: "volumeOff", label: "Mute", toggle: settings.muted, on: toggleMute },
              ...(document.pictureInPictureEnabled ? [{ icon: "pip", label: "Picture in picture", on: togglePip }] : []),
              ...(castable ? [{ icon: "cast", label: "Cast to a device", on: cast }] : []),
            ]
          : [{ icon: "keyboard", label: "Keyboard shortcuts", to: "keys" }]),
        ...(location.pathname.startsWith("/s/") ? [] : [{ icon: "sliders", label: "SponsorBlock and more", href: "/settings#playback" }]),
      ],
    },
    speed: { title: "Speed", titled: true, rows: SPEEDS.map((x) => ({ label: rateName(x), checked: settings.speed === x, on: () => setRate(x) })) },
    captions: {
      title: "Captions",
      rows: [
        { label: "Off", checked: !capLabel, on: () => setCaptions("") },
        ...menuSubs.map((x) => ({ label: subName(x), checked: capLabel === label(x), on: () => setCaptions(label(x)) })),
      ],
    },
    style: {
      title: "Caption style",
      rows: [
        { head: "Size" },
        ...["small", "medium", "large", "huge"].map((x) => ({ label: capital(x), checked: settings.captionSize === x, stay: true, on: () => setSetting("captionSize", x) })),
        { head: "Background" },
        ...CAPTION_BGS.map(([x, name]) => ({ label: name, checked: settings.captionBg === x, stay: true, on: () => setSetting("captionBg", x) })),
      ],
    },
    chapters: { title: "Chapters", titled: true, rows: chapters.map((c) => ({ label: c.title, value: fmt(c.start_s), checked: c === chapterNow, close: true, on: () => seek(c.start_s) })) },
    keys: { title: "Keyboard shortcuts", titled: true, rows: KEYS.map(([k, what]) => ({ label: capital(what), value: k })) },
  });

  // ---- the desktop's and the lock screen's media controls (MPRIS on Linux, headset buttons, the browser's own
  // media panel): what plays, whether it plays, and the buttons. The artwork is the JPEG copy, with its size:
  // shells skip artwork whose declared type does not match.
  const MEDIA_ACTIONS = ["play", "pause", "stop", "seekbackward", "seekforward", "seekto", "nexttrack"];
  function claimMediaSession(ms) {
    media.owner = me;
    try {
      ms.metadata = new MediaMetadata({
        title: v.title,
        artist: v.channel_name,
        album: "tubekeep",
        artwork: [
          { src: `${v.thumb_url}?w=320`, sizes: "320x180", type: "image/jpeg" },
          { src: `${v.thumb_url}?w=640`, sizes: "640x360", type: "image/jpeg" },
        ],
      });
    } catch {}
    const h = {
      play: () => video.play(),
      pause: () => video.pause(),
      stop: () => video.pause(),
      seekbackward: (d) => seek(video.currentTime - (d.seekOffset || 10)),
      seekforward: (d) => seek(video.currentTime + (d.seekOffset || 10)),
      seekto: (d) => seek(d.seekTime),
    };
    for (const [k, f] of Object.entries(h)) try { ms.setActionHandler(k, f); } catch {}
    // "next" too: taken back from another player, the session still held that one's.
    try { ms.setActionHandler("nexttrack", untrack(() => next) ? () => onnext?.() : null); } catch {}
  }
  function mediaState(state) {
    const ms = navigator.mediaSession;
    if (!ms) return;
    if (media.owner !== me) claimMediaSession(ms); // another player (an earlier page) took it meanwhile
    ms.playbackState = state;
  }

  // The lock screen's "next" button, once the page knows what comes next.
  $effect(() => {
    const f = next ? () => onnext?.() : null;
    try { navigator.mediaSession?.setActionHandler("nexttrack", f); } catch {}
  });

  // Another moment of the same video (`?t=` changed while it is open): go there.
  const firstStart = untrack(() => start); // the first one is taken when the file has loaded (`loaded`)
  $effect(() => {
    const s = start;
    if (s != null && s !== firstStart) seek(s);
  });

  // ---- media element events
  function loaded() {
    dur = strip.duration = video.duration || dur;
    video.preservesPitch = true;
    video.playbackRate = settings.speed;
    video.volume = settings.volume;
    video.muted = settings.muted;
    height = Math.min(video.videoWidth, video.videoHeight);
    noPicture = video.videoWidth === 0 && v.kind !== "audio" && !v.audio;
    const p = v.me?.position_s || 0;
    if (start != null && (!dur || start < dur)) {
      video.currentTime = start;
      now = start;
    } else if (p > 5 && !v.me.watched_at && (!dur || p < dur - 5)) {
      video.currentTime = p;
      now = p;
    }
    if (autostart) video.play().catch(() => {}); // refused: the play button is there
  }
  function progressed() {
    const b = video.buffered;
    buffered = Array.from({ length: b.length }, (_, i) => [b.start(i), b.end(i)]);
  }
  function timeupdate() {
    time = strip.time = video.currentTime;
    // No frames (paused, audio only, a hidden or background tab): the time event drives the checks instead.
    if (video.paused || performance.now() - lastFrame > 400) tick();
    save();
    try {
      navigator.mediaSession?.setPositionState?.({ duration: video.duration || dur, position: video.currentTime, playbackRate: video.playbackRate });
    } catch {}
  }
  function failed() {
    const code = video.error?.code;
    error = code === 4 || code === 3
      ? "This browser cannot play this file (its format or codec). Download it and play it in mpv or VLC, or try another browser."
      : "The video could not be loaded. Check the connection and reload the page.";
  }

  onMount(() => {
    window.addEventListener("keydown", onkey);
    window.addEventListener("pointerdown", pointed, true);
    const hidden = () => document.visibilityState === "hidden" && save(true);
    const fsChange = () => {
      full = !!document.fullscreenElement;
      if (!full) try { screen.orientation?.unlock?.(); } catch {}
    };
    document.addEventListener("visibilitychange", hidden);
    document.addEventListener("fullscreenchange", fsChange);
    if ("requestVideoFrameCallback" in HTMLVideoElement.prototype) frameHandle = video.requestVideoFrameCallback(frameLoop);
    const ms = navigator.mediaSession;
    if (ms) claimMediaSession(ms);
    wake();
    Object.assign(strip, { video: v, playing: false, time: 0, duration: dur, toggle });
    return () => {
      if (strip.toggle === toggle) Object.assign(strip, { video: null, playing: false, toggle: null });
      window.removeEventListener("keydown", onkey);
      window.removeEventListener("pointerdown", pointed, true);
      document.removeEventListener("visibilitychange", hidden);
      document.removeEventListener("fullscreenchange", fsChange);
      if (frameHandle) video?.cancelVideoFrameCallback?.(frameHandle);
      save(true);
      clearTimeout(osdTimer);
      clearTimeout(toastTimer);
      clearTimeout(idleTimer);
      clearTimeout(tapTimer);
      clearTimeout(hideTimer);
      // Only while the session is still ours: on the way to the next video the new player may have claimed it already.
      if (ms && media.owner === me) {
        for (const k of MEDIA_ACTIONS) try { ms.setActionHandler(k, null); } catch {}
        ms.metadata = null;
        ms.playbackState = "none";
      }
    };
  });
</script>

<div bind:this={root} class="tk-pl" class:touch class:mouse={!touch} class:idle class:tapping class:started class:playing class:full class:listen={v.audio || settings.audioMode}
  style:--listen-art={`url("${v.thumb_url}")`}
  style:--cap-size={{ small: 2.2, medium: 2.9, large: 3.7, huge: 4.8 }[settings.captionSize]}
  onpointermove={moved} onpointerdown={surfaceDown} onpointerup={surfaceUp} onpointercancel={() => (press = null)} onclickcapture={clicked} role="region" aria-label="Video player">
  <!-- svelte-ignore a11y_media_has_caption (captions are drawn by the player, from the same WebVTT files) -->
  <video bind:this={video} src={v.media_url} poster={v.thumb_url} preload="metadata" playsinline
    onloadedmetadata={loaded} ontimeupdate={timeupdate} onwaiting={waitingOn} onstalled={() => !video.paused && waitingOn()}
    onplaying={waitingOff} oncanplay={waitingOff} onseeking={() => started && waitingOn()} onprogress={progressed} onseeked={() => { waitingOff(); tick(); }}
    onplay={() => { playing = strip.playing = true; started = true; wake(); mediaState("playing"); }} onpause={() => { playing = strip.playing = false; idle = false; save(true); mediaState("paused"); }}
    onended={() => { playing = strip.playing = false; idle = false; save(true); mediaState("none"); onended?.(); }}
    onerror={failed} onenterpictureinpicture={() => (pip = true)} onleavepictureinpicture={() => (pip = false)}
    onwebkitbeginfullscreen={() => (pip = true)} onwebkitendfullscreen={() => (pip = false)}></video>

  <!-- Chrome sends a dblclick for a double tap too, and it does not say that a finger made it. -->
  <div bind:this={surface} class="tk-pl-surface" role="presentation" ondblclick={() => byMouse && toggleFull()}></div>

  {#if capText && !pip}
    <div class="tk-pl-cap" data-bg={settings.captionBg}>{#each capText.split("\n").filter((l) => l.trim()) as line}<span>{line}</span>{/each}</div>
  {/if}

  {#if buffering && !error}<div class="tk-pl-spin" role="status" aria-label="Loading"></div>{/if}

  {#if !started && !error && !touch}
    <button class="tk-pl-big" aria-label="Play" onclick={toggle}><Icon name="play" size={40} /></button>
  {/if}

  {#if error}
    <div class="tk-pl-error">
      <p>{error}</p>
      <a class="tk-btn" href={v.media_url} download><Icon name="download" size={16} />Download the file</a>
    </div>
  {:else if noPicture}
    <div class="tk-pl-warn">This browser plays the sound but not the picture (its codec is not supported). <a href={v.media_url} download>Download</a></div>
  {/if}

  {#if osd}{#key osd.n}<div class="tk-pl-osd" class:left={osd.side < 0} class:right={osd.side > 0}>{osd.text}</div>{/key}{/if}

  {#if touch && !error}
    <TouchControls title={v.title} {playing} {full} time={now} duration={dur} chapter={toast || ask ? "" : chapter} captions={subs.length ? !!capLabel : null} menuOpen={!!menu}
      bar={{ buffered, chapters, heatmap, segments, onseek: seek, onscrub: scrub }}
      onback={full ? toggleFull : onback} onplay={toggle} onskip={(by) => run({ do: "seekBy", by })} oncaptions={toggleCaptions} onmenu={(b) => openMenu("main", b)} onfull={toggleFull} />
  {/if}

  <div class="tk-pl-float" hidden={!!menu}>
    {#if toast}
      <div class="tk-pl-toast">{toast.text}<button onclick={() => { toast.undo(); toast = null; }}>Undo</button></div>
    {/if}
    {#if ask && !(touch && toast)}
      <button class="tk-pl-ask" onclick={() => { undone.add(ask.uuid); seek(ask.end_s); }}>
        <i style:background={BY_ID[ask.category]?.color}></i>Skip {BY_ID[ask.category]?.name.toLowerCase()}
      </button>
    {/if}
    <!-- With the controls only: it would cover the picture up to the highlight. On a phone it is in no one's way there. -->
    {#if hl && now < hl.start_s - 1 && started && !idle && !(touch && (toast || ask))}
      <button class="tk-pl-ask" onclick={() => seek(hl.start_s)}><i style:background={BY_ID.poi_highlight.color}></i>{touch ? "Highlight" : "Jump to the highlight"}</button>
    {/if}
  </div>

  {#if menu}<Menu {pages} page={menu.page} anchor={menu.anchor} over={ctl} sheet={menu.sheet} onclose={closeMenu} />{/if}

  {#if !touch && !error}
  <div class="tk-pl-ctl">
    <div bind:this={ctl}><SeekBar duration={dur} time={now} {buffered} {chapters} {heatmap} {segments} onseek={seek} onscrub={scrub} /></div>
    <div class="tk-pl-row">
      <button class="tk-pl-btn" onclick={toggle} aria-label={playing ? "Pause (k)" : "Play (k)"} title={playing ? "Pause (k)" : "Play (k)"}><Icon name={playing ? "pause" : "play"} size={22} /></button>
      {#if next}<button class="tk-pl-btn" onclick={() => onnext?.()} aria-label="Next video" title={`Next: ${next.title}`}><Icon name="next" size={20} /></button>{/if}
      <button class="tk-pl-btn" onclick={toggleMute} aria-label={settings.muted ? "Unmute (m)" : "Mute (m)"} title={sbMuted ? "Muted by SponsorBlock" : settings.muted ? "Unmute (m)" : "Mute (m)"}>
        <Icon name={settings.muted || sbMuted || settings.volume === 0 ? "volumeOff" : "volume"} size={20} /></button>
      <input class="tk-pl-vol" type="range" min="0" max="1" step="0.05" value={settings.muted ? 0 : settings.volume} style:--vol="{(settings.muted ? 0 : settings.volume) * 100}%" aria-label="Volume" oninput={(e) => setVolume(+e.currentTarget.value)} />
      <span class="tk-pl-time">{fmt(now)} / {fmt(dur)}</span>
      {#if chapter}<button class="tk-pl-text tk-pl-chapter" onclick={(e) => openMenu("chapters", e.currentTarget)} aria-haspopup="menu" title="Chapters"><span>{chapter}</span></button>{/if}
      <span class="tk-pl-grow"></span>
      <button class="tk-pl-text tk-pl-rate" class:on={settings.speed !== 1} onclick={(e) => openMenu("speed", e.currentTarget)} aria-haspopup="menu" aria-label={`Speed: ${rateName(settings.speed)}`} title="Speed (< >)">{settings.speed}×</button>
      <button class="tk-pl-btn" class:on={!!capLabel} onclick={toggleCaptions} disabled={!subs.length} aria-label="Captions (c)" title={subs.length ? "Captions (c)" : "No captions"}><Icon name="captions" size={20} /></button>
      <button bind:this={gear} class="tk-pl-btn" class:open={menu?.page === "main"} onclick={(e) => openMenu("main", e.currentTarget)} aria-label="Settings" aria-haspopup="menu" aria-expanded={menu?.page === "main"} title="Settings"><Icon name="settings" size={20} /></button>
      {#if castable}<button class="tk-pl-btn" onclick={cast} aria-label="Cast to a device" title="Cast to a TV or speaker"><Icon name="cast" size={20} /></button>{/if}
      <button class="tk-pl-btn tk-pl-wide" onclick={togglePip} aria-label="Picture in picture (i)" title="Picture in picture (i)"><Icon name="pip" size={20} /></button>
      <button class="tk-pl-btn tk-pl-wide" class:on={settings.theater} onclick={() => run({ do: "theater" })} aria-label="Theater mode (t)" title="Theater mode (t)"><Icon name="theater" size={20} /></button>
      <button class="tk-pl-btn" onclick={toggleFull} aria-label="Full screen (f)" title="Full screen (f)"><Icon name={full ? "fullscreenExit" : "fullscreen"} size={20} /></button>
    </div>
  </div>
  {/if}
</div>
