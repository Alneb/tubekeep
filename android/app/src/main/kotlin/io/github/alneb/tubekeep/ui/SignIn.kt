package io.github.alneb.tubekeep.ui

import android.annotation.SuppressLint
import android.app.Activity
import android.webkit.CookieManager
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewFeature
import io.github.alneb.authelia.Authelia
import io.github.alneb.authelia.AutheliaTrouble
import io.github.alneb.authelia.Next
import io.github.alneb.authelia.SecurityKeys
import io.github.alneb.authelia.Ways
import io.github.alneb.tubekeep.Me
import io.github.alneb.tubekeep.Mode
import io.github.alneb.tubekeep.Model
import io.github.alneb.tubekeep.Refused
import io.github.alneb.tubekeep.Stage
import io.github.alneb.tubekeep.addressOf
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonPrimitive

private enum class Step { SERVER, OWN, GATE, SECOND, WEB }

/** The way in: the server's address, then its own login or the Authelia in front of it. */
private class Entry(val model: Model, val activity: Activity?) {
  var step by mutableStateOf(Step.SERVER)
  var address by mutableStateOf(model.prefs.address.orEmpty())
  var name by mutableStateOf("")
  var password by mutableStateOf("")
  var code by mutableStateOf("")
  var busy by mutableStateOf(false)
  var wrong by mutableStateOf<String?>(null)
  var gate by mutableStateOf<Authelia?>(null)
  var ways by mutableStateOf<Ways?>(null)
  /** A passkey can stand in for name and password here. */
  var passkeys by mutableStateOf(false)
  /** The key is waited for. */
  var touch by mutableStateOf(false)

  /** A key was the last thing asked for, not the password. */
  private var keyed = false

  private fun go(what: suspend () -> Unit) {
    if (busy) return
    busy = true
    keyed = false
    wrong = null
    model.scope.launch {
      try { what() } catch (e: Refused) { wrong = e.message } catch (e: AutheliaTrouble) { wrong = said(e) }
      busy = false
    }
  }

  private fun said(e: AutheliaTrouble) = when (e) {
    is AutheliaTrouble.Refused -> if (step == Step.SECOND || keyed) "That wasn’t accepted." else "Wrong name or password."
    is AutheliaTrouble.TooMany -> "Too many tries. Wait ${e.seconds?.let { "${(it + 59) / 60} min" } ?: "a little"}."
    is AutheliaTrouble.Unreachable -> "${gate?.host ?: "The login"} doesn’t answer."
    is AutheliaTrouble.NeedsPage -> "Your password must be changed first, on the web page."
    is AutheliaTrouble.NoKeys -> "No app on this phone could ask for your key. Try the web page."
    is AutheliaTrouble.Unexpected -> "This app doesn’t understand ${gate?.host ?: "the login"}."
  }

  fun find() = go {
    val at = addressOf(address)
    if (at == null) { wrong = "That isn’t an address."; return@go }
    address = at
    // Another server never sees the last one's login.
    if (at != model.prefs.address) model.api.pass.clear()
    model.api.address = at
    try {
      when (model.api.get<Mode>("/auth").mode) {
        "login" -> step = Step.OWN
        else -> done()
      }
    } catch (e: Refused) {
      if (e.status != 401) throw e
      gate = Authelia.inFrontOf("$at/")
      if (gate == null) wrong = "Another login stands in front of this server. The app knows tubekeep’s own, porter and Authelia." else {
        step = Step.GATE
        passkeys = SecurityKeys.here && try { gate?.passkeyOptions() != null } catch (_: AutheliaTrouble) { false }
      }
    }
  }

  private suspend fun done() = model.signedIn(model.api.get<Me>("/me"))

  fun own() = go {
    model.signedIn(model.api.post<Me>("/login", "{\"name\":${JsonPrimitive(name.trim())},\"password\":${JsonPrimitive(password)}}"))
  }

  private suspend fun through(login: Authelia) {
    val cookie = login.cookie()
    if (cookie == null) { wrong = "This login isn’t for your server’s address."; return }
    model.api.pass.add(cookie)
    // Behind the gate the server may still have a login of its own.
    if (model.api.get<Mode>("/auth").mode == "login") { password = ""; step = Step.OWN } else done()
  }

  fun gate() = go { gate?.let { after(it, it.password(name.trim(), password, true)) } }

  /** In place of name and password. */
  fun passkey() = go {
    val login = gate ?: return@go
    val answer = login.passkeyOptions()?.let { touched(login, it) } ?: return@go
    after(login, login.passkey(answer, true))
  }

  private suspend fun after(login: Authelia, next: Next) {
    if (next == Next.DONE) return through(login)
    val can = login.ways()
    ways = can
    step = Step.SECOND
    if (can.key && SecurityKeys.here && (can.prefersKey || !can.code)) byKey(login)
  }

  private suspend fun byKey(login: Authelia) {
    val answer = touched(login, login.keyOptions()) ?: return
    if (login.key(answer) == Next.DONE) through(login)
  }

  /** `null`: the person said no. */
  private suspend fun touched(login: Authelia, options: String): String? {
    keyed = true
    touch = true
    return try { SecurityKeys.ask(activity ?: return null, login, options) } finally { touch = false }
  }

  /** The login's own page brought one back to the server: what it left in the app's browser opens the way. */
  fun fromPage() {
    val at = model.api.address ?: return
    val cookies = CookieManager.getInstance().getCookie(at) ?: return
    go {
      model.api.pass.add(cookies)
      try {
        if (model.api.get<Mode>("/auth").mode == "login") step = Step.OWN else done()
      } catch (e: Refused) {
        // Still the login itself, waiting to be filled in.
        if (e.status != 401) throw e
      }
    }
  }

  fun key() = go { gate?.let { byKey(it) } }
  fun code() = go { gate?.let { if (it.code(code) == Next.DONE) through(it) } }

  fun back() { wrong = null; code = ""; step = if (step == Step.SECOND || step == Step.WEB) Step.GATE else Step.SERVER }
}

@Composable
fun SignIn() {
  val model = LocalModel.current
  val activity = LocalActivity.current
  val e = remember { Entry(model, activity) }
  val c = LocalColours.current
  BackHandler(e.step != Step.SERVER) { if (!e.busy) e.back() }
  if (e.step == Step.WEB) return LoginPage(e)
  Column(Modifier.fillMaxSize().background(c.panel).safeDrawingPadding().verticalScroll(rememberScrollState()), horizontalAlignment = Alignment.CenterHorizontally) {
    Row(Modifier.fillMaxWidth().height(56.dp)) { if (e.step != Step.SERVER) Press(Glyph.BACK, "Back", enabled = !e.busy, onClick = e::back) }
    Column(Modifier.widthIn(max = 420.dp).padding(horizontal = 26.dp, vertical = 30.dp), Arrangement.spacedBy(16.dp), Alignment.CenterHorizontally) {
      Mark(48.dp)
      Text(if (e.step == Step.SECOND) "One more step" else if (e.step == Step.SERVER) "tubekeep" else "Sign in", style = Type.title)
      Text(when (e.step) { Step.SERVER -> "Your own YouTube library."; Step.OWN -> e.address.substringAfter("://"); else -> e.gate?.host.orEmpty() }, Modifier.padding(bottom = 10.dp), color = c.soft, textAlign = TextAlign.Center)
      when (e.step) {
        Step.SERVER -> {
          Field("Your server", e.address, { e.address = it }, hint = "tube.example.com", kind = KeyboardType.Uri, action = ImeAction.Go, done = e::find)
          Go("Continue", e, e.address.isNotBlank(), e::find)
        }
        Step.OWN, Step.GATE -> {
          val go = if (e.step == Step.OWN) e::own else e::gate
          Field("Name", e.name, { e.name = it }, kind = KeyboardType.Ascii)
          Field("Password", e.password, { e.password = it }, action = ImeAction.Done, secret = true, done = go)
          Go("Sign in", e, e.name.isNotBlank() && e.password.isNotEmpty(), go)
          if (e.step == Step.GATE && e.passkeys) Button("Use a passkey", Modifier.fillMaxWidth(), enabled = !e.busy, onClick = e::passkey)
        }
        Step.WEB -> {}
        Step.SECOND -> {
          if (e.ways?.key == true && SecurityKeys.here) Go("Use your security key", e, true, e::key)
          if (e.ways?.code == true) {
            Field("One-time code", e.code, { e.code = it }, hint = "123456", kind = KeyboardType.Number, action = ImeAction.Done, done = e::code)
            Go("Send the code", e, e.code.isNotBlank(), e::code)
          }
          if (e.ways?.code != true && !(e.ways?.key == true && SecurityKeys.here)) Text("Your second step only works on the web page.", color = c.soft)
        }
      }
      if (e.step == Step.GATE || e.step == Step.SECOND) Button("Use the web page", enabled = !e.busy) { e.wrong = null; e.step = Step.WEB }
      if (e.step == Step.SERVER && model.kept.all.values.any { it.stage == Stage.HERE }) Button("Videos on this phone", glyph = Glyph.DOWNLOAD) { model.stay() }
      e.wrong?.let { Text(it, color = Color(0xFFE0525B), textAlign = TextAlign.Center) }
    }
  }
}

@Composable
private fun Go(text: String, e: Entry, on: Boolean, go: () -> Unit) = Button(if (e.touch) "Touch your key" else if (e.busy) "One moment…" else text, Modifier.fillMaxWidth(), primary = true, enabled = on && !e.busy, onClick = go)

/** The login's own page, for what the app's screens can't do. It closes by itself once the server answers. */
@SuppressLint("SetJavaScriptEnabled") // Login pages are made of it, and nothing of this app is within its reach.
@Composable
private fun LoginPage(e: Entry) {
  val at = e.model.api.address ?: return
  Column(Modifier.fillMaxSize().background(LocalColours.current.panel).safeDrawingPadding()) {
    Head("Sign in", e::back)
    e.wrong?.let { Text(it, Modifier.padding(horizontal = PAD, vertical = 6.dp), color = Color(0xFFE0525B)) }
    AndroidView(
      { context ->
        WebView(context).apply {
          settings.javaScriptEnabled = true
          settings.domStorageEnabled = true
          // Keys as in a browser: they are asked for in the page's own address.
          if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_AUTHENTICATION)) {
            WebSettingsCompat.setWebAuthenticationSupport(settings, WebSettingsCompat.WEB_AUTHENTICATION_SUPPORT_FOR_BROWSER)
          }
          webViewClient = object : WebViewClient() {
            override fun onPageFinished(view: WebView, url: String) { if (url == at || url.startsWith("$at/")) e.fromPage() }
          }
          loadUrl("$at/")
        }
      },
      Modifier.fillMaxSize(), onRelease = WebView::destroy,
    )
  }
}
