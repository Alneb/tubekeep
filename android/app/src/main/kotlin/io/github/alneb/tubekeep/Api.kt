package io.github.alneb.tubekeep

import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import okhttp3.Call
import okhttp3.Callback
import okhttp3.Response
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.Cookie
import okhttp3.CookieJar
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

// ---- what the server answers (docs/API.md); what this app doesn't read is left out

@Serializable
data class Card(
  val id: String,
  val title: String,
  @SerialName("channel_id") val channelId: String = "",
  @SerialName("channel_name") val channelName: String = "",
  @SerialName("upload_date") val uploadDate: String? = null,
  @SerialName("duration_s") val duration: Double? = null,
  val kind: String = "video",
  val availability: String = "unknown",
  @SerialName("media_url") val media: String? = null,
  val audio: Boolean = false,
  @SerialName("thumb_url") val thumb: String = "",
  val height: Int? = null,
  val vcodec: String? = null,
) {
  val gone: Boolean get() = availability in GONE
}

private val GONE = setOf("private", "deleted", "members_only")

@Serializable data class Paged(val items: List<Card> = emptyList(), val total: Int = 0)

@Serializable data class Mine(@SerialName("position_s") val position: Double = 0.0, @SerialName("watched_at") val watchedAt: String? = null)

@Serializable data class Subtitle(val lang: String, val auto: Boolean = false, val url: String? = null)

@Serializable
data class Segment(
  @SerialName("uuid") val uuid: String = "",
  val category: String = "",
  @SerialName("start_s") val start: Double = 0.0,
  @SerialName("end_s") val end: Double = 0.0,
)

@Serializable data class Sponsors(val segments: List<Segment> = emptyList())

@Serializable data class Votes(val likes: Long = 0, val dislikes: Long = 0)

@Serializable data class Counts(val views: Long? = null, val likes: Long? = null, val comments: Long? = null)

@Serializable
data class Video(
  val id: String,
  val title: String,
  @SerialName("channel_id") val channelId: String = "",
  @SerialName("channel_name") val channelName: String = "",
  @SerialName("upload_date") val uploadDate: String? = null,
  @SerialName("duration_s") val duration: Double? = null,
  val availability: String = "unknown",
  @SerialName("media_url") val media: String? = null,
  val audio: Boolean = false,
  @SerialName("thumb_url") val thumb: String = "",
  val description: String? = null,
  val tags: List<String> = emptyList(),
  val language: String? = null,
  val subtitles: List<Subtitle> = emptyList(),
  @SerialName("has_comments") val hasComments: Boolean = false,
  @SerialName("has_live_chat") val hasChat: Boolean = false,
  @SerialName("added_at") val addedAt: String? = null,
  val me: Mine = Mine(),
  val later: Boolean = false,
  val sponsorblock: Sponsors? = null,
  val votes: Votes? = null,
  val counts: Counts = Counts(),
)

@Serializable data class Chapter(@SerialName("start_s") val start: Double, @SerialName("end_s") val end: Double = 0.0, val title: String = "")

@Serializable data class Heat(@SerialName("start_s") val start: Double, @SerialName("end_s") val end: Double, val value: Float)

@Serializable data class Timeline(val chapters: List<Chapter> = emptyList(), val heatmap: List<Heat> = emptyList())

@Serializable
data class Comment(
  val id: String,
  val parent: String? = null,
  val author: String? = null,
  val text: String = "",
  val likes: Long? = null,
  val timestamp: Long? = null,
  val pinned: Boolean = false,
  val hearted: Boolean = false,
  @SerialName("by_uploader") val byUploader: Boolean = false,
)

@Serializable data class ChatLine(@SerialName("at_ms") val at: Long, val author: String? = null, val text: String = "", val paid: String? = null)

@Serializable data class Channel(val id: String, val name: String, val handle: String? = null, val videos: Int = 0, val latest: String? = null)

@Serializable data class Channels(val items: List<Channel> = emptyList(), val total: Int = 0)

@Serializable data class Me(val name: String, val admin: Boolean = false)

@Serializable data class Named(val id: String, val name: String)

@Serializable data class Suggested(val channels: List<Named> = emptyList(), val videos: List<Named> = emptyList())

@Serializable data class Said(val video: Card, @SerialName("start_s") val start: Double = 0.0, val text: String = "")

@Serializable data class SaidPage(val items: List<Said> = emptyList(), val total: Int = 0)

@Serializable data class Found(val channels: Channels? = null, val videos: Paged? = null, val transcripts: SaidPage? = null, val notes: List<String> = emptyList())

@Serializable
data class Playlist(
  val id: String, val title: String, val mine: Boolean = false, val items: Int = 0, val held: Int = 0,
  @SerialName("channel_name") val channelName: String? = null, @SerialName("thumb_url") val thumb: String? = null,
)

@Serializable data class Entry(val id: String, val title: String? = null, val card: Card? = null)

@Serializable data class PlaylistFull(val id: String, val title: String, val mine: Boolean = false, val entries: List<Entry> = emptyList())

@Serializable data class Skipped(val target: String, val reason: String)

@Serializable data class Queued(val queued: List<String> = emptyList(), val skipped: List<Skipped> = emptyList())

@Serializable
data class Waiting(
  val id: String, val title: String? = null, val state: String = "", @SerialName("last_error") val error: String? = null,
  @SerialName("channel_name") val channelName: String? = null,
)

@Serializable data class Current(val id: String? = null, val title: String? = null, val stage: String? = null, val fraction: Float? = null)

@Serializable data class Status(val running: Boolean = false, val current: Current? = null)

@Serializable data class Mode(val mode: String)

// ---- the way there

/** An answer that isn't what was asked for; `status` 0 when there was none. */
class Refused(val status: Int, message: String) : IOException(message)

internal val JSON = Json { ignoreUnknownKeys = true; coerceInputValues = true; explicitNulls = false }

/** "tube.example.com" as a full address; `null` for what can't be one. Plain http only when written so, or for a bare IP. */
fun addressOf(typed: String): String? {
  val t = typed.trim().trimEnd('/')
  if (t.isEmpty() || t.any { it.isWhitespace() }) return null
  val local = Regex("""^(\d{1,3}(\.\d{1,3}){3}|localhost)(:\d+)?$""").matches(t)
  val full = if ("://" in t) t else if (local) "http://$t" else "https://$t"
  return full.toHttpUrlOrNull()?.let { "${it.scheme}://${it.host}${if (it.port == HttpUrl.defaultPort(it.scheme)) "" else ":${it.port}"}" }
}

/** The login's cookies: kept for one server, and sent nowhere else. */
class Pass(private var kept: Map<String, String>, private val keep: (Map<String, String>) -> Unit) : CookieJar {
  @Volatile private var home: HttpUrl? = null

  fun at(address: String?) { home = address?.toHttpUrlOrNull() }

  private fun mine(url: HttpUrl) = home?.let { it.scheme == url.scheme && it.host == url.host && it.port == url.port } == true

  @Synchronized
  override fun saveFromResponse(url: HttpUrl, cookies: List<Cookie>) {
    if (!mine(url)) return
    val now = System.currentTimeMillis()
    kept = cookies.fold(kept) { all, c -> if (c.expiresAt <= now || c.value.isEmpty()) all - c.name else all + (c.name to c.value) }
    keep(kept)
  }

  @Synchronized
  override fun loadForRequest(url: HttpUrl): List<Cookie> =
    if (!mine(url)) emptyList() else kept.map { (n, v) -> Cookie.Builder().name(n).value(v).hostOnlyDomain(url.host).build() }

  /** "a=1; b=2", as a login in front of the server gives it. */
  @Synchronized
  fun add(line: String) {
    kept = kept + line.split("; ").filter { '=' in it }.associate { it.substringBefore('=') to it.substringAfter('=') }
    keep(kept)
  }

  @Synchronized
  fun clear() { kept = emptyMap(); keep(kept) }
}

/** The one way the app talks to tubekeep. A 401, or a login page where an answer should be, ends the session: `signedOut` hears of it. */
class Api(val pass: Pass) {
  var address: String? = null
    set(value) { field = value; pass.at(value) }
  var signedOut: () -> Unit = {}

  // A redirect is a login page in front of the server: never followed, or its page would be read as an answer.
  val http: OkHttpClient = OkHttpClient.Builder().cookieJar(pass).followRedirects(false).build()

  fun url(path: String): String = address.orEmpty() + path

  suspend fun raw(method: String, path: String, body: String? = null): String = withContext(Dispatchers.IO) {
    val sends = body ?: if (method == "GET" || method == "DELETE") null else "{}"
    val request = Request.Builder().url(url(path)).header("Accept", "application/json").method(method, sends?.toRequestBody("application/json".toMediaType())).build()
    val (code, type, text) = try {
      answer(request)
    } catch (e: IOException) {
      throw Refused(0, "The server can’t be reached.").apply { initCause(e) }
    }
    val json = "json" in type
    if (code == 401 || code in 300..399 || (code == 200 && "html" in type)) {
      if (!path.endsWith("/login")) signedOut()
      throw Refused(401, said(text).takeIf { json } ?: "Sign in again.")
    }
    if (code !in 200..299) throw Refused(code, said(text).takeIf { json } ?: "The server answered $code.")
    text
  }

  /** Given up at once when nobody waits for it any more. */
  private suspend fun answer(request: Request): Triple<Int, String, String> = suspendCancellableCoroutine { waits ->
    val call = http.newCall(request)
    waits.invokeOnCancellation { call.cancel() }
    call.enqueue(object : Callback {
      override fun onFailure(call: Call, e: IOException) = waits.resumeWithException(e)
      override fun onResponse(call: Call, response: Response) {
        val read = runCatching { response.use { Triple(it.code, it.header("Content-Type").orEmpty(), it.body.string()) } }
        waits.resumeWith(read)
      }
    })
  }

  private fun said(text: String): String? = runCatching { JSON.decodeFromString<JsonObject>(text)["error"]?.jsonPrimitive?.contentOrNull }.getOrNull()

  suspend inline fun <reified T> get(path: String): T = read(raw("GET", "/api/v1$path"))
  suspend inline fun <reified T> post(path: String, body: String? = null): T = read(raw("POST", "/api/v1$path", body))
  suspend fun send(method: String, path: String, body: String? = null) { raw(method, "/api/v1$path", body) }
  suspend fun text(path: String): String = raw("GET", path)

  @PublishedApi internal inline fun <reified T> read(text: String): T = try {
    PARSER.decodeFromString<T>(text)
  } catch (e: IllegalArgumentException) {
    throw Refused(200, "The server’s answer can’t be read. Is the app too old for it?").apply { initCause(e) }
  }

  companion object { @PublishedApi internal val PARSER = JSON }
}
