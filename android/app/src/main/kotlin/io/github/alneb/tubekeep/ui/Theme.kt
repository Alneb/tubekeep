package io.github.alneb.tubekeep.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.foundation.text.selection.TextSelectionColors
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.text.ExperimentalTextApi
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import io.github.alneb.tubekeep.Hours
import io.github.alneb.tubekeep.Model
import io.github.alneb.tubekeep.Prefs
import io.github.alneb.tubekeep.R

/** A palette by day or by night: the page is a `panel`; the tabs and the strip lie on the `wall` around it. */
@Immutable
data class Colours(
  val wall: Color, val wallInk: Color, val wallAccent: Color, val wallOn: Color,
  val panel: Color, val ink: Color, val accent: Color, val fill: Color, val on: Color, private val softness: Float = .7f,
) {
  val soft = lerp(panel, ink, softness)
  val line = ink.copy(alpha = .13f)
  val hover = ink.copy(alpha = .07f)
  val chosen = accent.copy(alpha = .16f)
  val card = lerp(panel, ink, .05f)

  /** The wall's colours under the page's names, so a part is written once. */
  fun ground() = copy(panel = wall, ink = wallInk, accent = wallAccent, fill = wallAccent, on = wallOn, softness = .78f)
}

val LocalColours = staticCompositionLocalOf { Palette.BLUE.night }
val LocalModel = staticCompositionLocalOf<Model> { error("no model") }

@OptIn(ExperimentalTextApi::class)
private fun family(font: Int, vararg weights: Int) =
  FontFamily(weights.map { Font(font, FontWeight(it), variationSettings = FontVariation.Settings(FontVariation.weight(it))) })

private val TEXT = family(R.font.figtree, 400, 500, 600, 700)
private val TITLE = family(R.font.hanken_grotesk, 800)

object Type {
  val text = TextStyle(fontFamily = TEXT, fontSize = 15.sp, lineHeight = 21.sp)
  val strong = text.copy(fontWeight = FontWeight.SemiBold)
  val small = text.copy(fontSize = 13.sp, lineHeight = 17.sp)
  val number = small.copy(fontFeatureSettings = "tnum", fontWeight = FontWeight.SemiBold)
  val card = text.copy(fontSize = 16.sp, lineHeight = 21.sp, fontWeight = FontWeight.SemiBold)
  val heading = TextStyle(fontFamily = TITLE, fontWeight = FontWeight.ExtraBold, fontSize = 19.sp, lineHeight = 25.sp)
  val title = heading.copy(fontSize = 28.sp, lineHeight = 33.sp)
}

@Composable
fun dark(prefs: Prefs): Boolean = when (prefs.hours) { Hours.SYSTEM -> isSystemInDarkTheme(); Hours.DARK -> true; Hours.LIGHT -> false }

@Composable
fun Look(prefs: Prefs, content: @Composable () -> Unit) {
  val dark = dark(prefs)
  val c = if (dark) prefs.palette.night else prefs.palette.day
  val scheme = (if (dark) darkColorScheme() else lightColorScheme()).copy(
    primary = c.fill, onPrimary = c.on, background = c.panel, onBackground = c.ink, surface = c.panel, onSurface = c.ink,
    surfaceVariant = c.card, onSurfaceVariant = c.soft, surfaceContainer = c.panel, surfaceContainerLow = c.panel, surfaceContainerHigh = c.panel,
    surfaceContainerHighest = c.card, outline = c.soft, outlineVariant = c.line, secondaryContainer = c.hover, onSecondaryContainer = c.ink,
  )
  MaterialTheme(colorScheme = scheme) { In(c, content) }
}

@Composable
fun In(colours: Colours, content: @Composable () -> Unit) = CompositionLocalProvider(
  LocalColours provides colours, LocalContentColor provides colours.ink, LocalTextStyle provides Type.text,
  LocalTextSelectionColors provides TextSelectionColors(colours.accent, colours.accent.copy(alpha = .35f)), content = content,
)
