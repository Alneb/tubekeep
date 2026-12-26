package io.github.alneb.tubekeep.ui

import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import io.github.alneb.tubekeep.*
import io.github.alneb.tubekeep.player.Act
import io.github.alneb.tubekeep.player.Category
import io.github.alneb.tubekeep.player.Engine
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** A place in the app. It keeps what it loaded, so the way back finds it as it was. */
sealed class Page {
  class Home : Page() {
    private var kept: Pair<String, Feed>? = null
    fun feed(sort: String): Feed = kept?.takeIf { it.first == sort }?.second ?: Feed("/videos?sort=$sort").also { kept = sort to it }
    var going by mutableStateOf<List<Card>>(emptyList())
    var mine by mutableStateOf<Map<String, Mine>>(emptyMap())
  }
  class Library : Page() { val choice = Choice("") }
  class Gone : Page() { val feed = Feed("/videos?gone=true") }
  class Channels : Page() { var all by mutableStateOf<List<io.github.alneb.tubekeep.Channel>?>(null) }
  class Channel(val id: String, val name: String) : Page() {
    val choice = Choice("&channel=${Uri.encode(id)}")
    var about by mutableStateOf<io.github.alneb.tubekeep.Channel?>(null)
    var subscribed by mutableStateOf<Boolean?>(null)
  }
  class Search : Page() {
    var typed by mutableStateOf("")
    var asked by mutableStateOf("")
    var found by mutableStateOf<Found?>(null)
    var feed by mutableStateOf<Feed?>(null)
  }
  class Later : Page() { val feed = Feed("/later") }
  class History : Page() { val feed = Feed("/history") }
  class Playlists : Page() { var all by mutableStateOf<List<io.github.alneb.tubekeep.Playlist>?>(null) }
  class Playlist(val id: String, val title: String) : Page() { var full by mutableStateOf<PlaylistFull?>(null) }
  class Queue : Page()
  class OnPhone : Page()
  class Settings : Page()
}

/** The kind, order and state a list of videos is narrowed to. */
class Choice(private val more: String) {
  var kind by mutableStateOf("")
  var sort by mutableStateOf("newest")
  var watched by mutableStateOf("")
  private var kept: Pair<String, Feed>? = null
  val feed: Feed get() {
    val path = "/videos?sort=$sort$more" + (if (kind.isEmpty()) "" else "&kind=$kind") + if (watched.isEmpty()) "" else "&watched=$watched"
    return kept?.takeIf { it.first == path }?.second ?: Feed(path).also { kept = path to it }
  }
}

val SORTS = listOf("newest" to "Newest", "added" to "Recently archived", "oldest" to "Oldest", "title" to "By title", "longest" to "Longest", "shortest" to "Shortest")

@Composable
fun Shown(page: Page) = when (page) {
  is Page.Home -> HomePage(page)
  is Page.Library -> Narrowed("Library", null, page.choice, false)
  is Page.Gone -> Listed("Gone from YouTube", page.feed, "Everything you keep is still on YouTube.")
  is Page.Channels -> ChannelsPage(page)
  is Page.Channel -> ChannelPage(page)
  is Page.Search -> SearchPage(page)
  is Page.Later -> Listed("Watch later", page.feed, "Nothing saved for later.")
  is Page.History -> Listed("History", page.feed, "Nothing watched yet.")
  is Page.Playlists -> PlaylistsPage(page)
  is Page.Playlist -> PlaylistPage(page)
  is Page.Queue -> QueuePage()
  is Page.OnPhone -> OnPhonePage()
  is Page.Settings -> SettingsPage()
}

@Composable
private fun back(): () -> Unit { val model = LocalModel.current; return { model.back() } }

@Composable
private fun HomePage(page: Page.Home) {
  val model = LocalModel.current
  val prefs = model.prefs
  val feed = page.feed(prefs.homeSort)
  var menu by remember { mutableStateOf(false) }
  suspend fun going() {
    try {
      val all = model.api.get<List<Card>>("/continue")
      page.mine = if (all.isEmpty()) emptyMap() else model.api.get("/mine?ids=${all.take(200).joinToString(",") { it.id }}")
      page.going = all
    } catch (_: Refused) { /* the feed below says it */ }
  }
  LaunchedEffect(model.engine.changes) { going() }
  Column {
    Row(Modifier.fillMaxWidth().height(56.dp).padding(start = PAD, end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
      Mark(24.dp)
      Text("tubekeep", Modifier.padding(start = 10.dp).weight(1f), style = Type.heading, fontSize = Type.title.fontSize * .8f)
      Press(Glyph.SEARCH, "Search") { model.go(Page.Search()) }
      Box(Modifier.size(48.dp).clip(CircleShape).clickable { menu = true }, Alignment.Center) { Avatar(null, model.me?.name.orEmpty(), 30.dp) }
    }
    val keep = { v: Card, m: Mine? -> !(prefs.hideWatched && m?.watchedAt != null) }
    Videos(feed, "The library is empty. Share a video from YouTube to tubekeep, or use Add.", big = true, keep = keep, refreshed = ::going, top = {
      whole("sorts") { Chips { SORTS.take(4).forEach { (id, says) -> Chip(says, prefs.homeSort == id) { prefs.homeSort = id } } } }
      if (page.going.isNotEmpty()) whole("going") {
        Column {
          Heading("Continue watching") { Text("History", Modifier.clip(RoundedCornerShape(8.dp)).clickable { model.go(Page.History()) }.padding(10.dp), color = LocalColours.current.accent, style = Type.strong) }
          LazyRow(contentPadding = PaddingValues(horizontal = PAD), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            items(page.going, { it.id }) { v ->
              Column(Modifier.width(230.dp).clip(RoundedCornerShape(12.dp)).clickable { model.watch(v) }.padding(bottom = 6.dp), Arrangement.spacedBy(7.dp)) {
                Thumb(v, page.mine[v.id], Modifier.fillMaxWidth())
                Column {
                  Text(v.title, style = Type.strong, maxLines = 1, overflow = TextOverflow.Ellipsis)
                  Text(v.channelName, color = LocalColours.current.soft, style = Type.small, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
              }
            }
          }
          Heading("Videos", Modifier.padding(top = 4.dp))
        }
      }
    })
  }
  if (menu) PlacesMenu { menu = false }
}

/** Every place that has no tab. */
@Composable
private fun PlacesMenu(close: () -> Unit) {
  val model = LocalModel.current
  fun to(page: Page): () -> Unit = { close(); model.go(page) }
  Sheet(model.me?.name, close) {
    Line("On this phone", Glyph.DOWNLOAD, onClick = to(Page.OnPhone()))
    Line("Watch later", Glyph.CLOCK, onClick = to(Page.Later()))
    Line("History", Glyph.HISTORY, onClick = to(Page.History()))
    Line("Playlists", Glyph.LIST, onClick = to(Page.Playlists()))
    Line("Gone from YouTube", Glyph.GONE, onClick = to(Page.Gone()))
    Line("Settings", Glyph.SETTINGS, onClick = to(Page.Settings()))
  }
}

@Composable
private fun Listed(title: String, feed: Feed, empty: String) = Column {
  Head(title, back()) { feed.total?.let { Text(count(it, "video"), Modifier.padding(end = 12.dp), color = LocalColours.current.soft, style = Type.small) } }
  Videos(feed, empty)
}

/** Videos with the choices over them: the library, or one channel's. */
@Composable
private fun Narrowed(title: String, back: (() -> Unit)?, choice: Choice, own: Boolean, head: @Composable () -> Unit = {}) {
  val model = LocalModel.current
  var sorts by remember { mutableStateOf(false) }
  Column {
    Head(title, back) {
      Press(Glyph.SORT_LINES, "Sort: ${SORTS.first { it.first == choice.sort }.second}") { sorts = true }
      if (back == null) Press(Glyph.SEARCH, "Search") { model.go(Page.Search()) }
    }
    val feed = choice.feed
    Videos(feed, "No video fits these choices.", own = own, top = {
      whole("head") {
        Column {
          head()
          Chips {
            for ((id, says) in listOf("" to "All", "video" to "Videos", "live" to "Live")) {
              Chip(if (choice.kind == id && feed.total != null) "$says  ${"%,d".format(feed.total)}" else says, choice.kind == id) { choice.kind = id }
            }
            for ((id, says) in listOf("false" to "Unwatched", "true" to "Watched")) Chip(says, choice.watched == id) { choice.watched = if (choice.watched == id) "" else id }
          }
        }
      }
    })
  }
  if (sorts) Sheet("Sort", { sorts = false }) { for ((id, says) in SORTS) Line(says, on = choice.sort == id) { sorts = false; choice.sort = id } }
}

@Composable
private fun ChannelsPage(page: Page.Channels) {
  val model = LocalModel.current
  var typed by remember { mutableStateOf("") }
  var problem by remember { mutableStateOf<String?>(null) }
  LaunchedEffect(page) {
    if (page.all != null) return@LaunchedEffect
    try {
      val all = mutableListOf<Channel>()
      var n = 1
      while (true) {
        val r = model.api.get<Channels>("/channels?page=${n++}&size=200")
        all += r.items
        if (r.items.isEmpty() || all.size >= r.total) break
      }
      page.all = all
    } catch (e: Refused) { problem = e.message }
  }
  Column {
    Head("Channels") { Press(Glyph.SEARCH, "Search") { model.go(Page.Search()) } }
    val all = page.all
    when {
      problem != null -> Empty(Glyph.ALERT, problem.orEmpty())
      all == null -> Box(Modifier.fillMaxSize(), Alignment.Center) { Spin() }
      else -> LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 20.dp)) {
        if (all.size > 12) item { Box(Modifier.padding(horizontal = PAD, vertical = 8.dp)) { Field("", typed, { typed = it }, hint = "Find a channel", action = ImeAction.Done) } }
        items(all.filter { it.name.contains(typed.trim(), true) }, { it.id }) { ChannelLine(it) }
      }
    }
  }
}

@Composable
private fun ChannelLine(c: Channel) {
  val model = LocalModel.current
  Row(Modifier.fillMaxWidth().clickable { model.go(Page.Channel(c.id, c.name)) }.padding(horizontal = PAD, vertical = 9.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
    Avatar(c.id, c.name, 48.dp)
    Column(Modifier.weight(1f)) {
      Text(c.name, style = Type.strong, maxLines = 1, overflow = TextOverflow.Ellipsis)
      Text(listOfNotNull(count(c.videos, "video"), c.latest?.let { "latest ${ago(it)}" }).joinToString(" · "), color = LocalColours.current.soft, style = Type.small, maxLines = 1)
    }
  }
}

@kotlinx.serialization.Serializable private data class Sub(val id: String, val active: Boolean = true)
@kotlinx.serialization.Serializable private data class Subs(val subscriptions: List<Sub> = emptyList())

@Composable
private fun ChannelPage(page: Page.Channel) {
  val model = LocalModel.current
  LaunchedEffect(page) {
    if (page.about == null) runCatching { page.about = model.api.get<Channel>("/channels/${Uri.encode(page.id)}") }
    if (page.subscribed == null && !page.id.startsWith("ownc-")) runCatching { page.subscribed = model.api.get<Subs>("/subscriptions").subscriptions.any { it.id == page.id && it.active } }
  }
  Narrowed("", back(), page.choice, true) {
    Column {
      AsyncImage(model.api.url("/channel-art/${page.id}/banner"), null, Modifier.fillMaxWidth().padding(horizontal = PAD).aspectRatio(6.2f).clip(RoundedCornerShape(14.dp)).background(LocalColours.current.hover), contentScale = ContentScale.Crop)
      Row(Modifier.fillMaxWidth().padding(horizontal = PAD, vertical = 14.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
        Avatar(page.id, page.name, 68.dp)
        Column(Modifier.weight(1f)) {
          Text(page.about?.name ?: page.name, style = Type.title, fontSize = Type.title.fontSize * .85f, maxLines = 2, overflow = TextOverflow.Ellipsis)
          Text(listOfNotNull(page.about?.handle, page.about?.let { count(it.videos, "video") }).joinToString(" · "), color = LocalColours.current.soft, style = Type.small)
        }
      }
      page.subscribed?.let { on ->
        if (model.me?.admin == true) Box(Modifier.padding(horizontal = PAD).padding(bottom = 8.dp)) {
          var sure by remember { mutableStateOf(false) }
          Button(if (on) "Subscribed" else "Subscribe", Modifier.fillMaxWidth(), if (on) Glyph.CHECK else null, primary = !on) { if (on) sure = true else model.subscribe(page.id, true) { page.subscribed = true } }
          if (sure) Sheet("Unsubscribe from ${page.name}?", { sure = false }) {
            Text("Its downloaded videos stay.", Modifier.padding(horizontal = 20.dp, vertical = 4.dp), color = LocalColours.current.soft)
            Line("Unsubscribe", Glyph.X, danger = true) { sure = false; model.subscribe(page.id, false) { page.subscribed = false } }
          }
        }
      }
    }
  }
}

@Composable
private fun SearchPage(page: Page.Search) {
  val model = LocalModel.current
  val focus = remember { FocusRequester() }
  val focused = LocalFocusManager.current
  var hints by remember { mutableStateOf(Suggested()) }
  fun ask(q: String) {
    val text = q.trim()
    if (text.isEmpty()) return
    focused.clearFocus()
    page.typed = text
    page.asked = text
    page.found = null
    model.prefs.searches = (listOf(text) + model.prefs.searches.split('\n').filter { it.isNotEmpty() && it != text }).take(12).joinToString("\n")
    page.feed = Feed("/search?q=${Uri.encode(text)}") { api, path -> api.get<Found>(path).also { if (page.found == null) page.found = it }.videos ?: Paged() }
  }
  LaunchedEffect(Unit) { if (page.asked.isEmpty()) focus.requestFocus() }
  LaunchedEffect(page.typed) {
    val q = page.typed.trim()
    if (q.length < 2 || q == page.asked) { hints = Suggested(); return@LaunchedEffect }
    delay(200)
    try { hints = model.api.get("/suggest?q=${Uri.encode(q)}") } catch (_: Refused) { hints = Suggested() }
  }
  Column {
    Row(Modifier.fillMaxWidth().padding(start = 4.dp, end = PAD, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
      Press(Glyph.BACK, "Back", onClick = back())
      Box(Modifier.weight(1f)) {
        Field("", page.typed, { page.typed = it }, Modifier.focusRequester(focus), "Titles, channels, or full: words said", action = ImeAction.Search) { ask(page.typed) }
        if (page.typed.isNotEmpty()) Press(Glyph.X, "Clear", Modifier.align(Alignment.CenterEnd), 46.dp, 18.dp) { page.typed = ""; page.asked = ""; page.feed = null; focus.requestFocus() }
      }
    }
    val feed = page.feed
    if (feed != null && page.typed.trim() == page.asked) {
      val found = page.found
      Videos(feed, "Nothing matches. Every word must be found: try fewer of them.", top = {
        found?.channels?.items?.takeIf { it.isNotEmpty() }?.let { all -> whole("channels") { Column { all.take(5).forEach { ChannelLine(it) } } } }
        found?.transcripts?.items?.takeIf { it.isNotEmpty() }?.let { all ->
          whole("said") {
            Column {
              Heading("In what is said")
              all.forEach { s ->
                Row(Modifier.fillMaxWidth().clickable { model.watch(s.video, s.start) }.padding(horizontal = PAD, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
                  Text(clock(s.start), color = LocalColours.current.accent, style = Type.number)
                  Column { Text(s.text); Text(s.video.title, color = LocalColours.current.soft, style = Type.small, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                }
              }
            }
          }
        }
      })
    } else Column(Modifier.verticalScroll(rememberScrollState())) {
      if (page.typed.isBlank()) model.prefs.searches.split('\n').filter { it.isNotEmpty() }.forEach { Line(it, Glyph.HISTORY) { ask(it) } }
      hints.channels.forEach { Line(it.name, Glyph.CHANNELS) { model.go(Page.Channel(it.id, it.name)) } }
      hints.videos.forEach { Line(it.name, Glyph.PLAY) { focused.clearFocus(); model.watch(Card(it.id, it.name, thumb = "/thumb/${it.id}")) } }
    }
  }
}

@Composable
private fun PlaylistsPage(page: Page.Playlists) {
  val model = LocalModel.current
  var problem by remember { mutableStateOf<String?>(null) }
  LaunchedEffect(page) { try { page.all = model.api.get("/playlists") } catch (e: Refused) { problem = e.message } }
  Column {
    Head("Playlists", back())
    val all = page.all
    when {
      problem != null && all == null -> Empty(Glyph.ALERT, problem.orEmpty())
      all == null -> Box(Modifier.fillMaxSize(), Alignment.Center) { Spin() }
      all.isEmpty() -> Empty(Glyph.LIST, "No playlists yet.")
      else -> LazyColumn(contentPadding = PaddingValues(bottom = 20.dp)) {
        items(all, { it.id }) { p ->
          Row(Modifier.fillMaxWidth().clickable { model.go(Page.Playlist(p.id, p.title)) }.padding(horizontal = PAD, vertical = 8.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            AsyncImage(p.thumb?.let { model.api.url(it) }, null, Modifier.width(120.dp).aspectRatio(16f / 9).clip(RoundedCornerShape(10.dp)).background(LocalColours.current.hover), contentScale = ContentScale.Crop)
            Column {
              Text(p.title, style = Type.strong, maxLines = 2, overflow = TextOverflow.Ellipsis)
              Text("${if (p.mine) "Yours" else p.channelName ?: "YouTube"} · ${count(p.held, "video")}", color = LocalColours.current.soft, style = Type.small)
            }
          }
        }
      }
    }
  }
}

@Composable
private fun PlaylistPage(page: Page.Playlist) {
  val model = LocalModel.current
  var problem by remember { mutableStateOf<String?>(null) }
  LaunchedEffect(page) { try { page.full = model.api.get("/playlists/${Uri.encode(page.id)}") } catch (e: Refused) { problem = e.message } }
  Column {
    Head(page.title, back())
    val full = page.full
    if (full == null) { if (problem != null) Empty(Glyph.ALERT, problem.orEmpty()) else Box(Modifier.fillMaxSize(), Alignment.Center) { Spin() } } else {
      val held = full.entries.mapNotNull { it.card }
      LazyColumn(contentPadding = PaddingValues(bottom = 20.dp)) {
        if (held.isNotEmpty()) item { Row(Modifier.padding(horizontal = PAD, vertical = 8.dp)) { Button("Play all", Modifier.weight(1f), Glyph.MARK, primary = true) { model.watch(held.first(), inList = full) }; Spacer(Modifier.width(10.dp)); Button("Download", Modifier.weight(1f), Glyph.DOWNLOAD) { model.kept.keep(held); model.notice = "Saving to this phone" } } }
        itemsIndexed(held, { i, v -> "$i${v.id}" }) { _, v -> SmallCard(v, null, on = v.id == model.engine.card?.id, menu = {}) { model.watch(v, inList = full) } }
      }
    }
  }
}

private fun size(bytes: Long): String = if (bytes >= 1_000_000_000) "%.1f GB".format(bytes / 1e9) else "${bytes / 1_000_000} MB"

/** What is kept here, with or without the server. */
@Composable
private fun OnPhonePage() {
  val model = LocalModel.current
  val kept = model.kept
  val c = LocalColours.current
  var menu by remember { mutableStateOf<Card?>(null) }
  Column {
    Head("On this phone", back()) { Text(size(kept.bytes), Modifier.padding(end = 12.dp), color = c.soft, style = Type.small) }
    if (model.offline) Row(Modifier.padding(horizontal = PAD, vertical = 6.dp).fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.hover).padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
      Text("Without your server", Modifier.weight(1f), color = c.soft)
      Button("Connect", glyph = Glyph.REFRESH) { model.offline = false; model.enter() }
    }
    val all = kept.all.values.sortedWith(compareBy({ it.stage == Stage.HERE }, { it.card.channelName }, { it.card.title }))
    if (all.isEmpty()) Empty(Glyph.DOWNLOAD, "Nothing yet. Press Download under a video to watch it without a network.")
    else LazyColumn(contentPadding = PaddingValues(bottom = 20.dp)) {
      items(all, { it.card.id }) { k ->
        Column {
          SmallCard(k.card, null, menu = { menu = k.card }) { if (k.stage == Stage.HERE || !model.offline) model.watch(k.card) }
          if (k.stage != Stage.HERE) Row(Modifier.padding(horizontal = PAD).padding(bottom = 8.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
            Text(when (k.stage) { Stage.COMES -> "${(k.part * 100).toInt()} % of ${size(k.all)}"; Stage.FAILED -> k.why ?: "Not saved"; else -> k.why ?: if (model.prefs.wifiOnly) "Waiting for Wi-Fi" else "Waiting" }, Modifier.weight(1f), color = c.soft, style = Type.small)
            if (k.stage == Stage.FAILED) Button("Try again") { kept.keep(listOf(k.card)) }
          }
        }
      }
    }
  }
  menu?.let { v -> Sheet(v.title, { menu = null }) { KeepLine(v) { menu = null } } }
}

/** What downloads now and what waits; asked again every few seconds while it is open. */
@Composable
private fun QueuePage() {
  val model = LocalModel.current
  val c = LocalColours.current
  var all by remember { mutableStateOf<List<Waiting>?>(null) }
  var status by remember { mutableStateOf(Status()) }
  var problem by remember { mutableStateOf<String?>(null) }
  LaunchedEffect(Unit) {
    while (true) {
      try { all = model.api.get("/queue"); status = model.api.get("/tasks"); problem = null } catch (e: Refused) { problem = e.message }
      delay(if (status.running) 1_500 else 5_000)
    }
  }
  Column {
    Head("Queue") { Press(Glyph.PLUS, "Add") { model.adding = true } }
    LazyColumn(contentPadding = PaddingValues(bottom = 20.dp)) {
      status.current?.takeIf { status.running }?.let { now ->
        item {
          Column(Modifier.padding(horizontal = PAD, vertical = 8.dp).fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.card).padding(16.dp), Arrangement.spacedBy(8.dp)) {
            Text(now.title ?: now.id.orEmpty(), style = Type.strong, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Text(listOfNotNull(now.stage?.replace('_', ' ')?.replaceFirstChar { it.uppercase() }, now.fraction?.let { "${(it * 100).toInt()} %" }).joinToString(" · "), color = c.soft, style = Type.small)
            Box(Modifier.fillMaxWidth().height(5.dp).clip(CircleShape).background(c.line)) { Box(Modifier.fillMaxHeight().fillMaxWidth(now.fraction?.coerceIn(0f, 1f) ?: 0f).background(c.fill)) }
          }
        }
      }
      val waits = all
      when {
        waits == null -> item { if (problem != null) Empty(Glyph.ALERT, problem.orEmpty()) else Box(Modifier.fillMaxWidth().padding(40.dp), Alignment.Center) { Spin() } }
        waits.isEmpty() -> item { Empty(Glyph.DOWNLOAD, "Nothing waits. Share a video from YouTube to tubekeep, and it downloads.") }
        else -> items(waits.filter { it.id != status.current?.id || !status.running }, { it.id }) { q ->
          Row(Modifier.fillMaxWidth().padding(start = PAD, end = 6.dp, top = 9.dp, bottom = 9.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
              Text(q.title?.ifEmpty { null } ?: q.id, style = Type.strong, maxLines = 2, overflow = TextOverflow.Ellipsis)
              Text(listOfNotNull(q.channelName?.ifEmpty { null }, q.state.replaceFirstChar { it.uppercase() }).joinToString(" · "), color = c.soft, style = Type.small)
              q.error?.let { Text(it, color = c.soft, style = Type.small, maxLines = 2, overflow = TextOverflow.Ellipsis) }
            }
            if (model.me?.admin == true) Press(if (q.state == "failed" || q.state == "ignored") Glyph.REFRESH else Glyph.DOWNLOAD, "Download now", size = 44.dp, icon = 20.dp, tint = c.soft) {
              model.attempt("First in line") { model.api.send("POST", "/queue/${q.id}/${if (q.state == "failed" || q.state == "ignored") "retry" else "now"}") }
            }
          }
        }
      }
    }
  }
}

@Composable
private fun SettingsPage() {
  val model = LocalModel.current
  val p = model.prefs
  val c = LocalColours.current
  var open by remember { mutableStateOf<String?>(null) }
  var category by remember { mutableStateOf<Category?>(null) }
  LazyColumn(contentPadding = PaddingValues(bottom = 30.dp), state = rememberLazyListState()) {
    item { Head("Settings", back()) }
    item { Heading("Look") }
    item { Line("Colours", value = p.palette.says) { open = "palette" } }
    item { Line("Light or dark", value = p.hours.says) { open = "hours" } }
    item { Heading("Home") }
    item { Toggle("Hide watched videos", null, p.hideWatched) { p.hideWatched = it } }
    item { Heading("Player") }
    item { Toggle("Swipe for brightness and volume", "In full screen: left side brightness, right side volume", p.swipes) { p.swipes = it } }
    item { Line("Double tap skips", value = "${p.step} seconds") { open = "step" } }
    item { Line("Speed while held", value = speedName(p.holdSpeed)) { open = "hold" } }
    item { Toggle("Play the next video", "From the playlist or the channel", p.autoplay) { p.autoplay = it } }
    item { Toggle("Play in the background", "The sound goes on when you leave the app or lock the phone", p.background) { p.background = it } }
    item { Toggle("Small window", "The picture stays over other apps", p.pip) { p.pip = it } }
    item { Toggle("Show dislikes", null, p.dislikes) { p.dislikes = it } }
    item { Heading("Captions") }
    item { Toggle("Show captions", "When a video has them in your languages", p.captionsOn) { p.captionsOn = it } }
    item { Line("Size", value = p.captionSize.says) { open = "size" } }
    item { Line("Background", value = p.captionBack.says) { open = "back" } }
    item { Heading("SponsorBlock") }
    items(Category.entries.filter { it != Category.HIGHLIGHT }) { k ->
      Row(Modifier.fillMaxWidth().clickable { category = k }.heightIn(min = 50.dp).padding(horizontal = 20.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
        Box(Modifier.size(12.dp).clip(RoundedCornerShape(3.dp)).background(androidx.compose.ui.graphics.Color(k.colour)))
        Text(k.says, Modifier.weight(1f))
        Text(p.act(k.id).says, color = if (p.act(k.id) == Act.SHOW) c.soft else c.accent, style = Type.strong)
      }
    }
    item { Heading("This phone") }
    item { Toggle("Save videos on Wi-Fi only", null, p.wifiOnly) { p.wifiOnly = it; model.kept.ask() } }
    item { Line("Videos on this phone", value = size(model.kept.bytes)) { model.go(Page.OnPhone()) } }
    item {
      Column(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(3.dp)) {
        for ((says, mime) in listOf("AV1" to "video/av01", "VP9" to "video/x-vnd.on2.vp9", "H.264" to "video/avc", "H.265" to "video/hevc")) {
          Text("$says: played ${remember { Engine.ability(mime) }}".replace("played not", "not"), color = c.soft)
        }
      }
    }
    item { Heading("Account") }
    item { Line("${model.me?.name}", Glyph.USER, under = model.api.address) {} }
    item { Line("Sign out", Glyph.LOGOUT, danger = true) { model.signOut() } }
    model.updates.version?.let { v ->
      item { Line(model.updates.here?.let { "Getting $v: $it %" } ?: "Update to $v", Glyph.DOWNLOAD, on = true) { model.scope.launch { model.updates.get(v)?.let { model.notice = it } } } }
    }
    item { Text("tubekeep ${BuildConfig.VERSION_NAME}", Modifier.padding(20.dp), color = c.soft, style = Type.small) }
  }
  val close = { open = null }
  when (open) {
    "palette" -> Sheet("Colours", close) {
      for (x in Palette.entries) Row(Modifier.fillMaxWidth().clickable { p.palette = x }.background(if (p.palette == x) c.hover else androidx.compose.ui.graphics.Color.Transparent).padding(horizontal = 20.dp, vertical = 10.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
        val s = if (dark(p)) x.night else x.day
        Row(Modifier.clip(RoundedCornerShape(8.dp))) { for (k in listOf(s.wall, s.panel, s.fill)) Box(Modifier.size(20.dp, 28.dp).background(k)) }
        Text(x.says, Modifier.weight(1f), style = Type.strong)
        if (p.palette == x) Icon(Glyph.CHECK, 20.dp, c.accent)
      }
    }
    "hours" -> Pick("Light or dark", Hours.entries, p.hours, { it.says }, close) { p.hours = it }
    "step" -> Pick("Double tap skips", listOf(5, 10, 15, 20, 30), p.step, { "$it seconds" }, close) { p.step = it }
    "hold" -> Pick("Speed while held", listOf(1.5f, 2f, 2.5f, 3f), p.holdSpeed, ::speedName, close) { p.holdSpeed = it }
    "size" -> Pick("Caption size", CaptionSize.entries, p.captionSize, { it.says }, close) { p.captionSize = it }
    "back" -> Pick("Caption background", CaptionBack.entries, p.captionBack, { it.says }, close) { p.captionBack = it }
  }
  category?.let { k -> Pick(k.says, Act.entries, p.act(k.id), { it.says }, { category = null }) { p.act(k, it) } }
}

@Composable
fun <T> Pick(title: String, all: List<T>, now: T, says: (T) -> String, close: () -> Unit, choose: (T) -> Unit) =
  Sheet(title, close) { for (x in all) Line(says(x), on = x == now) { choose(x); close() } }
