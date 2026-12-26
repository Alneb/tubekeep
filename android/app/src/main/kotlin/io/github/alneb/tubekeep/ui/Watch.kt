package io.github.alneb.tubekeep.ui

import android.app.Activity
import android.content.Intent
import android.content.pm.ActivityInfo
import android.net.Uri
import android.provider.Settings
import android.view.OrientationEventListener
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.lerp
import androidx.compose.ui.util.lerp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import coil3.compose.AsyncImage
import io.github.alneb.tubekeep.*
import io.github.alneb.tubekeep.player.*
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

val STRIP = 64.dp

/** Full screen: asked for with the button or a swipe, or because the phone was turned. */
class Screen(private val activity: Activity?) {
  var asked by mutableStateOf(false)
  /** The way the phone lies now, for giving the turning back to it. */
  private val turning = activity?.let {
    object : OrientationEventListener(it) {
      override fun onOrientationChanged(degrees: Int) {
        if (degrees == ORIENTATION_UNKNOWN) return
        val aside = degrees in 60..120 || degrees in 240..300
        val upright = degrees < 25 || degrees > 335
        // Once the phone lies as the picture does, it may turn it again by itself, where the person lets it.
        val lets = Settings.System.getInt(it.contentResolver, Settings.System.ACCELEROMETER_ROTATION, 0) == 1
        if (lets && ((asked && aside) || (!asked && upright))) { it.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED; asked = false; disable() }
      }
    }
  }

  fun set(full: Boolean, shape: Float) {
    asked = full
    activity?.requestedOrientation = if (!full) ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT else if (shape >= 1) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
    // An upright video in full screen lies as the phone does anyway: nothing to wait for.
    if (full && shape < 1) turning?.disable() else turning?.enable()
  }

  fun leave() {
    turning?.disable()
    asked = false
    activity?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
  }
}

/**
 * The open video over the pages: the player with its page below, or folded into a strip above the tabs. The finger
 * moves it between the two, and the picture never stops. `under`: how much of the bottom the tabs take.
 */
@Composable
fun BoxScope.Watch(engine: Engine, under: Dp) {
  val model = LocalModel.current
  val activity = LocalActivity.current
  val scope = rememberCoroutineScope()
  val screen = remember(activity) { Screen(activity) }
  val config = LocalConfiguration.current
  val phone = config.smallestScreenWidthDp < 600
  val aside = config.screenWidthDp > config.screenHeightDp
  val full = model.watching && (screen.asked || (phone && aside))
  // 0: the whole page; 1: the strip.
  val fold = remember { Animatable(if (model.watching) 1f else 1f) }
  val glide = spring<Float>(dampingRatio = .9f, stiffness = 420f)
  LaunchedEffect(model.watching) { fold.animateTo(if (model.watching) 0f else 1f, glide); if (!model.watching) screen.leave() }
  DisposableEffect(Unit) { onDispose { screen.leave() } }
  FullScreen(full)
  var menu by remember { mutableStateOf(false) }
  var panel by remember(engine.card?.id) { mutableStateOf<Panel?>(null) }
  val setFull = { on: Boolean -> screen.set(on, engine.shape) }
  BackHandler(model.watching) { if (full) setFull(false) else if (panel != null) panel = null else model.watching = false }

  BoxWithConstraints(Modifier.matchParentSize()) {
    val density = LocalDensity.current
    val top = with(density) { WindowInsets.statusBars.getTop(this) }
    val w = constraints.maxWidth
    val h = constraints.maxHeight
    val strip = with(density) { STRIP.roundToPx() }
    val low = h - strip - with(density) { under.roundToPx() }
    val wide = !full && w > h // a tablet on its side: the page stands beside
    // An upright video gets more height, as on YouTube, but leaves room for its page.
    val tall = if (wide) (w * .62f / (16f / 9)).roundToInt() else (w / engine.shape.coerceIn(1f, 16f / 9)).roundToInt().coerceAtMost((h * .55f).roundToInt())
    val folding = remember(low) {
      object : Folding {
        override fun by(dy: Float) { scope.launch { fold.snapTo((dy / low).coerceIn(0f, 1f)) } }
        override fun end(speed: Float) {
          val down = speed > 900 || (speed > -900 && fold.value > .33f)
          if (down) model.watching = false
          scope.launch { fold.animateTo(if (down) 1f else 0f, glide) }
        }
      }
    }
    val c = LocalColours.current
    val f = { if (full) 0f else fold.value }

    // ---- the page behind the picture
    Box(
      Modifier.graphicsLayer { translationY = f() * low }.fillMaxSize().drawBehind { drawRect(if (f() > .5f) c.wall else c.panel, alpha = if (f() < 1f) 1f else 0f) }
        .then(if (model.watching) Modifier.pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent() } } else Modifier),
    ) {
      val open by remember { derivedStateOf { fold.value < .98f } }
      if (!full && open) {
        val offset = with(density) { (top + tall).toDp() }
        Box(Modifier.graphicsLayer { alpha = (1 - f() * 2.2f).coerceIn(0f, 1f) }.then(if (wide) Modifier.padding(top = with(density) { top.toDp() }) else Modifier.padding(top = offset)).fillMaxSize()) {
          val p = panel
          if (wide) Row {
            Box(Modifier.weight(.62f).padding(top = with(density) { tall.toDp() })) { Under(engine, { panel = it }, next = false) }
            Box(Modifier.weight(.38f)) { if (p == null) NextList(engine) else PanelView(engine, p) { panel = null } }
          } else {
            Under(engine, { panel = it }, next = true)
            androidx.compose.animation.AnimatedVisibility(p != null, enter = androidx.compose.animation.slideInVertically { it }, exit = androidx.compose.animation.slideOutVertically { it }) {
              val last = remember { mutableStateOf(p) }
              if (p != null) last.value = p
              last.value?.let { PanelView(engine, it) { panel = null } }
            }
          }
        }
      }
    }

    // ---- the strip's words and buttons, beside the small picture
    val folded by remember { derivedStateOf { fold.value > .6f } }
    if (folded && !full) In(c.ground()) {
      Strip(engine, Modifier.graphicsLayer { translationY = f() * low; alpha = ((f() - .7f) / .3f).coerceIn(0f, 1f) }.fillMaxWidth().height(STRIP).background(LocalColours.current.panel)
        .pointerInput(low) {
          var speed = 0f
          var sum = 0f
          detectVerticalDragGestures({ sum = 0f }, {
            if (sum < -40 || speed < -8) model.watching = true else if (sum > 90) engine.close()
            scope.launch { if (!model.watching) fold.animateTo(1f, glide) }
          }) { change, dy -> sum += dy; speed = dy; change.consume(); scope.launch { fold.snapTo((1 + sum / low).coerceIn(0f, 1f)) } }
        }) { model.watching = true }
    }

    // ---- the one picture
    Box(
      Modifier.layout { measurable, _ ->
        val x = f()
        val stripW = strip * 16 / 9
        // It narrows only on the last stretch, as on YouTube: until then it keeps the page's width.
        val n = ((x - .55f) / .45f).coerceIn(0f, 1f)
        val wPage = if (wide) (w * .62f).roundToInt() else w
        val pw = if (full) w else lerp(wPage, stripW, n)
        val ph = if (full) h else lerp(tall, strip, x)
        val p = measurable.measure(Constraints.fixed(pw, ph))
        layout(w, h) { p.place(0, if (full) 0 else lerp(top, low, x)) }
      },
    ) {
      val asPage by remember { derivedStateOf { fold.value < .5f } }
      if (asPage || full) PlayerView(engine, full, folding, setFull, { model.watching = false }, { menu = true }, Modifier.fillMaxSize())
      else Picture(engine, false, Modifier.fillMaxSize().clickable { model.watching = true })
    }
  }
  if (menu) PlayerMenu(engine) { menu = false }
}

/** Without the system's bars; a swipe from the edge brings them for a moment. */
@Composable
private fun FullScreen(on: Boolean) {
  val window = LocalActivity.current?.window ?: return
  DisposableEffect(on) {
    val bars = WindowCompat.getInsetsController(window, window.decorView)
    if (on) {
      bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
      bars.hide(WindowInsetsCompat.Type.systemBars())
    }
    onDispose { if (on) bars.show(WindowInsetsCompat.Type.systemBars()) }
  }
}

@Composable
private fun Strip(engine: Engine, modifier: Modifier, open: () -> Unit) {
  val c = LocalColours.current
  var part by remember { mutableFloatStateOf(0f) }
  LaunchedEffect(engine.card?.id) { while (true) { part = if (engine.length > 0) (engine.position / engine.length).toFloat() else 0f; delay(500) } }
  Box(modifier) {
    Row(Modifier.fillMaxSize().clickable(onClick = open).padding(start = STRIP * 16 / 9 + 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
      Column(Modifier.weight(1f)) {
        Text(engine.card?.title.orEmpty(), style = Type.strong, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(engine.video?.channelName ?: engine.card?.channelName.orEmpty(), color = c.soft, style = Type.small, maxLines = 1, overflow = TextOverflow.Ellipsis)
      }
      Press(if (engine.playing) Glyph.PAUSE else Glyph.MARK, if (engine.playing) "Pause" else "Play", onClick = engine::toggle)
      Press(Glyph.X, "Close the video", onClick = engine::close)
    }
    Box(Modifier.align(Alignment.BottomStart).fillMaxWidth(part.coerceIn(0f, 1f)).height(2.dp).background(c.fill))
  }
}

enum class Panel(val says: String) { COMMENTS("Comments"), TRANSCRIPT("Transcript"), CHAT("Live chat"), ABOUT("Description") }

// ---------------------------------------------------------------- the page under the picture

@Composable
private fun Under(engine: Engine, show: (Panel) -> Unit, next: Boolean) {
  val model = LocalModel.current
  val c = LocalColours.current
  val card = engine.card ?: return
  val v = engine.video
  var saving by remember { mutableStateOf(false) }
  var more by remember { mutableStateOf(false) }
  var dropping by remember { mutableStateOf(false) }
  LazyColumn(Modifier.fillMaxSize(), rememberSaveableListState(card.id), PaddingValues(bottom = 28.dp)) {
    item("title") {
      Column(Modifier.fillMaxWidth().clickable { show(Panel.ABOUT) }.padding(horizontal = PAD, vertical = 12.dp), Arrangement.spacedBy(5.dp)) {
        Text(v?.title ?: card.title, style = Type.heading, fontSize = Type.heading.fontSize * 1.05f, maxLines = 3, overflow = TextOverflow.Ellipsis)
        val facts = listOfNotNull(v?.counts?.views?.let { "${short(it)} views" }, ago(v?.uploadDate ?: card.uploadDate).ifEmpty { null }).joinToString("  ")
        Text(buildAnnotatedString { append(facts); withStyle(SpanStyle(c.ink, fontWeight = FontWeight.SemiBold)) { append("  …more") } }, color = c.soft, style = Type.small)
      }
    }
    item("channel") {
      val (id, name) = (v?.channelId ?: card.channelId) to (v?.channelName ?: card.channelName)
      Row(Modifier.fillMaxWidth().clickable { model.go(Page.Channel(id, name)) }.padding(horizontal = PAD, vertical = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Avatar(id, name, 38.dp)
        Text(name, Modifier.weight(1f), style = Type.strong, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Icon(Glyph.RIGHT, 18.dp, c.soft)
      }
    }
    item("acts") {
      val activity = LocalActivity.current
      Chips {
        if (v != null) {
          v.votes?.let { votes ->
            Button(short(votes.likes) + if (model.prefs.dislikes) "   ·   ${short(votes.dislikes)} dislikes" else "", glyph = Glyph.THUMB_UP) { show(Panel.ABOUT) }
          }
          Button("Later", glyph = Glyph.CLOCK, on = v.later) { engine.later(!v.later) }
          Button("Watched", glyph = Glyph.CHECK, on = v.me.watchedAt != null) { engine.mark(v.me.watchedAt == null) }
          model.kept.all[v.id].let { k ->
            Button(
              when (k?.stage) { null -> "Download"; Stage.HERE -> "On this phone"; Stage.COMES -> "${(k.part * 100).toInt()} %"; Stage.WAITS -> "Waiting"; Stage.FAILED -> "Try again" },
              glyph = if (k?.stage == Stage.HERE) Glyph.CHECK else Glyph.DOWNLOAD, on = k?.stage == Stage.HERE,
            ) { if (k == null || k.stage == Stage.FAILED) model.kept.keep(listOf(engine.card!!.copy(media = v.media, channelId = v.channelId, channelName = v.channelName, duration = v.duration, uploadDate = v.uploadDate, title = v.title))) else dropping = true }
          }
          Button("Save", glyph = Glyph.LIST) { saving = true }
          if (!v.id.startsWith("own-")) Button("Share", glyph = Glyph.SHARE) {
            activity?.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, "https://youtu.be/${v.id}"), null))
          }
          if (v.subtitles.any { it.url != null }) Button("Transcript", glyph = Glyph.TEXT) { show(Panel.TRANSCRIPT) }
          if (v.hasChat) Button("Chat", glyph = Glyph.CHAT) { show(Panel.CHAT) }
          Button("Details", glyph = Glyph.FILM) { more = true }
        }
      }
    }
    if (v != null && v.availability in setOf("private", "deleted", "members_only")) item("gone") {
      Row(Modifier.padding(horizontal = PAD, vertical = 6.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Color(0xFFFFD166)).padding(12.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
        Icon(Glyph.GONE, 18.dp, Color(0xFF352300))
        Text("No longer on YouTube. This copy is yours.", color = Color(0xFF352300), style = Type.strong)
      }
    }
    if (engine.timeline.chapters.isNotEmpty()) item("chapters") { ChapterStrip(engine) }
    if (v?.hasComments == true) item("comments") {
      Row(Modifier.padding(horizontal = PAD, vertical = 8.dp).fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.hover).clickable { show(Panel.COMMENTS) }.padding(14.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
        Icon(Glyph.COMMENT, 19.dp, c.soft)
        Text("Comments", style = Type.strong)
        Text(v.counts.comments?.let(::short).orEmpty(), Modifier.weight(1f), color = c.soft)
        Icon(Glyph.DOWN, 18.dp, c.soft)
      }
    }
    if (next) nextItems(engine, model)
  }
  if (dropping) Sheet("On this phone", { dropping = false }) { Line("Remove from this phone", Glyph.TRASH, danger = true) { dropping = false; if (model.kept.here(card.id)) engine.close(); model.kept.drop(card.id) } }
  if (saving) SaveSheet(card.id) { saving = false }
  if (more) Sheet("Details", { more = false }) {
    val f = engine.format
    val s = engine.soundFormat
    val rows = listOfNotNull(
      f?.let { "Picture" to "${Engine.codec(it)}, ${it.width} × ${it.height}${if (it.frameRate > 0) ", ${it.frameRate.roundToInt()} fps" else ""}" },
      engine.decoder?.let { "Decoder" to it },
      s?.let { "Sound" to "${Engine.codec(it)}${if (it.channelCount > 0) ", ${it.channelCount} channels" else ""}" },
      f?.let { "Dropped frames" to "${engine.dropped}" },
      v?.subtitles?.size?.let { "Captions" to "$it" },
      v?.addedAt?.let { "Archived" to day(it) },
      "Video" to card.id,
    )
    for ((k, x) in rows) Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp)) { Text(k, Modifier.width(130.dp), color = c.soft); Text(x, Modifier.weight(1f)) }
  }
}

/** Another video starts its page at the top. */
@Composable
private fun rememberSaveableListState(key: String) = remember(key) { androidx.compose.foundation.lazy.LazyListState() }

private fun androidx.compose.foundation.lazy.LazyListScope.nextItems(engine: Engine, model: Model) {
  val list = engine.list
  if (list != null) {
    item("list") { Heading(list.title) }
    val held = list.entries.mapNotNull { it.card }
    itemsIndexed(held, { i, x -> "l$i${x.id}" }) { _, x -> SmallCard(x, null, on = x.id == engine.card?.id, menu = {}) { model.watch(x, inList = list) } }
  } else if (engine.more.isNotEmpty()) {
    item("more") { Heading("More from ${engine.card?.channelName.orEmpty()}") }
    items(engine.more, { "m${it.id}" }) { x -> SmallCard(x, engine.moreMine[x.id], own = true, menu = {}) { model.watch(x) } }
  }
}

@Composable
private fun NextList(engine: Engine) { val model = LocalModel.current; LazyColumn(Modifier.fillMaxSize()) { nextItems(engine, model) } }

@Composable
private fun ChapterStrip(engine: Engine) {
  val c = LocalColours.current
  val api = LocalModel.current.api
  val chapters = engine.timeline.chapters
  var here by remember { mutableIntStateOf(-1) }
  val row = rememberLazyListState()
  LaunchedEffect(chapters) { while (true) { here = chapters.indexOfLast { it.start <= engine.position }; delay(500) } }
  LaunchedEffect(here) { if (here >= 0 && !row.isScrollInProgress) row.animateScrollToItem((here - 1).coerceAtLeast(0)) }
  LazyRow(state = row, contentPadding = PaddingValues(horizontal = PAD - 6.dp, vertical = 6.dp)) {
    itemsIndexed(chapters) { i, ch ->
      Column(Modifier.width(148.dp).clip(RoundedCornerShape(12.dp)).background(if (i == here) c.chosen else Color.Transparent).clickable { engine.seek(ch.start) }.padding(6.dp), Arrangement.spacedBy(3.dp)) {
        AsyncImage(api.url("/thumb/${engine.card?.id}/at/${ch.start.toInt()}"), null, Modifier.fillMaxWidth().aspectRatio(16f / 9).clip(RoundedCornerShape(8.dp)).background(c.hover), contentScale = ContentScale.Crop)
        Text(clock(ch.start), color = c.accent, style = Type.number)
        Text(ch.title, style = Type.small, maxLines = 2, minLines = 2, overflow = TextOverflow.Ellipsis)
      }
    }
  }
}

/** Text with its links, and times that seek. */
@Composable
fun Rich(text: String, max: Double, modifier: Modifier = Modifier, lines: Int = Int.MAX_VALUE, seek: (Double) -> Unit) {
  val c = LocalColours.current
  val uri = LocalUriHandler.current
  val styled = remember(text, max, c) {
    val link = TextLinkStyles(SpanStyle(color = c.accent))
    buildAnnotatedString {
      for (p in pieces(text, max)) when (p) {
        is Piece.Plain -> append(p.text)
        is Piece.Link -> withLink(LinkAnnotation.Clickable(p.url, link) { runCatching { uri.openUri(p.url) } }) { append(p.url) }
        is Piece.Moment -> withLink(LinkAnnotation.Clickable(p.text, link) { seek(p.seconds) }) { append(p.text) }
      }
    }
  }
  Text(styled, modifier, maxLines = lines, overflow = TextOverflow.Ellipsis)
}

// ---------------------------------------------------------------- what opens under the picture

@Composable
private fun PanelView(engine: Engine, panel: Panel, close: () -> Unit) {
  val c = LocalColours.current
  Column(Modifier.fillMaxSize().background(c.panel)) {
    Row(Modifier.fillMaxWidth().padding(start = PAD, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
      Text(panel.says, Modifier.weight(1f), style = Type.heading)
      Press(Glyph.X, "Close", onClick = close)
    }
    Box(Modifier.fillMaxWidth().height(1.dp).background(c.line))
    val v = engine.video
    if (v == null) Box(Modifier.fillMaxWidth().padding(40.dp), Alignment.Center) { Spin() } else when (panel) {
      Panel.COMMENTS -> Comments(engine, v)
      Panel.TRANSCRIPT -> Transcript(engine, v)
      Panel.CHAT -> Chat(engine, v)
      Panel.ABOUT -> About(engine, v)
    }
  }
}

@Composable
private fun About(engine: Engine, v: Video) {
  val c = LocalColours.current
  LazyColumn(contentPadding = PaddingValues(PAD), verticalArrangement = Arrangement.spacedBy(14.dp)) {
    item { Text(v.title, style = Type.heading) }
    item {
      Row(Modifier.fillMaxWidth(), Arrangement.SpaceEvenly) {
        val prefs = LocalModel.current.prefs
        for ((n, says) in listOfNotNull(v.votes?.let { short(it.likes) to "Likes" }, v.votes?.takeIf { prefs.dislikes }?.let { short(it.dislikes) to "Dislikes" }, v.counts.views?.let { "%,d".format(it) to "Views" }, day(v.uploadDate) to "Uploaded")) {
          Column(horizontalAlignment = Alignment.CenterHorizontally) { Text(n, style = Type.strong, fontWeight = FontWeight.Bold); Text(says, color = c.soft, style = Type.small) }
        }
      }
    }
    item { androidx.compose.foundation.text.selection.SelectionContainer { Rich(v.description?.ifEmpty { null } ?: "No description.", v.duration ?: Double.MAX_VALUE, seek = engine::seek) } }
    if (v.tags.isNotEmpty()) item { Text(v.tags.joinToString("  ") { "#$it" }, color = c.soft, style = Type.small) }
  }
}

@Composable
private fun Comments(engine: Engine, v: Video) {
  val api = LocalModel.current.api
  val c = LocalColours.current
  var all by remember(v.id) { mutableStateOf<List<Comment>?>(null) }
  var problem by remember { mutableStateOf<String?>(null) }
  var newest by remember { mutableStateOf(false) }
  val opened = remember(v.id) { mutableStateMapOf<String, Boolean>() }
  LaunchedEffect(v.id) { try { all = api.get("/videos/${v.id}/comments") } catch (e: Refused) { problem = e.message } }
  val got = all
  if (got == null) return if (problem != null) Empty(Glyph.ALERT, problem.orEmpty()) else Box(Modifier.fillMaxWidth().padding(40.dp), Alignment.Center) { Spin() }
  // A reply may answer a reply: all of a thread stand under its first comment.
  val threads = remember(got) {
    val by = got.associateBy { it.id }
    fun root(x: Comment): String { var a = x; var n = 0; while (n++ < 50) a = by[a.parent ?: break] ?: break; return a.id }
    got.filter { it.parent != null }.groupBy(::root)
  }
  val tops = remember(got, newest) { got.filter { it.parent == null }.let { t -> if (newest) t.sortedByDescending { it.timestamp ?: 0 } else t } }
  LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
    item { Chips { Chip("Top", !newest) { newest = false }; Chip("Newest", newest) { newest = true } } }
    for (t in tops) {
      item(t.id, "comment") { CommentView(t, engine, v, 34.dp) }
      val replies = threads[t.id].orEmpty()
      if (replies.isNotEmpty()) {
        val open = opened[t.id] == true
        item("${t.id}+", "replies") { Text(if (open) "Hide replies" else count(replies.size, "reply").replace("replys", "replies"), Modifier.padding(start = 50.dp).clip(RoundedCornerShape(16.dp)).clickable { opened[t.id] = !open }.padding(horizontal = 12.dp, vertical = 8.dp), color = c.accent, style = Type.strong) }
        if (open) items(replies, { it.id }, { "comment" }) { Box(Modifier.padding(start = 44.dp)) { CommentView(it, engine, v, 26.dp) } }
      }
    }
  }
}

@Composable
private fun CommentView(x: Comment, engine: Engine, v: Video, size: Dp) {
  val c = LocalColours.current
  var whole by remember { mutableStateOf(false) }
  Row(Modifier.fillMaxWidth().clickable { whole = !whole }.padding(horizontal = PAD, vertical = 9.dp), Arrangement.spacedBy(12.dp)) {
    Avatar(null, x.author.orEmpty().removePrefix("@"), size)
    Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
      if (x.pinned) Row(verticalAlignment = Alignment.CenterVertically) { Icon(Glyph.PIN, 13.dp, c.soft); Text(" Pinned", color = c.soft, style = Type.small) }
      Row {
        Text(x.author.orEmpty(), if (x.byUploader) Modifier.clip(RoundedCornerShape(9.dp)).background(c.fill).padding(horizontal = 7.dp) else Modifier, color = if (x.byUploader) c.on else c.soft, style = Type.small, fontWeight = FontWeight.SemiBold, maxLines = 1)
        Text(x.timestamp?.let { "  ${ago(java.time.Instant.ofEpochSecond(it).toString())}" }.orEmpty(), color = c.soft, style = Type.small)
      }
      Rich(x.text, v.duration ?: Double.MAX_VALUE, lines = if (whole) Int.MAX_VALUE else 6, seek = engine::seek)
      Row(Modifier.padding(top = 2.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
        if ((x.likes ?: 0) > 0) { Icon(Glyph.THUMB_UP, 14.dp, c.soft); Text(short(x.likes!!), color = c.soft, style = Type.small) }
        if (x.hearted) Icon(Glyph.HEART, 14.dp, Color(0xFFE0525B), filled = true)
      }
    }
  }
}

@Composable
private fun Transcript(engine: Engine, v: Video) {
  val c = LocalColours.current
  val prefs = LocalModel.current.prefs
  val subs = orderTracks(engine.subtitles.filter { it.url != null }, prefs.captionLangs)
  var track by remember(v.id) { mutableStateOf(engine.track?.takeIf { it.url != null } ?: preferredTrack(subs, v.language, prefs.captionLangs)) }
  var cues by remember { mutableStateOf<List<Cue>?>(null) }
  var problem by remember { mutableStateOf<String?>(null) }
  var here by remember { mutableIntStateOf(-1) }
  val list = rememberLazyListState()
  LaunchedEffect(track) { cues = null; try { cues = track?.let { engine.cuesOf(it) }.orEmpty() } catch (e: Refused) { problem = e.message } }
  LaunchedEffect(cues) { while (true) { here = cueIndex(cues.orEmpty(), engine.position); delay(250) } }
  LaunchedEffect(here) { if (here >= 0 && !list.isScrollInProgress) list.animateScrollToItem((here - 2).coerceAtLeast(0)) }
  Column {
    if (subs.size > 1) Chips { subs.forEach { s -> Chip(trackName(s), s == track) { track = s } } }
    val got = cues
    if (got == null) { if (problem != null) Empty(Glyph.ALERT, problem.orEmpty()) else Box(Modifier.fillMaxWidth().padding(40.dp), Alignment.Center) { Spin() } }
    else LazyColumn(Modifier.fillMaxSize(), list, PaddingValues(bottom = 60.dp)) {
      itemsIndexed(got) { i, cue ->
        Row(Modifier.fillMaxWidth().background(if (i == here) c.chosen else Color.Transparent).clickable { engine.seek(cue.start) }.padding(horizontal = PAD, vertical = 9.dp), Arrangement.spacedBy(12.dp)) {
          Text(clock(cue.start), Modifier.width(52.dp), color = c.accent, style = Type.number)
          Text(cue.text.replace('\n', ' '), fontWeight = if (i == here) FontWeight.SemiBold else null)
        }
      }
    }
  }
}

@Composable
private fun Chat(engine: Engine, v: Video) {
  val api = LocalModel.current.api
  val c = LocalColours.current
  var all by remember(v.id) { mutableStateOf<List<ChatLine>?>(null) }
  var n by remember { mutableIntStateOf(0) }
  val list = rememberLazyListState()
  LaunchedEffect(v.id) { all = try { api.get("/videos/${v.id}/live_chat") } catch (_: Refused) { emptyList() } }
  LaunchedEffect(all) { while (true) { val now = engine.position * 1000; n = all.orEmpty().let { a -> a.binarySearch { if (it.at <= now) -1 else 1 }.let { -it - 1 } }; delay(400) } }
  LaunchedEffect(n) { if (n > 0 && !list.isScrollInProgress) list.scrollToItem(n - 1) }
  if (all == null) Box(Modifier.fillMaxWidth().padding(40.dp), Alignment.Center) { Spin() }
  else LazyColumn(Modifier.fillMaxSize(), list, PaddingValues(vertical = 8.dp)) {
    items(n) { i ->
      val x = all!![i]
      Text(buildAnnotatedString { withStyle(SpanStyle(c.soft, fontWeight = FontWeight.SemiBold)) { append(x.author.orEmpty()) }; x.paid?.let { withStyle(SpanStyle(c.accent, fontWeight = FontWeight.Bold)) { append("  $it") } }; append("  ${x.text}") }, Modifier.padding(horizontal = PAD, vertical = 4.dp))
    }
  }
}

@Composable
private fun SaveSheet(id: String, close: () -> Unit) {
  val model = LocalModel.current
  var all by remember { mutableStateOf<List<Playlist>?>(null) }
  var name by remember { mutableStateOf("") }
  LaunchedEffect(Unit) { all = try { model.api.get<List<Playlist>>("/playlists").filter { it.mine } } catch (_: Refused) { emptyList() } }
  fun quoted(s: String) = kotlinx.serialization.json.JsonPrimitive(s).toString()
  Sheet("Save to a playlist", close) {
    all?.forEach { p ->
      Line(p.title, Glyph.LIST, value = count(p.items, "video")) {
        close()
        model.attempt("Saved to ${p.title}") {
          val have = model.api.get<PlaylistFull>("/playlists/${Uri.encode(p.id)}").entries.map { it.id }
          if (id !in have) model.api.send("PUT", "/playlists/${Uri.encode(p.id)}/items", "{\"videos\":[${(have + id).joinToString(",", transform = ::quoted)}]}")
        }
      }
    }
    Row(Modifier.padding(horizontal = 20.dp, vertical = 10.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
      Box(Modifier.weight(1f)) { Field("", name, { name = it }, hint = "New playlist", action = androidx.compose.ui.text.input.ImeAction.Done) }
      Button("Create", primary = true, enabled = name.isNotBlank()) { close(); model.attempt("Saved to $name") { model.api.send("POST", "/playlists", "{\"title\":${quoted(name.trim())},\"videos\":[${quoted(id)}]}") } }
    }
  }
}

/** The player's settings: speed, captions, sound, loop, sleep. */
@Composable
fun PlayerMenu(engine: Engine, close: () -> Unit) {
  val prefs = LocalModel.current.prefs
  var page by remember { mutableStateOf("") }
  when (page) {
    "speed" -> Sheet("Speed", close) {
      for (x in Engine.SPEEDS) Line(speedName(x), on = prefs.speed == x) { engine.speed(x); close() }
    }
    "captions" -> Sheet("Captions", close) {
      Line("Off", on = engine.track == null) { engine.captions(null); close() }
      for (s in orderTracks(engine.subtitles, prefs.captionLangs)) Line(trackName(s), on = engine.track == s) { engine.captions(s); close() }
    }
    "size" -> Pick("Caption size", CaptionSize.entries, prefs.captionSize, { it.says }, close) { prefs.captionSize = it }
    "back" -> Pick("Caption background", CaptionBack.entries, prefs.captionBack, { it.says }, close) { prefs.captionBack = it }
    "sound" -> Sheet("Audio track", close) { for (s in engine.sounds) Line(s.name, on = s.chosen) { s.choose(); close() } }
    "sleep" -> Sheet("Sleep timer", close) {
      Line("Off", on = engine.sleep == null) { engine.sleepIn(null); close() }
      for (m in listOf(10, 20, 30, 45, 60)) Line("$m minutes") { engine.sleepIn(m); engine.say("Stops in $m minutes"); close() }
      Line("At the end of this video", on = engine.sleep == -1L) { engine.sleepIn(-1); close() }
    }
    else -> Sheet(null, close) {
      Line("Speed", Glyph.SPEED, speedName(prefs.speed)) { page = "speed" }
      val subs = engine.subtitles
      Line("Captions", Glyph.CAPTIONS, if (subs.isEmpty()) "None" else engine.track?.let(::trackName) ?: "Off", enabled = subs.isNotEmpty()) { page = "captions" }
      if (subs.isNotEmpty()) {
        Line("Caption size", Glyph.TEXT, prefs.captionSize.says) { page = "size" }
        Line("Caption background", Glyph.LOOK, prefs.captionBack.says) { page = "back" }
      }
      if (engine.sounds.size > 1) Line("Audio track", Glyph.USER, engine.sounds.find { it.chosen }?.name) { page = "sound" }
      if (engine.picture || engine.listening) Line("Listen only", Glyph.HEADPHONES, if (engine.listening) "On" else "Off") { engine.listen(!engine.listening); close() }
      Line("Loop", Glyph.REFRESH, if (prefs.loop) "On" else "Off") { prefs.loop = !prefs.loop; close() }
      Line("Play the next video", Glyph.NEXT, if (prefs.autoplay) "On" else "Off") { prefs.autoplay = !prefs.autoplay; close() }
      Line("Sleep timer", Glyph.CLOCK, if (engine.sleep == null) "Off" else "On") { page = "sleep" }
    }
  }
}
