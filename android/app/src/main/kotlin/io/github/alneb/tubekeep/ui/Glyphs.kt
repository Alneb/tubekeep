package io.github.alneb.tubekeep.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** The web app's icons (web/src/lib/Icon.svelte, lucide's style, ISC licence) in a box of 24; `!` is filled, the rest drawn as a line. */
enum class Glyph(vararg parts: String) {
  MENU("M4 6L20 6", "M4 12L20 12", "M4 18L20 18"),
  SEARCH("M4 11a7 7 0 1 0 14 0a7 7 0 1 0 -14 0z", "M21 21L16.65 16.65"),
  PLUS("M12 5v14", "M5 12h14"),
  HOME("M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z"),
  CLOCK("M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0z", "M12 7v5l3 2"),
  LIBRARY("M4 3h5a1 1 0 0 1 1 1v5a1 1 0 0 1 -1 1h-5a1 1 0 0 1 -1 -1v-5a1 1 0 0 1 1 -1z", "M15 3h5a1 1 0 0 1 1 1v5a1 1 0 0 1 -1 1h-5a1 1 0 0 1 -1 -1v-5a1 1 0 0 1 1 -1z", "M15 14h5a1 1 0 0 1 1 1v5a1 1 0 0 1 -1 1h-5a1 1 0 0 1 -1 -1v-5a1 1 0 0 1 1 -1z", "M4 14h5a1 1 0 0 1 1 1v5a1 1 0 0 1 -1 1h-5a1 1 0 0 1 -1 -1v-5a1 1 0 0 1 1 -1z"),
  HISTORY("M3 12a9 9 0 1 0 3-6.7L3 8", "M3 3v5h5", "M12 7v5l3 2"),
  GONE("M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0z", "m5.7 5.7 12.6 12.6"),
  DOWNLOAD("M12 4v12", "m6 11 6 6 6-6", "M5 21h14"),
  SETTINGS("M9 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0z", "M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"),
  CHECK("M20 6 9 17l-5-5"),
  ALERT("M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z", "M12 9v4", "M12 17h.01"),
  CHANNELS("M5 8a4 4 0 1 0 8 0a4 4 0 1 0 -8 0z", "M2 21a7 7 0 0 1 14 0", "M16 4a4 4 0 0 1 0 8", "M22 21a7 7 0 0 0-4-6.3"),
  TRASH("M3 6h18", "M8 6V4h8v2", "M19 6l-1 14H6L5 6"),
  PLAY("m7 4 13 8-13 8z"),
  PAUSE("M7 4h2a1 1 0 0 1 1 1v14a1 1 0 0 1 -1 1h-2a1 1 0 0 1 -1 -1v-14a1 1 0 0 1 1 -1z", "M15 4h2a1 1 0 0 1 1 1v14a1 1 0 0 1 -1 1h-2a1 1 0 0 1 -1 -1v-14a1 1 0 0 1 1 -1z"),
  NEXT("m5 4 10 8-10 8z", "M19 5v14"),
  HEADPHONES("M4 14v-2a8 8 0 0 1 16 0v2", "M4 14h2a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-2a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1z", "M18 14h2a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-2a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1z"),
  CAPTIONS("M4 5h16a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2z", "M10 10.5a2 2 0 1 0 0 3", "M17 10.5a2 2 0 1 0 0 3"),
  FULLSCREEN("M8 3H5a2 2 0 0 0-2 2v3", "M21 8V5a2 2 0 0 0-2-2h-3", "M3 16v3a2 2 0 0 0 2 2h3", "M16 21h3a2 2 0 0 0 2-2v-3"),
  FULLSCREEN_EXIT("M8 3v3a2 2 0 0 1-2 2H3", "M21 8h-3a2 2 0 0 1-2-2V3", "M3 16h3a2 2 0 0 1 2 2v3", "M16 21v-3a2 2 0 0 1 2-2h3"),
  SHARE("M15 5a3 3 0 1 0 6 0a3 3 0 1 0 -6 0z", "M3 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0z", "M15 19a3 3 0 1 0 6 0a3 3 0 1 0 -6 0z", "m8.6 13.5 6.8 4", "m15.4 6.5-6.8 4"),
  PIP("M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2v-12a2 2 0 0 1 2 -2z", "M13 12h6a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-6a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1z"),
  CHAT("M8 10h8M8 14h5", "M12 3a9 9 0 0 0-7.7 13.6L3 21l4.6-1.2A9 9 0 1 0 12 3z"),
  COMMENT("M20 4H4a1 1 0 0 0-1 1v12a1 1 0 0 0 1 1h3v3.5l5-3.5h8a1 1 0 0 0 1-1V5a1 1 0 0 0-1-1z"),
  TEXT("M5 6h14M5 11h14M5 16h9"),
  LIST("M4 6h11", "M4 12h11", "M4 18h7", "m16 15 5 3-5 3z"),
  DOWN("m6 9 6 6 6-6"),
  UP("m6 15 6-6 6 6"),
  RIGHT("m9 6 6 6-6 6"),
  BACK("m15 18-6-6 6-6"),
  X("M6 6l12 12", "M18 6 6 18"),
  SPEED("M4.5 18a9 9 0 1 1 15 0", "m12 14 4-5"),
  MORE("!M3.1 12a1.9 1.9 0 1 0 3.8 0a1.9 1.9 0 1 0 -3.8 0z", "!M10.1 12a1.9 1.9 0 1 0 3.8 0a1.9 1.9 0 1 0 -3.8 0z", "!M17.1 12a1.9 1.9 0 1 0 3.8 0a1.9 1.9 0 1 0 -3.8 0z"),
  MARK("!M7 4.5v15l12-7.5z"),
  EXTERNAL("M14 4h6v6", "M20 4 11 13", "M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"),
  SUBS("M4 11a9 9 0 0 1 9 9", "M4 4a16 16 0 0 1 16 16", "M4 19a1 1 0 1 0 2 0a1 1 0 1 0 -2 0z"),
  THUMB_UP("M7 10v11", "M15 5.9 14 10h5.8a2 2 0 0 1 2 2.4l-1.4 7A2 2 0 0 1 18.4 21H7V10l4-8a3 3 0 0 1 4 3.9z"),
  FILM("M5 5h14a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2z", "M7 5v14M17 5v14M3 12h18"),
  REFRESH("M21 12a9 9 0 1 1-3-6.7L21 8", "M21 3v5h-5"),
  USER("M8 8a4 4 0 1 0 8 0a4 4 0 1 0 -8 0z", "M4 21a8 8 0 0 1 16 0"),
  LOGOUT("M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4", "m16 17 5-5-5-5", "M21 12H9"),
  SLIDERS("M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M1 14h6M9 8h6M17 16h6"),
  PIN("M12 17v5", "M9 3h6l-1 7 4 4H6l4-4z"),
  HEART("M19 14c1.5-1.5 3-3.2 3-5.5A5.5 5.5 0 0 0 12 5.5 5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4 3 5.5l7 7z"),
  SORT_LINES("M4 7h16M4 12h11M4 17h6"),
  LOOK("M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0z", "!M12 3a9 9 0 0 1 0 18z"),
  ;

  val paths by lazy { parts.map { it.startsWith("!") to PathParser().parsePathString(it.removePrefix("!")).toPath() } }
}

@Composable
fun Icon(glyph: Glyph, size: Dp = 22.dp, tint: Color = LocalContentColor.current, modifier: Modifier = Modifier, filled: Boolean = false) {
  Canvas(modifier.size(size)) {
    scale(this.size.width / 24f, Offset.Zero) {
      for ((solid, path) in glyph.paths) {
        if (solid || filled) drawPath(path, tint)
        if (!solid) drawPath(path, tint, style = Stroke(1.8f, cap = StrokeCap.Round, join = StrokeJoin.Round))
      }
    }
  }
}
