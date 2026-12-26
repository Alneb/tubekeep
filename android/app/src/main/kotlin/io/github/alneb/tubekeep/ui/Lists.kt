package io.github.alneb.tubekeep.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.grid.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import io.github.alneb.tubekeep.*
import kotlinx.coroutines.CancellationException

/** Videos that load more as one scrolls. Kept by its page, so the way back finds it as it was. */
class Feed(private val path: String, private val pick: (suspend (Api, String) -> Paged)? = null) {
  val grid = LazyGridState()
  val items = mutableStateListOf<Card>()
  val mine = mutableStateMapOf<String, Mine>()
  var total by mutableStateOf<Int?>(null); private set
  var problem by mutableStateOf<String?>(null); private set
  var busy by mutableStateOf(false); private set
  private var page = 0
  val done: Boolean get() = total != null && (page * SIZE >= (total ?: 0))

  private fun address(n: Int) = "$path${if ('?' in path) '&' else '?'}page=$n&size=$SIZE"

  suspend fun more(api: Api, fresh: Boolean = false) {
    if (busy || (!fresh && done)) return
    busy = true
    problem = null
    try {
      val n = if (fresh) 1 else page + 1
      val r = pick?.invoke(api, address(n)) ?: api.get<Paged>(address(n))
      val progress = progress(api, r.items)
      if (fresh) { items.clear(); mine.clear() }
      val have = items.mapTo(HashSet()) { it.id }
      items += r.items.filter { have.add(it.id) }
      mine += progress
      total = r.total
      page = n
    } catch (e: Refused) {
      problem = e.message
    } finally {
      busy = false
    }
  }

  /** What was watched meanwhile. */
  suspend fun again(api: Api) {
    for (some in items.toList().take(400).chunked(200)) mine += progress(api, some)
  }

  private suspend fun progress(api: Api, some: List<Card>): Map<String, Mine> =
    if (some.isEmpty()) emptyMap() else try { api.get("/mine?ids=${some.joinToString(",") { it.id }}") } catch (_: Refused) { emptyMap() }

  companion object { const val SIZE = 48 }
}

/** The thumbnail with its length, how far one is, and what is special about it. */
@Composable
fun Thumb(v: Card, mine: Mine?, modifier: Modifier = Modifier, round: Int = 12, wide: Boolean = true) {
  val c = LocalColours.current
  Box(modifier.aspectRatio(16f / 9).clip(RoundedCornerShape(round.dp)).background(c.hover)) {
    AsyncImage(LocalModel.current.picture(v, wide), null, Modifier.fillMaxSize().alpha(if (mine?.watchedAt != null) .55f else 1f), contentScale = ContentScale.Crop)
    val sign = if (v.gone) "Gone from YouTube" else if (mine?.watchedAt != null) "Watched" else if (v.audio) "Audio" else null
    sign?.let {
      Text(it, Modifier.padding(6.dp).clip(RoundedCornerShape(5.dp)).background(if (v.gone) Color(0xFFFFD166) else Color.Black.copy(alpha = .8f)).padding(horizontal = 6.dp, vertical = 1.dp), if (v.gone) Color(0xFF352300) else Color.White, style = Type.number, fontWeight = FontWeight.SemiBold)
    }
    v.duration?.let { Text(clock(it), Modifier.align(Alignment.BottomEnd).padding(6.dp).clip(RoundedCornerShape(5.dp)).background(Color.Black.copy(alpha = .8f)).padding(horizontal = 5.dp, vertical = 1.dp), Color.White, style = Type.number) }
    val length = v.duration ?: 0.0
    if (mine != null && mine.watchedAt == null && mine.position > 0 && length > 0) {
      Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(4.dp).background(Color.White.copy(alpha = .4f))) {
        Box(Modifier.fillMaxHeight().fillMaxWidth((mine.position / length).toFloat().coerceIn(.02f, 1f)).background(c.fill))
      }
    }
  }
}

fun facts(v: Card): String = listOf(v.channelName, ago(v.uploadDate)).filter { it.isNotEmpty() }.joinToString(" · ")

/** One big card after another, as in YouTube's feed. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun BigCard(v: Card, mine: Mine?, modifier: Modifier = Modifier, menu: () -> Unit, open: () -> Unit) {
  val model = LocalModel.current
  val c = LocalColours.current
  Column(modifier.combinedClickable(onLongClick = menu, onClick = open).padding(horizontal = PAD, vertical = 9.dp), Arrangement.spacedBy(10.dp)) {
    Thumb(v, mine, Modifier.fillMaxWidth())
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
      Box(Modifier.combinedClickable { model.go(Page.Channel(v.channelId, v.channelName)) }) { Avatar(v.channelId, v.channelName, 36.dp) }
      Column(Modifier.weight(1f)) {
        Text(v.title, style = Type.card, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Text(facts(v), Modifier.padding(top = 2.dp), color = c.soft, style = Type.small, maxLines = 1, overflow = TextOverflow.Ellipsis)
      }
      Press(Glyph.MORE, "More about ${v.title}", Modifier.offset(x = 10.dp, y = (-6).dp), 36.dp, 19.dp, c.soft, onClick = menu)
    }
  }
}

/** A line of a list: the picture at the left. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun SmallCard(v: Card, mine: Mine?, modifier: Modifier = Modifier, own: Boolean = false, on: Boolean = false, menu: () -> Unit, open: () -> Unit) {
  val c = LocalColours.current
  Row(
    modifier.background(if (on) c.chosen else Color.Transparent).combinedClickable(onLongClick = menu, onClick = open).padding(start = PAD, end = 4.dp, top = 7.dp, bottom = 7.dp),
    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
  ) {
    Thumb(v, mine, Modifier.width(142.dp), 10, wide = false)
    Column(Modifier.weight(1f)) {
      Text(v.title, style = Type.strong, maxLines = 2, overflow = TextOverflow.Ellipsis)
      Text(if (own) ago(v.uploadDate) else facts(v), Modifier.padding(top = 3.dp), color = c.soft, style = Type.small, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
    Press(Glyph.MORE, "More about ${v.title}", size = 38.dp, icon = 19.dp, tint = c.soft, onClick = menu)
  }
}

/** Watch later, watched, its channel: what one can do with a video in a list. */
@Composable
fun VideoMenu(v: Card, mine: Mine?, changed: (Mine) -> Unit, close: () -> Unit) {
  val model = LocalModel.current
  val seen = mine?.watchedAt != null
  Sheet(v.title, close) {
    Line("Save to Watch later", Glyph.CLOCK) { close(); model.attempt("Saved to Watch later") { model.api.send("PUT", "/videos/${v.id}/later", "{\"later\":true}") } }
    Line("Take off Watch later", Glyph.X) { close(); model.attempt("Taken off Watch later") { model.api.send("PUT", "/videos/${v.id}/later", "{\"later\":false}") } }
    Line(if (seen) "Mark as not watched" else "Mark as watched", Glyph.CHECK) {
      close()
      model.attempt { model.api.send("PUT", "/videos/${v.id}/watched", "{\"watched\":${!seen}}"); changed(Mine(0.0, if (seen) null else "now")) }
    }
    KeepLine(v, close)
    Line("Go to ${v.channelName}", Glyph.CHANNELS) { close(); model.go(Page.Channel(v.channelId, v.channelName)) }
  }
}

/** Onto this phone, or off it. */
@Composable
fun KeepLine(v: Card, close: () -> Unit) {
  val model = LocalModel.current
  if (v.id in model.kept.all) Line("Remove from this phone", Glyph.TRASH) { close(); model.kept.drop(v.id) }
  else if (v.media != null) Line("Save to this phone", Glyph.DOWNLOAD) { close(); model.kept.keep(listOf(v)); model.notice = "Saving to this phone" }
}

/** A feed as big cards or as lines, with whatever the page puts on top; pulled down, it asks again. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Videos(feed: Feed, empty: String, big: Boolean = false, own: Boolean = false, keep: (Card, Mine?) -> Boolean = { _, _ -> true }, refreshed: suspend () -> Unit = {}, top: LazyGridScope.() -> Unit = {}) {
  val model = LocalModel.current
  var menu by remember { mutableStateOf<Card?>(null) }
  var pulled by remember { mutableIntStateOf(0) }
  var pulling by remember { mutableStateOf(false) }
  LaunchedEffect(feed) { if (feed.items.isEmpty()) feed.more(model.api, true) }
  LaunchedEffect(feed, model.engine.changes) { if (feed.items.isNotEmpty()) feed.again(model.api) }
  LaunchedEffect(pulled) {
    if (pulled == 0) return@LaunchedEffect
    pulling = true
    try { feed.more(model.api, true); refreshed() } catch (e: CancellationException) { throw e } finally { pulling = false }
  }
  val near by remember(feed) { derivedStateOf { (feed.grid.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) >= feed.grid.layoutInfo.totalItemsCount - 12 } }
  LaunchedEffect(feed, near, feed.items.size) { if (near && feed.items.isNotEmpty() && feed.problem == null) feed.more(model.api) }
  val shown by remember(feed) { derivedStateOf { feed.items.filter { keep(it, feed.mine[it.id]) } } }
  PullToRefreshBox(pulling, { pulled++ }, Modifier.fillMaxSize()) {
    LazyVerticalGrid(GridCells.Adaptive(if (big) 300.dp else 340.dp), Modifier.fillMaxSize(), feed.grid, PaddingValues(bottom = 20.dp)) {
      top()
      items(shown, { it.id }, contentType = { "video" }) { v ->
        if (big) BigCard(v, feed.mine[v.id], Modifier.animateItem(), { menu = v }) { model.watch(v) }
        else SmallCard(v, feed.mine[v.id], Modifier.animateItem(), own, menu = { menu = v }) { model.watch(v) }
      }
      whole("end") {
        when {
          feed.problem != null -> { val again = rememberAgain(feed); Empty(Glyph.ALERT, feed.problem.orEmpty(), again) }
          feed.busy && !pulling -> Box(Modifier.fillMaxWidth().padding(28.dp), Alignment.Center) { Spin() }
          feed.total != null && shown.isEmpty() && feed.done -> Empty(Glyph.FILM, empty)
        }
      }
    }
  }
  menu?.let { v -> VideoMenu(v, feed.mine[v.id], { feed.mine[v.id] = it }) { menu = null } }
}

@Composable
private fun rememberAgain(feed: Feed): () -> Unit {
  val model = LocalModel.current
  return { model.attempt { feed.more(model.api, feed.items.isEmpty()) } }
}

/** One item over the grid's whole width. */
fun LazyGridScope.whole(key: String, content: @Composable () -> Unit) = item(key, { GridItemSpan(maxLineSpan) }, key) { content() }
