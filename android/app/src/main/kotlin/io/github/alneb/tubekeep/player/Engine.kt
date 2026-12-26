package io.github.alneb.tubekeep.player

import android.content.ComponentName
import android.content.Context
import android.net.Uri
import android.os.SystemClock
import androidx.annotation.OptIn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.Tracks
import androidx.media3.common.VideoSize
import androidx.media3.common.text.CueGroup
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.analytics.AnalyticsListener
import androidx.media3.exoplayer.mediacodec.MediaCodecUtil
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import io.github.alneb.tubekeep.Api
import io.github.alneb.tubekeep.Card
import io.github.alneb.tubekeep.Kept
import io.github.alneb.tubekeep.Mine
import io.github.alneb.tubekeep.Paged
import io.github.alneb.tubekeep.PlaylistFull
import io.github.alneb.tubekeep.Prefs
import io.github.alneb.tubekeep.Refused
import io.github.alneb.tubekeep.Subtitle
import io.github.alneb.tubekeep.Timeline
import io.github.alneb.tubekeep.Video
import java.util.Locale
import kotlin.math.abs
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** Said over the picture for a moment; `undo` takes a skip back. */
class Toast(val text: String, val undo: (() -> Unit)? = null)

/** An audio track of the file, when it has several. */
class Sound(val name: String, val chosen: Boolean, val choose: () -> Unit)

/**
 * The one player of the app: it lives as long as the process, so a video goes on while one looks around, in the small
 * window and with the screen off. Everything here is on the main thread; what is shown of it is Compose state.
 */
@OptIn(UnstableApi::class)
class Engine(private val context: Context, private val api: Api, private val prefs: Prefs, private val kept: Kept, private val scope: CoroutineScope) {
  val player: ExoPlayer = ExoPlayer.Builder(context)
    // Where a phone's own decoder gives up, the next one (often Android's AV1 in software) is tried.
    .setRenderersFactory(DefaultRenderersFactory(context).setEnableDecoderFallback(true))
    .setMediaSourceFactory(DefaultMediaSourceFactory(DefaultDataSource.Factory(context, OkHttpDataSource.Factory { api.http.newCall(it) })))
    // Quick to start, far ahead once it plays, and the last half minute stays: ten seconds back asks nobody.
    .setLoadControl(DefaultLoadControl.Builder().setBufferDurationsMs(30_000, 120_000, 800, 1_500).setBackBuffer(30_000, true).build())
    .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MOVIE).build(), true)
    .setHandleAudioBecomingNoisy(true)
    .setWakeMode(C.WAKE_MODE_NETWORK)
    .setSeekBackIncrementMs(10_000).setSeekForwardIncrementMs(10_000)
    .build()

  /** The card tapped, there at once; `video` is all of it, a moment later. */
  var card by mutableStateOf<Card?>(null); private set
  var video by mutableStateOf<Video?>(null); private set
  var timeline by mutableStateOf(Timeline()); private set
  var more by mutableStateOf<List<Card>>(emptyList()); private set
  var moreMine by mutableStateOf<Map<String, Mine>>(emptyMap()); private set
  var list by mutableStateOf<PlaylistFull?>(null); private set
  var problem by mutableStateOf<String?>(null); private set

  /** The person wants it to play, whether or not it can just now. */
  var playing by mutableStateOf(false); private set
  var waiting by mutableStateOf(false); private set
  var ended by mutableStateOf(false); private set
  var started by mutableStateOf(false); private set
  var length by mutableStateOf(0.0); private set
  var shape by mutableFloatStateOf(16f / 9); private set
  var picture by mutableStateOf(true); private set
  var sounds by mutableStateOf<List<Sound>>(emptyList()); private set

  var track by mutableStateOf<Subtitle?>(null); private set
  var cues by mutableStateOf<List<Cue>>(emptyList()); private set
  /** What shows now: the server's track, or one inside the file. */
  var caption by mutableStateOf(""); private set
  private var inFile by mutableStateOf<List<Subtitle>>(emptyList())

  var toast by mutableStateOf<Toast?>(null); private set
  var ask by mutableStateOf<Skip?>(null); private set
  /** Held for speed: how fast, while the finger is down. */
  var held by mutableStateOf<Float?>(null); private set
  /** Listening: the picture isn't decoded. */
  var listening by mutableStateOf(false); private set
  /** When the sleep timer stops it (elapsed ms), or -1 for the video's end. */
  var sleep by mutableStateOf<Long?>(null); private set
  /** The size, codec and decoder of the picture, for "Details". */
  var format by mutableStateOf<Format?>(null); private set
  var soundFormat by mutableStateOf<Format?>(null); private set
  var decoder by mutableStateOf<String?>(null); private set
  var dropped by mutableIntStateOf(0); private set

  /** Counts up when a video was marked or its position saved: the lists read their progress again. */
  var changes by mutableIntStateOf(0); private set

  private val undone = mutableSetOf<String>()
  private val played = mutableSetOf<String>()
  private var loading: Job? = null
  private var captions: Job? = null
  private var toasting: Job? = null
  private var saved = 0.0
  private var muted = false
  /** This video's audio track was settled, by the app or the person. */
  private var settled = false
  /** The app isn't looked at. */
  private var hidden = false
  private var scrubbed = 0L
  private var controller: ListenableFuture<MediaController>? = null

  val subtitles: List<Subtitle> get() = video?.subtitles.orEmpty().filter { it.url != null }.ifEmpty { inFile }
  val position: Double get() = player.currentPosition / 1000.0
  val buffered: Double get() = player.bufferedPosition / 1000.0
  val segments get() = video?.sponsorblock?.segments.orEmpty()

  /** The playlist's next one; else the first of the channel neither watched nor played just now. */
  val next: Card?
    get() {
      val id = card?.id ?: return null
      val entries = list?.entries
      val here = entries?.indexOfFirst { it.id == id } ?: -1
      if (entries != null && here >= 0) return entries.drop(here + 1).firstNotNullOfOrNull { it.card?.takeIf { c -> c.media != null } }
      return more.find { it.media != null && it.id !in played && moreMine[it.id]?.watchedAt == null }
    }

  init {
    player.addListener(object : Player.Listener {
      override fun onEvents(player: Player, events: Player.Events) {
        playing = player.playWhenReady && player.playbackState != Player.STATE_ENDED && player.playbackState != Player.STATE_IDLE
        waiting = player.playbackState == Player.STATE_BUFFERING && player.playWhenReady
        ended = player.playbackState == Player.STATE_ENDED
        if (player.duration != C.TIME_UNSET) length = player.duration / 1000.0
        if (player.isPlaying) started = true
      }

      override fun onPlaybackStateChanged(state: Int) { if (state == Player.STATE_ENDED) over() }

      override fun onPlayWhenReadyChanged(on: Boolean, reason: Int) { if (!on) save(true) }

      override fun onVideoSizeChanged(size: VideoSize) {
        if (size.width > 0 && size.height > 0) shape = size.width * size.pixelWidthHeightRatio / size.height
      }

      override fun onTracksChanged(tracks: Tracks) = look(tracks)

      override fun onCues(group: CueGroup) {
        if (track != null && track?.url == null) caption = group.cues.mapNotNull { it.text?.toString() }.joinToString("\n")
      }

      override fun onPlayerError(error: PlaybackException) = failed(error)
    })
    player.addAnalyticsListener(object : AnalyticsListener {
      override fun onVideoDecoderInitialized(time: AnalyticsListener.EventTime, name: String, at: Long, took: Long) { decoder = name }
      override fun onVideoInputFormatChanged(time: AnalyticsListener.EventTime, f: Format, reuse: androidx.media3.exoplayer.DecoderReuseEvaluation?) { format = f }
      override fun onAudioInputFormatChanged(time: AnalyticsListener.EventTime, f: Format, reuse: androidx.media3.exoplayer.DecoderReuseEvaluation?) { soundFormat = f }
      override fun onDroppedVideoFrames(time: AnalyticsListener.EventTime, frames: Int, ms: Long) { dropped += frames }
    })
    scope.launch {
      while (isActive) {
        if (player.isPlaying) tick()
        delay(if (player.isPlaying) 50 else 200)
      }
    }
  }

  // ---- opening

  /** Opens a video. `from`: seconds to start at, over the saved position. `inList`: the playlist it stands in. */
  fun open(what: Card, from: Double? = null, inList: PlaylistFull? = null) {
    if (what.id == card?.id && problem == null) {
      inList?.let { list = it }
      from?.let { seek(it) }
      return play()
    }
    leave()
    card = what
    list = inList
    played += what.id
    connect()
    loading = scope.launch {
      try {
        // One kept on this phone waits only a moment for the server, which knows how far one got elsewhere.
        val here = kept.video(what.id)
        val v = if (here == null) api.get<Video>("/videos/${what.id}")
        else withTimeoutOrNull(1_500) { try { api.get<Video>("/videos/${what.id}") } catch (_: Refused) { null } } ?: here
        video = v
        val file = kept.media(v.id)
        timeline = kept.timeline(v.id) ?: Timeline()
        if (here == null) launch { runCatching { timeline = api.get<Timeline>("/videos/${v.id}/timeline") } }
        launch { runCatching { others(v) } }
        if (v.media == null && file == null) {
          problem = "The file of this video is missing; only its details are kept."
          return@launch
        }
        length = v.duration ?: 0.0
        val at = from ?: (kept.untold(v.id) ?: v.me.position).takeIf { v.duration == null || it < v.duration - 5 } ?: 0.0
        saved = at
        val meta = MediaMetadata.Builder().setTitle(v.title).setArtist(v.channelName).setArtworkUri(kept.thumb(v.id)?.let(Uri::fromFile) ?: Uri.parse(api.url(v.thumb))).build()
        player.setMediaItem(MediaItem.Builder().setMediaId(v.id).setUri(file?.let(Uri::fromFile) ?: Uri.parse(api.url(v.media.orEmpty()))).setMediaMetadata(meta).build(), (at * 1000).toLong())
        player.setPlaybackSpeed(prefs.speed)
        player.prepare()
        player.play()
        if (prefs.captionsOn) pickTrack(subtitles, prefs.captionLangs)?.let { show(it) }
      } catch (e: Refused) {
        problem = e.message
      }
    }
  }

  private suspend fun others(v: Video) {
    val all = api.get<Paged>("/videos?channel=${Uri.encode(v.channelId)}&size=13").items.filter { it.id != v.id }.take(12)
    if (video?.id != v.id) return
    more = all
    if (all.isNotEmpty()) moreMine = api.get("/mine?ids=${all.joinToString(",") { it.id }}")
  }

  /** The video before goes, its position kept. */
  private fun leave() {
    save(true)
    loading?.cancel()
    captions?.cancel()
    player.stop()
    player.clearMediaItems()
    video = null; timeline = Timeline(); more = emptyList(); moreMine = emptyMap(); problem = null
    track = null; cues = emptyList(); caption = ""; inFile = emptyList(); ask = null; toast = null
    started = false; ended = false; waiting = false; length = 0.0; shape = 16f / 9; picture = true; sounds = emptyList()
    format = null; soundFormat = null; decoder = null; dropped = 0
    undone.clear()
    hush(false)
    listen(false)
    settled = false
    player.trackSelectionParameters = player.trackSelectionParameters.buildUpon().clearOverridesOfType(C.TRACK_TYPE_AUDIO).build()
    if (held != null) hold(false)
  }

  fun close() {
    leave()
    card = null
    list = null
    sleep = null
    controller?.let { MediaController.releaseFuture(it) }
    controller = null
  }

  /** The media session: the notification, the lock screen, a headset's buttons, and what keeps it alive in the background. */
  private fun connect() {
    if (controller != null) return
    controller = MediaController.Builder(context, SessionToken(context, ComponentName(context, PlaybackService::class.java))).buildAsync()
  }

  // ---- commands

  fun play() {
    if (player.playbackState == Player.STATE_ENDED) player.seekTo(0)
    if (player.playbackState == Player.STATE_IDLE && player.mediaItemCount > 0) { problem = null; player.prepare() }
    player.play()
  }

  fun toggle() = if (player.playWhenReady && !ended) player.pause() else play()

  fun seek(t: Double) {
    val end = if (length > 0) length - 0.05 else Double.MAX_VALUE
    player.seekTo((t.coerceIn(0.0, end.coerceAtLeast(0.0)) * 1000).toLong())
    if (cues.isNotEmpty()) caption = textAt(cues, t)
  }

  fun seekBy(s: Int) = seek(position + s)

  /** A finger drags along the bar: the picture follows it, a few times a second. */
  fun scrub(t: Double) {
    val now = SystemClock.elapsedRealtime()
    if (!player.isScrubbingModeEnabled) player.isScrubbingModeEnabled = true
    if (now - scrubbed < 90) return
    scrubbed = now
    player.seekTo((t * 1000).toLong())
  }

  /** `t`: where it was let go; `null` when the finger was taken away. */
  fun scrubbed(t: Double?, before: Double) {
    player.isScrubbingModeEnabled = false
    seek(t ?: before)
  }

  fun speed(x: Float) {
    prefs.speed = x
    player.setPlaybackSpeed(x)
  }

  fun hold(on: Boolean) {
    held = if (on) prefs.holdSpeed else null
    player.setPlaybackSpeed(held ?: prefs.speed)
  }

  fun next() { next?.let { open(it, inList = list) } }

  /** Only the sound; the picture's track is let go, so nothing decodes it. */
  fun listen(on: Boolean) {
    listening = on
    pictureOff(on || hidden)
  }

  private fun pictureOff(off: Boolean) {
    player.trackSelectionParameters = player.trackSelectionParameters.buildUpon().setTrackTypeDisabled(C.TRACK_TYPE_VIDEO, off).build()
  }

  /** The app was left (`false`) or is seen again. */
  fun seen(on: Boolean) {
    hidden = !on
    if (on) { if (!listening) pictureOff(false) } else {
      save(true)
      if (!prefs.background && player.playWhenReady) player.pause() else if (player.playWhenReady) pictureOff(true)
    }
  }

  fun sleepIn(minutes: Int?) {
    sleep = when (minutes) { null -> null; -1 -> -1L; else -> SystemClock.elapsedRealtime() + minutes * 60_000L }
  }

  fun say(text: String, undo: (() -> Unit)? = null) {
    toasting?.cancel()
    toast = Toast(text, undo)
    toasting = scope.launch { delay(if (undo == null) 1_600 else 5_000); toast = null }
  }

  // ---- captions

  fun captions(s: Subtitle?) {
    prefs.captionsOn = s != null
    if (s != null) prefs.captionLangs = listOf(s.lang) + prefs.captionLangs.filter { !it.equals(s.lang, true) }
    show(s)
    say(if (s == null) "Captions off" else "Captions: ${trackName(s)}")
  }

  fun toggleCaptions() = when {
    subtitles.isEmpty() -> say("No captions for this video")
    track != null -> captions(null)
    else -> captions(preferredTrack(subtitles, video?.language, prefs.captionLangs))
  }

  private fun show(s: Subtitle?) {
    captions?.cancel()
    track = s
    cues = emptyList()
    caption = ""
    val url = s?.url
    // Tracks inside the file are the player's to read; it needs one only when the server has none beside it.
    player.trackSelectionParameters = player.trackSelectionParameters.buildUpon()
      .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, s == null || url != null)
      .setPreferredTextLanguage(if (url == null) s?.lang else null).build()
    if (url == null) return
    captions = scope.launch {
      try {
        val text = card?.let { kept.captions(it.id, url) } ?: api.text(url)
        cues = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Default) { parseVtt(text) }
        caption = textAt(cues, position)
      } catch (_: Refused) {
        track = null
        say("Those captions couldn’t be loaded")
      }
    }
  }

  /** A track's cues, for the transcript. */
  suspend fun cuesOf(s: Subtitle): List<Cue> = if (s == track && cues.isNotEmpty()) cues else s.url?.let { url -> parseVtt(card?.let { kept.captions(it.id, url) } ?: api.text(url)) }.orEmpty()

  // ---- while it plays

  private fun tick() {
    var t = position
    if (!player.isScrubbingModeEnabled) {
      skipFrom(segments, t, prefs::act, undone)?.let { s ->
        val back = s.over.first().start
        seek(s.to)
        t = s.to
        say("Skipped ${names(s)}") {
          undone += s.over.map { it.uuid }
          toast = null
          seek(back)
        }
      }
    }
    hush(segmentAt(segments, t, Act.MUTE, prefs::act, undone) != null)
    val asked = segmentAt(segments, t, Act.ASK, prefs::act, undone)
    if (ask?.over?.firstOrNull() != asked) ask = asked?.let { Skip(it.end, listOf(it)) }
    if (track?.url != null) textAt(cues, t).let { if (it != caption) caption = it }
    save(false)
    sleep?.let { if (it >= 0 && SystemClock.elapsedRealtime() >= it) { sleep = null; player.pause() } }
  }

  private fun names(s: Skip) = s.over.mapNotNull { Category.of(it.category)?.says?.lowercase(Locale.ROOT) }.distinct().joinToString(" + ")

  private fun hush(on: Boolean) {
    if (on == muted) return
    muted = on
    player.volume = if (on) 0f else 1f
  }

  private fun over() {
    save(true)
    val n = next
    when {
      sleep == -1L -> sleep = null
      prefs.loop -> { player.seekTo(0); player.play() }
      prefs.autoplay && n != null -> open(n, inList = list)
    }
  }

  private fun save(now: Boolean) {
    val id = video?.id ?: return
    if (!started) return
    val t = position
    if (if (now) abs(t - saved) < 1 else abs(t - saved) < 10) return
    saved = t
    scope.launch {
      kept.place(id, t)
      if (now) changes++
    }
  }

  /** Watched, or on the Watch later list; the buttons under the video. */
  fun mark(watched: Boolean) = change("/watched", "{\"watched\":$watched}") { it.copy(me = Mine(if (watched) it.me.position else 0.0, if (watched) java.time.Instant.now().toString() else null)) }

  fun later(on: Boolean) = change("/later", "{\"later\":$on}") { it.copy(later = on) }

  private fun change(path: String, body: String, then: (Video) -> Video) {
    val id = video?.id ?: return
    scope.launch {
      try {
        api.send("PUT", "/videos/$id$path", body)
        video?.takeIf { it.id == id }?.let { video = then(it) }
        changes++
      } catch (e: Refused) {
        say(e.message.orEmpty())
      }
    }
  }

  // ---- the file

  private fun look(tracks: Tracks) {
    picture = tracks.groups.any { it.type == C.TRACK_TYPE_VIDEO } || tracks.isEmpty
    val audio = tracks.groups.filter { it.type == C.TRACK_TYPE_AUDIO }
    sounds = if (audio.size < 2) emptyList() else audio.mapIndexed { i, g ->
      val f = g.getTrackFormat(0)
      Sound(f.label ?: f.language?.let { Locale.forLanguageTag(it).getDisplayName(Locale.ENGLISH) } ?: "Track ${i + 1}", g.isSelected) { choose(g) }
    }
    // Left alone, the player prefers the phone's language: a dub.
    if (audio.isNotEmpty() && !settled) {
      settled = true
      audio[originalSound(audio.map { it.getTrackFormat(0).language }, video?.language)].let { if (audio.size > 1 && !it.isSelected) choose(it) }
    }
    inFile = tracks.groups.filter { it.type == C.TRACK_TYPE_TEXT }.map { Subtitle(it.getTrackFormat(0).language ?: "und") }.distinct()
    if (track == null && prefs.captionsOn && video?.subtitles?.isEmpty() == true) pickTrack(inFile, prefs.captionLangs)?.let { show(it) }
    if (!tracks.isEmpty && picture && !tracks.isTypeSupported(C.TRACK_TYPE_VIDEO, true)) {
      say("This phone can’t show ${codec(tracks.groups.first { it.type == C.TRACK_TYPE_VIDEO }.getTrackFormat(0))}: sound only")
    }
  }

  private fun choose(sound: Tracks.Group) {
    player.trackSelectionParameters = player.trackSelectionParameters.buildUpon().setOverrideForType(TrackSelectionOverride(sound.mediaTrackGroup, 0)).build()
  }

  private fun failed(e: PlaybackException) {
    save(true)
    problem = when (e.errorCode) {
      PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED, PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT -> "The server can’t be reached."
      PlaybackException.ERROR_CODE_IO_BAD_HTTP_STATUS -> "The server didn’t give the video. You may have to sign in again."
      PlaybackException.ERROR_CODE_DECODER_INIT_FAILED, PlaybackException.ERROR_CODE_DECODING_FAILED,
      PlaybackException.ERROR_CODE_DECODING_FORMAT_EXCEEDS_CAPABILITIES, PlaybackException.ERROR_CODE_DECODING_FORMAT_UNSUPPORTED,
      -> "This phone can’t play this video${format?.let { " (${codec(it)}, ${minOf(it.width, it.height)}p)" }.orEmpty()}."
      else -> "The video can’t be played (${e.errorCodeName.removePrefix("ERROR_CODE_").lowercase(Locale.ROOT).replace('_', ' ')})."
    }
  }

  companion object {
    val SPEEDS = listOf(0.25f, 0.5f, 0.75f, 1f, 1.25f, 1.5f, 1.75f, 2f, 2.5f, 3f)

    fun codec(f: Format): String = when (f.sampleMimeType) {
      MimeTypes.VIDEO_AV1 -> "AV1"
      MimeTypes.VIDEO_VP9 -> "VP9"
      MimeTypes.VIDEO_H264 -> "H.264"
      MimeTypes.VIDEO_H265 -> "H.265"
      MimeTypes.AUDIO_OPUS -> "Opus"
      MimeTypes.AUDIO_AAC -> "AAC"
      else -> f.sampleMimeType?.substringAfter('/').orEmpty()
    }

    /** How this phone plays a kind of video: by its chip, by its processor, or not at all. */
    fun ability(mime: String): String = runCatching { MediaCodecUtil.getDecoderInfos(mime, false, false) }.getOrDefault(emptyList()).let { all ->
      if (all.any { it.hardwareAccelerated }) "in hardware" else if (all.isNotEmpty()) "in software" else "not supported"
    }
  }
}
