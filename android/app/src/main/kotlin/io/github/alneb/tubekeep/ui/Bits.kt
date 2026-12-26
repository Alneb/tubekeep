package io.github.alneb.tubekeep.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.*
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil3.compose.AsyncImage

val PAD = 16.dp

/** A round button of an icon. */
@Composable
fun Press(glyph: Glyph, says: String, modifier: Modifier = Modifier, size: Dp = 48.dp, icon: Dp = 23.dp, tint: Color = LocalContentColor.current, enabled: Boolean = true, onClick: () -> Unit) {
  Box(modifier.size(size).clip(CircleShape).clickable(enabled, role = Role.Button, onClick = onClick).semantics { contentDescription = says }, Alignment.Center) {
    Icon(glyph, icon, if (enabled) tint else tint.copy(alpha = .35f))
  }
}

@Composable
fun Button(text: String, modifier: Modifier = Modifier, glyph: Glyph? = null, primary: Boolean = false, on: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
  val c = LocalColours.current
  val ink = if (primary) c.on else if (on) c.accent else c.ink
  Row(
    modifier.heightIn(min = 42.dp).clip(RoundedCornerShape(21.dp)).background(if (primary) c.fill.copy(alpha = if (enabled) 1f else .45f) else if (on) c.chosen else c.hover)
      .clickable(enabled, role = Role.Button, onClick = onClick).padding(horizontal = 16.dp, vertical = 8.dp),
    Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), Alignment.CenterVertically,
  ) {
    glyph?.let { Icon(it, 18.dp, ink) }
    Text(text, color = ink, style = Type.strong, maxLines = 1, overflow = TextOverflow.Ellipsis)
  }
}

/** One of several choices in a row. */
@Composable
fun Chip(text: String, on: Boolean, onClick: () -> Unit) {
  val c = LocalColours.current
  Box(
    Modifier.height(34.dp).clip(RoundedCornerShape(10.dp)).background(if (on) c.ink else c.hover).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 13.dp),
    Alignment.Center,
  ) { Text(text, color = if (on) c.panel else c.ink, style = Type.strong, fontSize = 14.sp, maxLines = 1) }
}

@Composable
fun Chips(content: @Composable RowScope.() -> Unit) =
  Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = PAD, vertical = 6.dp), Arrangement.spacedBy(8.dp), content = content)

@Composable
fun Heading(text: String, modifier: Modifier = Modifier, end: @Composable () -> Unit = {}) =
  Row(modifier.fillMaxWidth().padding(start = PAD, end = 6.dp, top = 14.dp, bottom = 6.dp).heightIn(min = 32.dp), verticalAlignment = Alignment.CenterVertically) {
    Text(text, Modifier.weight(1f).semantics { heading() }, style = Type.heading)
    end()
  }

/** The top of a page: the way back, its name, and what one can do. */
@Composable
fun Head(title: String, back: (() -> Unit)? = null, end: @Composable RowScope.() -> Unit = {}) {
  Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = if (back == null) PAD else 4.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
    back?.let { Press(Glyph.BACK, "Back", onClick = it) }
    Text(title, Modifier.weight(1f).semantics { heading() }, style = if (back == null) Type.title else Type.heading, maxLines = 1, overflow = TextOverflow.Ellipsis)
    end()
  }
}

@Composable
fun Mark(size: Dp = 26.dp) {
  val c = LocalColours.current
  Box(Modifier.size(size * 1.35f, size).clip(RoundedCornerShape(size * .28f)).background(c.fill), Alignment.Center) { Icon(Glyph.MARK, size * .62f, c.on) }
}

private fun hue(s: String): Float = s.fold(0) { h, c -> (h * 31 + c.code) % 360 }.toFloat()

/** A channel's picture, or its first letter until there is one. */
@Composable
fun Avatar(id: String?, name: String, size: Dp) {
  val api = LocalModel.current.api
  Box(Modifier.size(size).clip(CircleShape).background(Color.hsl(hue(id ?: name), .42f, .42f)), Alignment.Center) {
    Text(name.trim().take(1).uppercase(), color = Color.White, fontSize = (size.value * .42f).sp, fontWeight = FontWeight.Bold, style = Type.text)
    if (id != null) AsyncImage(api.url("/channel-art/$id/poster" + if (size <= 48.dp) "?w=96" else ""), null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
  }
}

@Composable
fun Spin(modifier: Modifier = Modifier, size: Dp = 30.dp, colour: Color = LocalColours.current.accent) =
  CircularProgressIndicator(modifier.size(size), color = colour, strokeWidth = 3.dp)

/** A page with nothing in it, and why. */
@Composable
fun Empty(glyph: Glyph, text: String, again: (() -> Unit)? = null) =
  Column(Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 56.dp), Arrangement.spacedBy(14.dp), Alignment.CenterHorizontally) {
    Icon(glyph, 38.dp, LocalColours.current.soft)
    Text(text, color = LocalColours.current.soft, textAlign = TextAlign.Center)
    again?.let { Button("Try again", glyph = Glyph.REFRESH, onClick = it) }
  }

@Composable
fun Field(says: String, value: String, change: (String) -> Unit, modifier: Modifier = Modifier, hint: String = "", kind: KeyboardType = KeyboardType.Text, action: ImeAction = ImeAction.Next, secret: Boolean = false, done: () -> Unit = {}) {
  val c = LocalColours.current
  Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
    if (says.isNotEmpty()) Text(says, style = Type.small, color = c.soft)
    BasicTextField(
      value, change, modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.hover).heightIn(min = 50.dp).padding(horizontal = 14.dp, vertical = 14.dp)
        .semantics { contentDescription = says.ifEmpty { hint } },
      textStyle = Type.text.copy(color = c.ink, fontSize = 16.sp), cursorBrush = SolidColor(c.accent), singleLine = true,
      keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, false, if (secret) KeyboardType.Password else kind, action),
      keyboardActions = KeyboardActions(onDone = { done() }, onGo = { done() }, onSearch = { done() }),
      visualTransformation = if (secret) PasswordVisualTransformation() else VisualTransformation.None,
      decorationBox = { inner -> Box { if (value.isEmpty()) Text(hint, color = c.soft.copy(alpha = .7f), fontSize = 16.sp); inner() } },
    )
  }
}

/** A sheet from below, in the page's colours; a tall one scrolls. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Sheet(title: String?, close: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
  val c = LocalColours.current
  ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true), sheetMaxWidth = 520.dp, containerColor = c.card, contentColor = c.ink, scrimColor = Color.Black.copy(alpha = .5f)) {
    title?.let { Text(it, Modifier.padding(start = 20.dp, end = 20.dp, bottom = 8.dp), style = Type.heading, maxLines = 2, overflow = TextOverflow.Ellipsis) }
    LazyColumn(Modifier.fillMaxWidth()) { item { Column(Modifier.padding(bottom = 16.dp), content = content) } }
  }
}

/** A line of a sheet or of the settings. */
@Composable
fun Line(text: String, glyph: Glyph? = null, value: String? = null, under: String? = null, on: Boolean? = null, danger: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
  val c = LocalColours.current
  val ink = if (danger) Color(0xFFE0525B) else if (on == true) c.accent else c.ink
  Row(
    Modifier.fillMaxWidth().clickable(enabled, onClick = onClick).heightIn(min = 52.dp).padding(horizontal = 20.dp, vertical = 8.dp),
    Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
  ) {
    glyph?.let { Icon(it, 22.dp, if (danger) ink else c.soft) }
    Column(Modifier.weight(1f)) {
      Text(text, color = if (enabled) ink else c.soft, style = if (on == true) Type.strong else Type.text, fontSize = 16.sp)
      under?.let { Text(it, color = c.soft, style = Type.small) }
    }
    value?.let { Text(it, Modifier.widthIn(max = 170.dp), color = c.soft, maxLines = 1, overflow = TextOverflow.Ellipsis) }
    if (on == true) Icon(Glyph.CHECK, 20.dp, c.accent)
  }
}

@Composable
fun Toggle(text: String, under: String?, on: Boolean, change: (Boolean) -> Unit) {
  val c = LocalColours.current
  Row(
    Modifier.fillMaxWidth().clickable(role = Role.Switch) { change(!on) }.heightIn(min = 54.dp).padding(horizontal = 20.dp, vertical = 8.dp),
    Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
  ) {
    Column(Modifier.weight(1f)) {
      Text(text, fontSize = 16.sp)
      under?.let { Text(it, color = c.soft, style = Type.small) }
    }
    Box(Modifier.size(46.dp, 27.dp).clip(CircleShape).background(if (on) c.fill else c.ink.copy(alpha = .25f)).padding(3.dp), if (on) Alignment.CenterEnd else Alignment.CenterStart) {
      Box(Modifier.size(21.dp).clip(CircleShape).background(if (on) c.on else c.panel))
    }
  }
}
