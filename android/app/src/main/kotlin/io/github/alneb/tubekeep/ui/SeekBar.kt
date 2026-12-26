package io.github.alneb.tubekeep.ui

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.alneb.tubekeep.clock
import io.github.alneb.tubekeep.player.Category
import io.github.alneb.tubekeep.player.Engine
import io.github.alneb.tubekeep.player.point

/**
 * The seek bar: what is loaded and played, SponsorBlock's segments in their colours, gaps between the chapters, and,
 * while a finger drags it, the most replayed parts above. `drag` hears where the finger is, `null` when it left.
 */
@Composable
fun SeekBar(engine: Engine, at: () -> Double, modifier: Modifier = Modifier, drag: (Double?) -> Unit) {
  val c = LocalColours.current
  var held by remember { mutableStateOf<Double?>(null) }
  val grow by animateFloatAsState(if (held != null) 1f else 0f, label = "seek")
  val haptic = LocalHapticFeedback.current
  val length = engine.length
  val chapters = engine.timeline.chapters
  val heat = engine.timeline.heatmap
  Box(
    modifier.fillMaxWidth().height(40.dp)
      .semantics {
        contentDescription = "Seek"
        stateDescription = "${clock(at())} of ${clock(length)}"
        progressBarRangeInfo = ProgressBarRangeInfo(at().toFloat(), 0f..length.toFloat().coerceAtLeast(1f))
        setProgress { engine.seek(it.toDouble()); true }
      }
      .pointerInput(length, chapters) {
        if (length <= 0) return@pointerInput
        fun time(x: Float) = (x / size.width).coerceIn(0f, 1f) * length
        awaitEachGesture {
          val down = awaitFirstDown()
          down.consume()
          val before = engine.position
          var t = time(down.position.x)
          var chapter = chapters.indexOfLast { it.start <= t }
          held = t
          drag(t)
          var let = false
          try {
            while (true) {
              val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
              change.consume()
              if (!change.pressed) { let = true; break }
              t = time(change.position.x)
              // A small tick where a chapter begins, as on YouTube.
              chapters.indexOfLast { it.start <= t }.let { if (it != chapter) { chapter = it; haptic.performHapticFeedback(HapticFeedbackType.SegmentTick) } }
              held = t
              drag(t)
              engine.scrub(t)
            }
          } finally {
            engine.scrubbed(if (let) t else null, before)
            held = null
            drag(null)
          }
        }
      },
  ) {
    Canvas(Modifier.fillMaxSize()) {
      if (length <= 0) return@Canvas
      fun x(t: Double) = (t / length).coerceIn(0.0, 1.0).toFloat() * size.width
      val now = held ?: at()
      val thick = (4 + 4 * grow).dp.toPx()
      val mid = size.height / 2
      val top = mid - thick / 2
      if (heat.isNotEmpty() && grow > 0) {
        val high = 34.dp.toPx() * grow
        val path = Path().apply {
          moveTo(0f, top)
          heat.forEach { lineTo(x((it.start + it.end) / 2), top - it.value * high) }
          lineTo(size.width, top)
          close()
        }
        drawPath(path, Color.White.copy(alpha = .35f))
      }
      val cuts = chapters.map { x(it.start) }.filter { it > 1 && it < size.width - 1 }
      val edges = listOf(0f) + cuts + size.width
      val gap = 1.5.dp.toPx()
      edges.zipWithNext { a, b ->
        clipRect(if (a == 0f) 0f else a + gap / 2, 0f, if (b == size.width) b else b - gap / 2, size.height) {
          drawRoundRect(Color.White.copy(alpha = .28f), Offset(0f, top), Size(size.width, thick), CornerRadius(thick / 2))
          drawRect(Color.White.copy(alpha = .3f), Offset(0f, top), Size(x(engine.buffered), thick))
          drawRect(c.fill, Offset(0f, top), Size(x(now), thick))
          for (s in engine.segments) if (!s.point) Category.of(s.category)?.let { drawRect(Color(it.colour), Offset(x(s.start), top), Size((x(s.end) - x(s.start)).coerceAtLeast(2f), thick), alpha = .85f) }
        }
      }
      engine.segments.find { it.point }?.let { drawCircle(Color(Category.HIGHLIGHT.colour), thick * .8f, Offset(x(it.start), mid)) }
      drawCircle(c.fill, (7 + 4 * grow).dp.toPx(), Offset(x(now), mid))
    }
  }
}

/** Over the bar while a finger drags: the time, the chapter and what SponsorBlock calls it there. */
@Composable
fun SeekTip(engine: Engine, t: Double) {
  val chapter = engine.timeline.chapters.lastOrNull { it.start <= t }?.title
  val sponsor = engine.segments.find { !it.point && t >= it.start && t < it.end }?.let { Category.of(it.category) }
  Column(
    Modifier.layout { measurable, limits ->
      // Over the finger, but never past the edge.
      val p = measurable.measure(limits.copy(minWidth = 0))
      val x = if (engine.length > 0) (t / engine.length * limits.maxWidth - p.width / 2).toInt() else 0
      layout(limits.maxWidth, p.height) { p.place(x.coerceIn(0, (limits.maxWidth - p.width).coerceAtLeast(0)), 0) }
    }.clip(RoundedCornerShape(10.dp)).background(Color.Black.copy(alpha = .78f)).padding(horizontal = 14.dp, vertical = 7.dp).widthIn(max = 260.dp),
    horizontalAlignment = Alignment.CenterHorizontally,
  ) {
    sponsor?.let { Text(it.says, color = Color(it.colour), style = Type.small, fontWeight = FontWeight.Bold) }
    if (!chapter.isNullOrEmpty()) Text(chapter, color = Color.White, style = Type.small, maxLines = 1, overflow = TextOverflow.Ellipsis)
    Text(clock(t), color = Color.White, style = Type.number, fontSize = 20.sp, lineHeight = 24.sp)
  }
}
