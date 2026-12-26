package io.github.alneb.tubekeep.ui

import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import io.github.alneb.tubekeep.Model
import io.github.alneb.tubekeep.Stage
import io.github.alneb.tubekeep.linksIn
import kotlinx.coroutines.delay

@Composable
fun App(model: Model, small: Boolean) = CompositionLocalProvider(LocalModel provides model) {
  Look(model.prefs) {
    val c = LocalColours.current
    Box(Modifier.fillMaxSize().background(c.wall)) {
      when {
        // The small window over other apps: the picture and its captions, nothing to touch.
        small -> Box(Modifier.fillMaxSize()) { Picture(model.engine, false, Modifier.fillMaxSize()); Captions(model.engine, false) }
        model.offline -> Frame(model)
        !model.ready -> Box(Modifier.fillMaxSize().background(c.panel), Alignment.Center) { Mark(44.dp) }
        model.away != null -> Box(Modifier.fillMaxSize().background(c.panel).systemBarsPadding(), Alignment.Center) {
          Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Empty(Glyph.ALERT, "${model.away}\n${model.api.address}") { model.enter() }
            if (model.kept.all.values.any { it.stage == Stage.HERE }) Button("Videos on this phone", Modifier.padding(bottom = 12.dp), Glyph.DOWNLOAD, primary = true) { model.stay() }
            Button("Another server") { model.away = null }
          }
        }
        model.me == null -> SignIn()
        else -> Frame(model)
      }
    }
  }
}

@Composable
private fun BoxScope.Frame(model: Model) {
  val c = LocalColours.current
  val engine = model.engine
  val holder = rememberSaveableStateHolder()
  val page = model.pages.last()
  BackHandler(model.pages.size > 1 && !model.watching) { model.back() }
  val bottom = with(LocalDensity.current) { WindowInsets.navigationBars.getBottom(this).toDp() }
  val tabs = 58.dp + bottom
  val light = (if (model.watching) androidx.compose.ui.graphics.Color.Black else c.panel).luminance() > .4f
  val window = LocalActivity.current?.window
  SideEffect {
    window?.let { WindowCompat.getInsetsController(it, it.decorView).run { isAppearanceLightStatusBars = light; isAppearanceLightNavigationBars = (if (model.watching) c.panel else c.wall).luminance() > .4f } }
  }
  Column(Modifier.fillMaxSize()) {
    // The page is a sheet on the wall, round at its lower corners, as in the web app.
    Box(Modifier.weight(1f).fillMaxWidth().clip(RoundedCornerShape(bottomStart = 20.dp, bottomEnd = 20.dp)).background(c.panel).statusBarsPadding().windowInsetsPadding(WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal))) {
      AnimatedContent(page, transitionSpec = { fadeIn(tween(160)) togetherWith fadeOut(tween(90)) }, label = "page") { p ->
        holder.SaveableStateProvider(System.identityHashCode(p)) { Shown(p) }
      }
    }
    if (engine.card != null) Spacer(Modifier.height(STRIP))
    In(c.ground()) {
      Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp).padding(bottom = bottom).height(58.dp), verticalAlignment = Alignment.CenterVertically) {
        val root = model.pages.getOrNull(1) ?: model.pages.first()
        Tab(Glyph.HOME, "Home", model.pages.size == 1) { if (page is Page.Home) model.attempt { page.feed(model.prefs.homeSort).grid.animateScrollToItem(0) } else { val home = model.pages.first(); model.pages.clear(); model.pages += home } }
        Tab(Glyph.LIBRARY, "Library", root is Page.Library) { model.root(Page.Library()) }
        Tab(Glyph.PLUS, "Add", false) { model.adding = true }
        Tab(Glyph.CHANNELS, "Channels", root is Page.Channels) { model.root(Page.Channels()) }
        Tab(Glyph.DOWNLOAD, "Queue", root is Page.Queue) { model.root(Page.Queue()) }
      }
    }
  }
  if (engine.card != null) Watch(engine, tabs)
  if (model.adding) AddSheet(model) { model.adding = false }
  model.notice?.let { text ->
    LaunchedEffect(text) { delay(3_500); model.notice = null }
    Text(
      text, Modifier.align(Alignment.BottomCenter).padding(bottom = tabs + (if (engine.card != null) STRIP else 0.dp) + 14.dp).padding(horizontal = 16.dp)
        .clip(RoundedCornerShape(12.dp)).background(c.ink).clickable { model.notice = null }.padding(horizontal = 18.dp, vertical = 12.dp), c.panel, style = Type.strong,
    )
  }
}

@Composable
private fun RowScope.Tab(glyph: Glyph, says: String, on: Boolean, onClick: () -> Unit) {
  val c = LocalColours.current
  Column(
    Modifier.weight(1f).fillMaxHeight().clickable(remember { MutableInteractionSource() }, null, role = Role.Tab, onClick = onClick).semantics { selected = on },
    Arrangement.spacedBy(3.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
  ) {
    Icon(glyph, 23.dp, if (on) c.ink else c.soft)
    Text(says, color = if (on) c.ink else c.soft, fontSize = 12.sp, lineHeight = 14.sp, fontWeight = if (on) FontWeight.Bold else FontWeight.Medium, maxLines = 1)
  }
}

/** A link typed or pasted; one already copied stands there. */
@Suppress("DEPRECATION") // Its successor only reads the clipboard in a coroutine; this is one read as the sheet opens.
@Composable
private fun AddSheet(model: Model, close: () -> Unit) {
  val clipboard = LocalClipboardManager.current
  var typed by remember { mutableStateOf(linksIn(clipboard.getText()?.text.orEmpty()).firstOrNull().orEmpty()) }
  var later by remember { mutableStateOf(false) }
  val add = {
    val targets = typed.split(Regex("\\s+")).filter { it.isNotEmpty() }
    if (targets.isNotEmpty()) { close(); model.attempt { model.notice = model.download(targets, later) } }
  }
  Sheet("Add a video", close) {
    Column(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(12.dp)) {
      Field("", typed, { typed = it }, hint = "A YouTube link", kind = KeyboardType.Uri, action = ImeAction.Done, done = add)
      Text("Or share it from YouTube to tubekeep.", color = LocalColours.current.soft, style = Type.small)
    }
    Toggle("Also save to Watch later", null, later) { later = it }
    Box(Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) { Button("Download", Modifier.fillMaxWidth(), Glyph.DOWNLOAD, primary = true, enabled = typed.isNotBlank(), onClick = add) }
  }
}
