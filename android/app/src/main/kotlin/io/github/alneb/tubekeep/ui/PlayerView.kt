package io.github.alneb.tubekeep.ui

import android.app.Activity
import android.content.Context
import android.media.AudioManager
import android.view.SurfaceView
import android.view.WindowManager
import androidx.activity.compose.LocalActivity
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventTimeoutCancellationException
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import coil3.compose.AsyncImage
import io.github.alneb.tubekeep.CaptionBack
import io.github.alneb.tubekeep.clock
import io.github.alneb.tubekeep.player.Category
import io.github.alneb.tubekeep.player.Engine
import io.github.alneb.tubekeep.speedName
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/** What a drag on the picture turns out to be. */
private enum class Drag { BRIGHTNESS, VOLUME, FOLD }

/** What the drag up or down does to the page around the picture. */
interface Folding {
  fun by(dy: Float)
  fun end(speed: Float)
}

/** The picture itself, as large as fits; `fill` cuts its edges so that none of the screen stays black. */
@Composable
fun Picture(engine: Engine, fill: Boolean, modifier: Modifier = Modifier) {
  val filled by animateFloatAsState(if (fill) 1f else 0f, label = "fill")
  Box(modifier.background(Color.Black).clipToBounds()) {
    AndroidView(
      { SurfaceView(it).also(engine.player::setVideoSurfaceView) },
      Modifier.layout { measurable, limits ->
        val (w, h) = limits.maxWidth to limits.maxHeight
        val shape = engine.shape
        val fitW = minOf(w.toFloat(), h * shape)
        val fullW = maxOf(w.toFloat(), h * shape)
        val pw = fitW + (fullW - fitW) * filled
        val p = measurable.measure(Constraints.fixed(pw.roundToInt().coerceAtLeast(1), (pw / shape).roundToInt().coerceAtLeast(1)))
        layout(w, h) { p.place((w - p.width) / 2, (h - p.height) / 2) }
      },
      onRelease = engine.player::clearVideoSurfaceView,
    )
    // Until the first frame, and for sound only: the thumbnail.
    val sound = engine.listening || !engine.picture
    if (sound || !engine.started) {
      val url = engine.card?.let { LocalModel.current.kept.thumb(it.id) ?: LocalModel.current.api.url(it.thumb) }
      AsyncImage(url, null, Modifier.fillMaxSize().then(if (sound) Modifier.blur(24.dp).alpha(.5f) else Modifier), contentScale = if (sound) ContentScale.Crop else ContentScale.Fit)
      if (sound) AsyncImage(url, null, Modifier.align(Alignment.Center).fillMaxHeight(.62f).clip(RoundedCornerShape(10.dp)), contentScale = ContentScale.Fit)
    }
  }
}

/** The captions, sized by the picture's width as in the web app. */
@Composable
fun BoxScope.Captions(engine: Engine, up: Boolean) {
  val text = engine.caption
  if (text.isEmpty()) return
  val prefs = LocalModel.current.prefs
  val rise by animateFloatAsState(if (up) 78f else 10f, label = "captions")
  BoxWithConstraints(Modifier.matchParentSize()) {
    val size = with(LocalDensity.current) { (minOf(maxWidth, maxHeight * 16 / 9) * (prefs.captionSize.share / 100)).coerceAtLeast(if (maxWidth < 300.dp) 7.dp else 13.dp).toSp() }
    val outline = prefs.captionBack == CaptionBack.NONE
    Column(Modifier.align(Alignment.BottomCenter).padding(horizontal = 16.dp).padding(bottom = if (maxWidth < 300.dp) 4.dp else rise.dp), horizontalAlignment = Alignment.CenterHorizontally) {
      for (line in text.split('\n')) {
        Text(
          line, Modifier.background(Color(0xFF080808).copy(alpha = prefs.captionBack.alpha)).padding(horizontal = 7.dp, vertical = 1.dp), Color.White,
          style = TextStyle(
            fontFamily = Type.text.fontFamily, fontSize = size, lineHeight = size * 1.3f, fontWeight = if (outline) FontWeight.Bold else FontWeight.Medium, textAlign = TextAlign.Center,
            shadow = Shadow(Color.Black, Offset(0f, 1.5f), if (outline) 9f else 3f),
          ),
        )
      }
    }
  }
}

private fun Activity.brightness(): Float = window.attributes.screenBrightness.takeIf { it >= 0 } ?: runCatching {
  android.provider.Settings.System.getInt(contentResolver, android.provider.Settings.System.SCREEN_BRIGHTNESS) / 255f
}.getOrDefault(.5f)

fun Activity.brighten(to: Float) {
  window.attributes = window.attributes.apply { screenBrightness = to }
}

/**
 * The player as one touches it. A tap shows or hides the controls; two at a side skip, and every further one skips on;
 * a held finger plays faster; a pinch fills the screen. In full screen a swipe at the left is the brightness, at the
 * right the volume, and down the middle leaves. Outside it, down folds the video into its strip and up fills the screen.
 */
@Composable
fun PlayerView(engine: Engine, full: Boolean, folding: Folding, setFull: (Boolean) -> Unit, fold: () -> Unit, menu: () -> Unit, modifier: Modifier = Modifier) {
  val model = LocalModel.current
  val prefs = model.prefs
  val activity = LocalActivity.current
  val audio = LocalContext.current.getSystemService(Context.AUDIO_SERVICE) as AudioManager
  val haptic = LocalHapticFeedback.current
  var shown by remember { mutableStateOf(true) }
  var touched by remember { mutableIntStateOf(0) }
  var fill by remember { mutableStateOf(false) }
  var dragged by remember { mutableStateOf<Double?>(null) }
  // Skipped by taps, together: "20 seconds". `side`: -1 back, 1 forward.
  var skipped by remember { mutableIntStateOf(0) }
  var skips by remember { mutableIntStateOf(0) }
  // The level a swipe sets: its icon and 0–1.
  var level by remember { mutableStateOf<Pair<Glyph, Float>?>(null) }
  var at by remember { mutableDoubleStateOf(engine.position) }

  LaunchedEffect(engine.card?.id) { shown = true; touched++; fill = false }
  LaunchedEffect(shown, touched, engine.playing, dragged != null) {
    if (shown && engine.playing && dragged == null) { delay(3_200); shown = false }
  }
  LaunchedEffect(skips) { if (skips > 0) { delay(750); skipped = 0 } }
  LaunchedEffect(shown) { while (shown) { at = engine.position; delay(if (engine.playing) 100 else 250) } }
  // Turned to the side it takes the whole screen, notch and all; the controls keep clear of it.
  val wide = full

  Box(
    modifier.background(Color.Black).pointerInput(full, prefs.swipes) {
      var lastTap = 0L
      var lastX = 0f
      awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = true)
        val slop = viewConfiguration.touchSlop
        val wasShown = shown
        var kind: Drag? = null
        var value = 0f
        var zoom = 1f
        var pinched = false
        var faster = false
        val track = androidx.compose.ui.input.pointer.util.VelocityTracker()
        track.addPosition(down.uptimeMillis, down.position)
        var up = down
        var moved = Offset.Zero
        while (true) {
          val event = try {
            if (kind == null && !pinched && !faster && engine.playing) {
              val left = 420 - (up.uptimeMillis - down.uptimeMillis)
              withTimeout(left.coerceAtLeast(1)) { awaitPointerEvent() }
            } else awaitPointerEvent()
          } catch (_: PointerEventTimeoutCancellationException) {
            faster = true
            shown = false
            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
            engine.hold(true)
            continue
          }
          if (event.changes.size > 1 && kind == null && !faster) {
            pinched = true
            zoom *= event.calculateZoom()
            event.changes.forEach { it.consume() }
          }
          val change = event.changes.firstOrNull { it.id == down.id } ?: break
          track.addPosition(change.uptimeMillis, change.position)
          moved += change.positionChange()
          val dy = change.positionChange().y
          up = change
          if (!change.pressed) break
          if (pinched || faster) continue
          if (kind == null && moved.getDistance() > slop) {
            val x = down.position.x / size.width
            // The screen's own edges belong to the system: its bars are drawn in from there.
            val edge = full && (down.position.y < size.height * .1f || down.position.y > size.height * .93f)
            kind = when {
              edge || abs(moved.x) > abs(moved.y) -> null
              full && prefs.swipes && x < .3f -> Drag.BRIGHTNESS.also { value = activity?.brightness() ?: .5f }
              full && prefs.swipes && x > .7f -> Drag.VOLUME.also { value = audio.getStreamVolume(AudioManager.STREAM_MUSIC).toFloat() / audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC) }
              else -> Drag.FOLD
            }
            if (kind == null) { pinched = true; continue } // sideways: nothing, and no tap either
            if (kind != Drag.FOLD) shown = false
          }
          when (kind) {
            Drag.BRIGHTNESS -> {
              value = (value - dy / (size.height * .8f)).coerceIn(.01f, 1f)
              activity?.brighten(value)
              level = Glyph.LOOK to value
            }
            Drag.VOLUME -> {
              value = (value - dy / (size.height * .8f)).coerceIn(0f, 1f)
              audio.setStreamVolume(AudioManager.STREAM_MUSIC, (value * audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC)).roundToInt(), 0)
              level = Glyph.HEADPHONES to value
            }
            Drag.FOLD -> if (!full) folding.by(moved.y)
            null -> {}
          }
          if (kind != null) change.consume()
        }
        level = null
        when {
          faster -> engine.hold(false)
          kind == Drag.FOLD && full -> if (moved.y > size.height * .15f) setFull(false)
          kind == Drag.FOLD -> if (moved.y < -size.height * .2f) { folding.end(0f); setFull(true) } else folding.end(track.calculateVelocity().y)
          kind != null -> {}
          pinched -> if (full && zoom > 1.08f) fill = true else if (full && zoom < .92f) fill = false
          moved.getDistance() <= slop -> {
            val x = down.position.x / size.width
            val side = if (x < .38f) -1 else if (x > .62f) 1 else 0
            val again = up.uptimeMillis - lastTap < 300 && abs(x - lastX) < .25f
            val on = skipped != 0 && (skipped > 0) == (side > 0)
            lastTap = up.uptimeMillis
            lastX = x
            if (side != 0 && (again || on)) {
              engine.seekBy(side * prefs.step)
              skipped = if (on) skipped + side * prefs.step else side * prefs.step
              skips++
              shown = false
            } else {
              shown = !wasShown
              touched++
            }
          }
        }
      }
    },
  ) {
    Picture(engine, fill && full, Modifier.fillMaxSize())
    Captions(engine, shown)

    // ---- what the fingers just did
    AnimatedVisibility(skipped != 0, Modifier.align(if (skipped < 0) Alignment.CenterStart else Alignment.CenterEnd).fillMaxHeight().fillMaxWidth(.38f), enter = fadeIn(), exit = fadeOut()) {
      val back = remember { skipped < 0 }
      Column(
        Modifier.fillMaxSize().clip(if (back) RoundedCornerShape(0, 100, 100, 0) else RoundedCornerShape(100, 0, 0, 100)).background(Color.White.copy(alpha = .16f)),
        Arrangement.Center, Alignment.CenterHorizontally,
      ) {
        Text(if (back) "‹‹‹" else "›››", color = Color.White, fontSize = 26.sp, fontWeight = FontWeight.Bold)
        if (skipped != 0) Text("${abs(skipped)} seconds", color = Color.White, style = Type.number, fontSize = 14.sp)
      }
    }
    level?.let { (glyph, x) ->
      Row(Modifier.align(Alignment.TopCenter).padding(top = 26.dp).clip(CircleShape).background(Color.Black.copy(alpha = .65f)).padding(horizontal = 16.dp, vertical = 10.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Icon(glyph, 20.dp, Color.White)
        Box(Modifier.width(130.dp).height(4.dp).clip(CircleShape).background(Color.White.copy(alpha = .3f))) { Box(Modifier.fillMaxHeight().fillMaxWidth(x).background(Color.White)) }
        Text("${(x * 100).roundToInt()}", Modifier.width(28.dp), color = Color.White, style = Type.number)
      }
    }
    engine.held?.let {
      Text("${speedName(it)}  ››", Modifier.align(Alignment.TopCenter).padding(top = 16.dp).clip(CircleShape).background(Color.Black.copy(alpha = .65f)).padding(horizontal = 14.dp, vertical = 7.dp), Color.White, style = Type.number)
    }

    // ---- the controls
    AnimatedVisibility(shown && engine.problem == null, Modifier.fillMaxSize(), enter = fadeIn(), exit = fadeOut()) {
      Box(Modifier.fillMaxSize().background(Brush.verticalGradient(0f to Color.Black.copy(alpha = .62f), .4f to Color.Black.copy(alpha = .3f), 1f to Color.Black.copy(alpha = .7f)))) {
        Box(if (wide) Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.displayCutout).padding(horizontal = 14.dp, vertical = 6.dp) else Modifier.fillMaxSize()) {
          if (dragged == null) {
            Row(Modifier.align(Alignment.TopStart).fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
              Press(Glyph.DOWN, if (full) "Leave full screen" else "Make it small", tint = Color.White) { if (full) setFull(false) else fold() }
              Box(Modifier.weight(1f)) {
                if (full) Column {
                  Text(engine.card?.title.orEmpty(), color = Color.White, style = Type.strong, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                  Text(engine.card?.channelName.orEmpty(), color = Color.White.copy(alpha = .75f), style = Type.small, maxLines = 1)
                }
              }
              if (engine.subtitles.isNotEmpty()) Press(Glyph.CAPTIONS, if (engine.track == null) "Captions on" else "Captions off", tint = if (engine.track == null) Color.White else LocalColours.current.fill) { touched++; engine.toggleCaptions() }
              Press(Glyph.SETTINGS, "Settings", tint = Color.White) { touched++; menu() }
            }
            Row(Modifier.align(Alignment.Center), Arrangement.spacedBy(if (wide) 56.dp else 34.dp), Alignment.CenterVertically) {
              Press(Glyph.BACK, "Back ${prefs.step} seconds", size = 52.dp, icon = 30.dp, tint = Color.White) { touched++; engine.seekBy(-prefs.step) }
              Box(Modifier.size(if (wide) 76.dp else 66.dp), Alignment.Center) {
                if (engine.waiting) Spin(size = 52.dp, colour = Color.White)
                else Press(if (engine.ended) Glyph.REFRESH else if (engine.playing) Glyph.PAUSE else Glyph.PLAY, if (engine.playing) "Pause" else "Play", Modifier.background(Color.Black.copy(alpha = .4f), CircleShape), if (wide) 76.dp else 66.dp, 34.dp, Color.White) { touched++; engine.toggle() }
              }
              Press(Glyph.RIGHT, "Forward ${prefs.step} seconds", size = 52.dp, icon = 30.dp, tint = Color.White) { touched++; engine.seekBy(prefs.step) }
            }
          }
          Column(Modifier.align(Alignment.BottomStart).fillMaxWidth().padding(horizontal = 14.dp)) {
            val t = dragged
            if (t != null) SeekTip(engine, t) else {
              Row(verticalAlignment = Alignment.CenterVertically) {
                Text("${clock(at)} / ${clock(engine.length)}", color = Color.White, style = Type.number)
                val chapter = engine.timeline.chapters.lastOrNull { it.start <= at }?.title.orEmpty()
                Text(if (chapter.isEmpty()) "" else "  ·  $chapter", Modifier.weight(1f), color = Color.White.copy(alpha = .85f), style = Type.small, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (engine.next != null) Press(Glyph.NEXT, "Next video", size = 44.dp, icon = 20.dp, tint = Color.White) { engine.next() }
                Press(if (full) Glyph.FULLSCREEN_EXIT else Glyph.FULLSCREEN, if (full) "Leave full screen" else "Full screen", size = 44.dp, icon = 21.dp, tint = Color.White) { setFull(!full) }
              }
            }
            SeekBar(engine, { at }, Modifier.offset(y = if (wide) 0.dp else 6.dp)) { dragged = it; if (it != null) at = it }
          }
        }
      }
    }

    // ---- said for a moment, and what SponsorBlock asks
    Column(Modifier.align(Alignment.BottomEnd).padding(end = if (wide) 40.dp else 12.dp, bottom = if (shown) 92.dp else 14.dp), Arrangement.spacedBy(8.dp), Alignment.End) {
      engine.ask?.let { ask ->
        val c = Category.of(ask.over.first().category)
        Row(Modifier.clip(RoundedCornerShape(10.dp)).background(Color.Black.copy(alpha = .8f)).clickable { engine.seek(ask.to) }.padding(horizontal = 14.dp, vertical = 11.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
          Box(Modifier.size(10.dp).clip(RoundedCornerShape(2.dp)).background(Color(c?.colour ?: 0xFFFFFFFF)))
          Text("Skip ${c?.says?.lowercase().orEmpty()}", color = Color.White, style = Type.strong)
          Icon(Glyph.NEXT, 16.dp, Color.White)
        }
      }
      engine.toast?.let { t ->
        Row(Modifier.clip(RoundedCornerShape(10.dp)).background(Color.Black.copy(alpha = .8f)).padding(start = 14.dp), verticalAlignment = Alignment.CenterVertically) {
          Text(t.text, Modifier.padding(end = 14.dp, top = 9.dp, bottom = 9.dp), color = Color.White, style = Type.small)
          t.undo?.let { Text("Undo", Modifier.clickable(onClick = it).padding(horizontal = 14.dp, vertical = 11.dp), color = LocalColours.current.fill, style = Type.strong) }
        }
      }
    }
    if (!shown && engine.waiting) Spin(Modifier.align(Alignment.Center), 52.dp, Color.White)
    engine.problem?.let {
      Column(Modifier.align(Alignment.Center).padding(24.dp).clip(RoundedCornerShape(14.dp)).background(Color.Black.copy(alpha = .85f)).padding(18.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
        Text(it, color = Color.White, textAlign = TextAlign.Center)
        if (engine.video?.media != null) Button("Try again", primary = true) { engine.play() }
      }
      Press(Glyph.DOWN, "Make it small", tint = Color.White) { if (full) setFull(false) else fold() }
    }
  }
  // While it plays in sight, the screen stays on; the brightness goes back to the phone's own outside full screen.
  DisposableEffect(engine.playing) {
    if (engine.playing) activity?.window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
    onDispose { activity?.window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) }
  }
  DisposableEffect(full) { onDispose { activity?.brighten(WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE) } }
}
