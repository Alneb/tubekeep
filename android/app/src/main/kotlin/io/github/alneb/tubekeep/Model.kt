package io.github.alneb.tubekeep

import android.app.Activity
import android.app.Application
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.Toast
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import coil3.ImageLoader
import coil3.PlatformContext
import coil3.SingletonImageLoader
import coil3.network.okhttp.OkHttpNetworkFetcherFactory
import io.github.alneb.tubekeep.player.Engine
import io.github.alneb.tubekeep.ui.Page
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.serialization.encodeToString

class TubekeepApp : Application(), SingletonImageLoader.Factory {
  override fun onCreate() {
    super.onCreate()
    model = Model(this)
  }

  override fun newImageLoader(context: PlatformContext): ImageLoader =
    ImageLoader.Builder(context).components { add(OkHttpNetworkFetcherFactory(callFactory = { model.api.http })) }.build()

  companion object {
    lateinit var model: Model
      private set
  }
}

/** Everything the screens share. */
class Model(app: Application) {
  val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
  val prefs = Prefs(app)
  val api = Api(Pass(prefs.cookies) { prefs.cookies = it }).apply { address = prefs.address }
  val kept = Kept(app, api, prefs)
  val updates = Updates(app)
  val engine by lazy { Engine(app, api, prefs, kept, scope) }

  /** Who is signed in; `null` shows the sign-in. */
  var me by mutableStateOf<Me?>(null)
  var ready by mutableStateOf(false)
  /** There is a login, but the server doesn't answer. */
  var away by mutableStateOf<String?>(null)
  /** Looking at what is on the phone, without the server. */
  var offline by mutableStateOf(false)
  var notice by mutableStateOf<String?>(null)
  /** The sheet that takes a link. */
  var adding by mutableStateOf(false)

  /** The pages one came through; the last is the one shown. */
  val pages = mutableStateListOf<Page>(Page.Home())
  /** The video's page is open, not only its strip. */
  var watching by mutableStateOf(false)

  init {
    api.signedOut = { scope.launch { me = null } }
    enter()
    scope.launch { updates.look() }
  }

  fun enter() {
    away = null
    if (api.address == null) { ready = true; return }
    ready = false
    scope.launch {
      try { val who = api.get<Me>("/me"); known(who) } catch (e: Refused) { if (e.status != 401) away = e.message }
      ready = true
    }
  }

  private fun known(who: Me) {
    me = who
    prefs.who = who.name
    offline = false
    away = null
    kept.ask()
    scope.launch { kept.tell() }
  }

  /** Only what is on this phone. */
  fun stay() {
    offline = true
    root(Page.OnPhone())
  }

  /** The pictures of what is on the phone are there too. */
  fun picture(card: Card, wide: Boolean): Any = kept.thumb(card.id) ?: (api.url(card.thumb) + if (wide) "?w=640" else "?w=320")

  fun signedIn(who: Me) {
    prefs.address = api.address
    known(who)
    root(Page.Home())
  }

  fun signOut() {
    engine.close()
    watching = false
    scope.launch {
      runCatching { api.send("POST", "/logout") }
      api.pass.clear()
      // Else the login's web page would let one in again without a question.
      android.webkit.CookieManager.getInstance().removeAllCookies(null)
      me = null
    }
  }

  fun go(page: Page) { watching = false; pages += page }

  fun root(page: Page) {
    watching = false
    pages.clear()
    if (page !is Page.Home) pages += Page.Home()
    pages += page
  }

  fun back(): Boolean = (pages.size > 1).also { if (it) pages.removeAt(pages.lastIndex) }

  fun watch(card: Card, from: Double? = null, inList: PlaylistFull? = null) {
    watching = true
    engine.open(card, from, inList)
  }

  /** A request of a button: what goes wrong is said, never lost. */
  fun attempt(done: String? = null, what: suspend () -> Unit) {
    scope.launch {
      try { what(); done?.let { notice = it } } catch (e: Refused) { notice = e.message }
    }
  }

  /** Puts links or ids in the queue and starts the download; what to tell the person. */
  suspend fun download(targets: List<String>, later: Boolean = false): String {
    val r = api.post<Queued>("/queue", "{\"targets\":${JSON.encodeToString(targets)},\"later\":$later}")
    return when {
      r.queued.isNotEmpty() -> if (r.queued.size == 1) "Downloading to tubekeep" else "Downloading ${r.queued.size} videos to tubekeep"
      r.skipped.isNotEmpty() -> "Not added: ${r.skipped.first().reason}"
      else -> "Nothing to add"
    }
  }

  fun subscribe(channel: String, on: Boolean, then: () -> Unit) = attempt {
    if (on) api.send("POST", "/subscriptions", "{\"target\":${JSON.encodeToString(channel)}}") else api.send("DELETE", "/subscriptions/${Uri.encode(channel)}")
    then()
  }
}

/** "Share" in YouTube: the link goes to the server, a word says so, and YouTube stays in front. */
class ShareActivity : Activity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    val model = TubekeepApp.model
    val app = applicationContext
    val links = linksIn(intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString().orEmpty())
    fun say(text: String) = Toast.makeText(app, text, Toast.LENGTH_LONG).show()
    when {
      links.isEmpty() -> say("There is no YouTube link in that")
      model.prefs.address == null -> {
        say("Sign in to tubekeep first")
        startActivity(Intent(this, MainActivity::class.java))
      }
      else -> model.scope.launch {
        say(try { model.download(links) } catch (e: Refused) { if (e.status == 401) "Open tubekeep and sign in again" else e.message.orEmpty() })
      }
    }
    finish()
  }
}
