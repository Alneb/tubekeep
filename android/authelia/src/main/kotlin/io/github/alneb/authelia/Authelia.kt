package io.github.alneb.authelia

import java.io.IOException
import java.net.URI
import java.net.URISyntaxException
import java.net.URLDecoder
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONException
import org.json.JSONObject

/** What a step left to do. */
public enum class Next {
  /** Nothing: [Authelia.cookie] opens the way. */
  DONE,

  /** One more proof, of a kind [Authelia.ways] knows. */
  SECOND_FACTOR,
}

/** The second proofs this person can give here. */
public class Ways(
  /** A security key or passkey: [Authelia.keyOptions], then [Authelia.key]. */
  public val key: Boolean,
  /** A one-time code: [Authelia.code]. */
  public val code: Boolean,
  /** The password, after a passkey that didn't count for both: [Authelia.secondPassword]. */
  public val password: Boolean,
  /** The person's own choice in Authelia is the key. */
  public val prefersKey: Boolean,
)

/**
 * One login at an Authelia, by the API its own web page uses.
 *
 * @property address Authelia's address, without a slash after it: `https://auth.example.com`.
 * @property target the address behind it that the person wants to reach.
 *
 * Its steps go one after another, never two at once. Every one throws [AutheliaTrouble]. An instance holds the login's
 * cookies in memory only, and no password.
 */
public class Authelia(address: String, public val target: String) {
  public val address: String = address.trimEnd('/')
  private val at = uri(this.address) ?: throw IllegalArgumentException("not an address: $address")
  private val goal = uri(target) ?: throw IllegalArgumentException("not an address: $target")
  private val cookies = Cookies(at.host)

  init {
    require(at.scheme == "https" || goal.scheme == "http") { "a password never goes to $address in the clear for $target" }
  }

  /** Authelia's own name for a person: its host, to show before a password is typed. */
  public val host: String get() = at.host

  /** Name and password. `remember`: for as long as Authelia lets a login stay, instead of until it is idle. */
  public suspend fun password(user: String, password: String, remember: Boolean): Next =
    step("firstfactor", JSONObject().put("username", user).put("password", password).put("keepMeLoggedIn", remember).put("requestMethod", "GET"))

  /** The question for a passkey in place of name and password; `null` where Authelia doesn't offer that. */
  public suspend fun passkeyOptions(): String? = try {
    options("firstfactor/passkey")
  } catch (_: AutheliaTrouble.Refused) {
    null
  } catch (_: AutheliaTrouble.Unexpected) {
    null
  }

  /** What the passkey said to [passkeyOptions]. */
  public suspend fun passkey(answer: String, remember: Boolean): Next =
    step("firstfactor/passkey", said(answer).put("keepMeLoggedIn", remember).put("requestMethod", "GET"))

  /** What can be the second proof, after a first step that asks for one. */
  public suspend fun ways(): Ways {
    val state = state()
    // As the web page: this also makes the best way the person has their preferred one, where they have chosen none.
    val person = ask("POST", "user/info", JSONObject()) ?: throw AutheliaTrouble.Unexpected("nothing about the person")
    val offered = ask("GET", "configuration")?.optJSONArray("available_methods")
    fun offers(way: String) = offered != null && (0 until offered.length()).any { offered.optString(it) == way }
    return Ways(
      key = person.optBoolean("has_webauthn") && offers("webauthn"),
      code = person.optBoolean("has_totp") && offers("totp"),
      password = !state.optBoolean("factor_knowledge", true),
      prefersKey = person.optString("method") == "webauthn",
    )
  }

  /** The question for a security key, as [SecurityKeys.ask] takes it. */
  public suspend fun keyOptions(): String = options("secondfactor/webauthn")

  /** What the key said to [keyOptions]. */
  public suspend fun key(answer: String): Next = step("secondfactor/webauthn", said(answer))

  /** The code of an authenticator app. */
  public suspend fun code(code: String): Next = step("secondfactor/totp", JSONObject().put("token", code.filterNot { it.isWhitespace() }))

  /** The password as the second proof. */
  public suspend fun secondPassword(password: String): Next = step("secondfactor/password", JSONObject().put("password", password))

  /** For the `Cookie` header of every request to `url`, the target unless said: `name=value`. `null` when the login isn't
   *  for that address. Whoever holds it is signed in: keep it as a password is kept, and send it nowhere else. */
  public fun cookie(url: String = target): String? {
    val to = uri(url) ?: return null
    return if (to.scheme == "https" || at.scheme == "http") cookies.header(to.host, but = CSRF) else null
  }

  /** Ends the login. */
  public suspend fun signOut() {
    state() // brings what a sign-out must show
    ask("POST", "logout", JSONObject())
  }

  internal suspend fun state(): JSONObject =
    ask("GET", "state")?.takeIf { it.has("authentication_level") } ?: throw AutheliaTrouble.Unexpected("no state at $address")

  private fun said(answer: String): JSONObject = try {
    JSONObject().put("response", JSONObject(answer))
  } catch (_: JSONException) {
    throw AutheliaTrouble.NoKeys("the key's answer can't be read")
  }

  private suspend fun step(path: String, body: JSONObject): Next {
    val data = ask("POST", path, body.put("targetURL", target))
    // Authelia names the target only once this login opens it.
    if (!data?.optString("redirect").isNullOrEmpty()) return Next.DONE
    val state = state()
    if (state.optBoolean("password_change_required")) throw AutheliaTrouble.NeedsPage("the password must be changed first")
    if (state.optInt("authentication_level") >= 2) throw AutheliaTrouble.Unexpected("signed in, but not for $target")
    return Next.SECOND_FACTOR
  }

  private suspend fun options(path: String): String {
    val key = ask("GET", path)?.optJSONObject("publicKey") ?: throw AutheliaTrouble.Unexpected("no question for a key")
    // A browser's own check: a site asks for its own keys, never for another's.
    val whose = key.optString("rpId")
    if (whose.isNotEmpty() && ('.' !in whose || !under(at.host, whose))) throw AutheliaTrouble.Unexpected("${at.host} asks for the keys of $whose")
    return key.toString()
  }

  /** The `data` of an answer. */
  private suspend fun ask(method: String, path: String, body: JSONObject? = null): JSONObject? = withContext(Dispatchers.IO) {
    val headers = buildMap {
      put("Accept", "application/json")
      cookies.header(at.host)?.let { put("Cookie", it) }
      cookies.value(CSRF)?.let { put("X-CSRF-Token", it) }
    }
    val answer = try {
      send(method, "$address/api/$path", headers, body?.toString())
    } catch (e: IOException) {
      throw AutheliaTrouble.Unreachable(e)
    }
    answer.cookies.forEach(cookies::take)
    if (answer.status == 429) throw AutheliaTrouble.TooMany(answer.retry)
    val read = try {
      JSONObject(answer.body)
    } catch (_: JSONException) {
      null
    }
    when {
      answer.status in 200..299 && read?.optString("status") == "OK" -> read.optJSONObject("data")
      read?.optString("status") == "KO" -> throw AutheliaTrouble.Refused(read.optString("message").ifEmpty { "refused" })
      answer.status == 401 || answer.status == 403 -> throw AutheliaTrouble.Refused("refused (${answer.status})")
      else -> throw AutheliaTrouble.Unexpected("/api/$path: ${answer.status}")
    }
  }

  public companion object {
    private const val CSRF = "_csrf"
    private const val HOPS = 4

    /** The Authelia in front of `target`, which it finds as a browser does: by where it is sent. `null` when nothing stands
     *  there, or something else does. */
    public suspend fun inFrontOf(target: String): Authelia? {
      var url = target
      repeat(HOPS) {
        val from = uri(url) ?: return null
        val answer = try {
          // Some gates send only a browser to the login, and anything else a bare 401.
          withContext(Dispatchers.IO) { send("GET", url, mapOf("Accept" to "text/html", "Sec-Fetch-Mode" to "navigate"), read = false) }
        } catch (e: IOException) {
          throw AutheliaTrouble.Unreachable(e)
        }
        val to = answer.location?.takeIf { answer.status in 300..399 }?.let { uri(from, it) } ?: return null
        if (back(to) == null) {
          url = to.toString()
          return@repeat
        }
        if (to.scheme != "https" && from.scheme != "http") return null
        val found = Authelia(URI(to.scheme, null, to.host, to.port, to.path.orEmpty().trimEnd('/'), null, null).toString(), url)
        return try {
          found.state()
          found
        } catch (e: AutheliaTrouble) {
          if (e is AutheliaTrouble.Unreachable) throw e else null
        }
      }
      return null
    }

    /** Where Authelia sends a browser afterwards: only its redirect has one. */
    private fun back(to: URI): String? = to.rawQuery?.split('&')?.firstOrNull { it.startsWith("rd=") }?.let { URLDecoder.decode(it.removePrefix("rd="), "UTF-8") }

    private fun uri(text: String): URI? = web { URI(text) }

    private fun uri(from: URI, text: String): URI? = web { from.resolve(text) }

    private fun web(read: () -> URI): URI? = try {
      read().takeIf { (it.scheme == "https" || it.scheme == "http") && it.host != null }
    } catch (_: URISyntaxException) {
      null
    } catch (_: IllegalArgumentException) {
      null
    }
  }
}
