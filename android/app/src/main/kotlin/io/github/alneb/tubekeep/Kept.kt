package io.github.alneb.tubekeep

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import okhttp3.Request

enum class Stage { WAITS, COMES, HERE, FAILED }

/** A video kept on this phone, or on its way here. */
data class Keeping(val card: Card, val stage: Stage, val done: Long = 0, val all: Long = 0, val why: String? = null) {
  val part: Float get() = if (all > 0) (done.toFloat() / all).coerceIn(0f, 1f) else 0f
}

/** Where a broken download goes on: only in the very same file. `null`: from its start. */
internal fun goesOn(have: Long, was: String?, now: String?, range: String?): Boolean =
  have > 0 && was != null && was == now && range?.startsWith("bytes $have-") == true

/**
 * The videos kept on this phone. Each has a folder: `card.json` from when it was asked for, the video's own files, and
 * `video.json` last of all, which says that everything is here.
 */
class Kept(private val context: Context, private val api: Api, private val prefs: Prefs) {
  private val root = File(context.filesDir, "kept").apply { mkdirs() }
  private val places = context.getSharedPreferences("places", Context.MODE_PRIVATE)
  private val unsent = context.getSharedPreferences("unsent", Context.MODE_PRIVATE)

  val all = mutableStateMapOf<String, Keeping>()
  /** The bytes of everything here. */
  var bytes by mutableStateOf(0L); private set

  init {
    for (dir in root.listFiles().orEmpty()) {
      val card = read<Card>(File(dir, CARD)) ?: continue
      val here = File(dir, VIDEO).exists()
      all[card.id] = Keeping(card, if (here) Stage.HERE else Stage.WAITS)
    }
    weigh()
  }

  private fun dir(id: String) = File(root, id.filter { it.isLetterOrDigit() || it == '-' || it == '_' })
  private inline fun <reified T> read(file: File): T? = try { JSON.decodeFromString<T>(file.readText()) } catch (_: IOException) { null } catch (_: IllegalArgumentException) { null }
  private fun weigh() { bytes = root.walkBottomUp().filter { it.isFile }.sumOf { it.length() } }

  fun here(id: String): Boolean = all[id]?.stage == Stage.HERE
  fun media(id: String): File? = File(dir(id), MEDIA).takeIf { here(id) }
  fun thumb(id: String): File? = if (id in all) File(dir(id), THUMB).takeIf { it.exists() } else null
  fun timeline(id: String): Timeline? = if (here(id)) read(File(dir(id), TIMELINE)) else null
  fun captions(id: String, url: String): String? = if (here(id)) runCatching { File(dir(id), subtitle(url)).readText() }.getOrNull() else null

  fun video(id: String): Video? = if (!here(id)) null else read<Video>(File(dir(id), VIDEO))?.let { v ->
    if (places.contains(id)) v.copy(me = v.me.copy(position = places.getFloat(id, 0f).toDouble())) else v
  }

  private fun subtitle(url: String) = "sub-" + url.substringAfterLast('/').filter { it.isLetterOrDigit() || it in ".-_" }

  /** Asks for videos to be kept; the job fetches them, also with the app closed. */
  fun keep(cards: List<Card>) {
    for (card in cards) {
      if (card.media == null || all[card.id]?.stage in setOf(Stage.HERE, Stage.COMES)) continue
      dir(card.id).mkdirs()
      File(dir(card.id), CARD).writeText(JSON.encodeToString(card))
      all[card.id] = Keeping(card, Stage.WAITS)
    }
    ask()
  }

  fun drop(id: String) {
    all.remove(id)
    dir(id).deleteRecursively()
    places.edit { remove(id) }
    weigh()
  }

  fun ask() { if (all.values.any { it.stage == Stage.WAITS }) KeepJob.ask(context, prefs.wifiOnly) }

  // ---- fetching, inside the job

  /** Everything that waits, one after another. `true` when some of it has to be tried again later. */
  suspend fun fetch(): Boolean {
    while (true) {
      val next = all.values.firstOrNull { it.stage == Stage.WAITS } ?: return false
      val id = next.card.id
      all[id] = next.copy(stage = Stage.COMES)
      try {
        one(next.card)
        if (id in all) all[id] = Keeping(next.card, Stage.HERE)
        weigh()
      } catch (e: CancellationException) {
        // Stopped by Android or taken off the list: what is here already stays for the next time.
        all[id]?.let { all[id] = it.copy(stage = Stage.WAITS) }
        throw e
      } catch (e: IOException) {
        if (id !in all) continue
        val later = e !is NoRoom && (e !is Refused || e.status == 0 || e.status >= 500)
        all[id] = Keeping(next.card, if (later) Stage.WAITS else Stage.FAILED, why = e.message)
        if (later) return true
      }
    }
  }

  private class NoRoom : IOException("There isn’t enough room on this phone.")

  private suspend fun one(card: Card) {
    val dir = dir(card.id)
    val v = api.get<Video>("/videos/${card.id}")
    val media = v.media ?: throw Refused(404, "The server has no file of this video.")
    withContext(Dispatchers.IO) {
      runCatching { small("${v.thumb}?w=640", File(dir, THUMB)) }
      runCatching { File(dir, TIMELINE).writeText(JSON.encodeToString(api.get<Timeline>("/videos/${v.id}/timeline"))) }
      // Without one track the video is still worth keeping.
      for (s in v.subtitles) s.url?.let { url -> try { File(dir, subtitle(url)).writeText(api.text(url)) } catch (_: Refused) { } }
      large(card.id, media, File(dir, PART), File(dir, TAG))
      if (!File(dir, PART).renameTo(File(dir, MEDIA))) throw IOException("The file couldn’t be put in its place.")
      File(dir, VIDEO).writeText(JSON.encodeToString(v))
    }
  }

  private fun small(path: String, to: File) = api.http.newCall(Request.Builder().url(api.url(path)).build()).execute().use { r ->
    if (r.isSuccessful) to.outputStream().use { r.body.byteStream().copyTo(it) }
  }

  private suspend fun large(id: String, path: String, part: File, tag: File) = withContext(Dispatchers.IO) {
    val have = part.length()
    val request = Request.Builder().url(api.url(path)).apply { if (have > 0) header("Range", "bytes=$have-") }.build()
    val call = api.http.newCall(request)
    // A blocked read hears of the cancellation only when its connection is closed.
    val stop = launch(start = CoroutineStart.UNDISPATCHED) { try { awaitCancellation() } finally { call.cancel() } }
    try {
      call.execute().use { r ->
        val now = listOfNotNull(r.header("Last-Modified"), r.header("Content-Range")?.substringAfter('/') ?: r.header("Content-Length")).joinToString(" ")
        val on = r.code == 206 && goesOn(have, runCatching { tag.readText() }.getOrNull(), now, r.header("Content-Range"))
        when {
          r.code == 416 || (r.code == 206 && !on) -> { part.delete(); throw Refused(0, "The file changed on the server; it starts over.") }
          r.code == 401 || r.code in 300..399 -> throw Refused(401, "Sign in again.")
          r.code != 200 && r.code != 206 -> throw Refused(r.code, "The server answered ${r.code}.")
        }
        tag.writeText(now)
        val left = r.body.contentLength()
        val all = if (left < 0) 0 else left + if (on) have else 0
        if (left > 0 && part.parentFile!!.usableSpace < left + SPARE) throw NoRoom()
        var done = if (on) have else 0L
        var said = 0L
        FileOutputStream(part, on).use { out ->
          val input = r.body.byteStream()
          val piece = ByteArray(128 * 1024)
          while (true) {
            ensureActive()
            // Taken off the phone meanwhile.
            if (id !in this@Kept.all) throw IOException("Not wanted any more.")
            val n = input.read(piece)
            if (n < 0) break
            out.write(piece, 0, n)
            done += n
            if (done - said > 1_000_000) {
              said = done
              withContext(Dispatchers.Main) { this@Kept.all[id]?.let { this@Kept.all[id] = it.copy(done = done, all = all) } }
            }
          }
          out.fd.sync()
        }
        if (all > 0 && done != all) throw IOException("The connection broke.")
      }
    } catch (e: IOException) {
      ensureActive()
      throw e
    } finally {
      stop.cancel()
    }
  }

  // ---- how far one is, also without the server

  /** Remembers a position here, and for the server when it can't be told now. */
  suspend fun place(id: String, t: Double) {
    if (id in all) places.edit { putFloat(id, t.toFloat()) }
    try {
      api.send("POST", "/videos/$id/progress", "{\"position_s\":$t}")
      unsent.edit { remove(id) }
    } catch (_: Refused) {
      unsent.edit { putFloat(id, t.toFloat()) }
    }
  }

  /** Where one got without the server, which it hasn't heard yet. */
  fun untold(id: String): Double? = if (unsent.contains(id)) unsent.getFloat(id, 0f).toDouble() else null

  /** The server answers again: it hears what was watched without it. */
  suspend fun tell() {
    for ((id, t) in unsent.all.toMap()) {
      try {
        api.send("POST", "/videos/$id/progress", "{\"position_s\":$t}")
      } catch (e: Refused) {
        // One it no longer knows is forgotten here too.
        if (e.status != 404) return
      }
      unsent.edit { remove(id) }
    }
  }

  private companion object {
    const val CARD = "card.json"
    const val VIDEO = "video.json"
    const val TIMELINE = "timeline.json"
    const val THUMB = "thumb.jpg"
    const val MEDIA = "media"
    const val PART = "media.part"
    const val TAG = "media.tag"
    /** What the phone itself needs to go on working. */
    const val SPARE = 300_000_000L
  }
}

/** Holds the process while videos arrive, also with the app closed, and goes on where it stopped once there is a network. */
class KeepJob : JobService() {
  private var work: Job? = null
  private var shows: Job? = null

  override fun onStartJob(params: JobParameters): Boolean {
    val model = TubekeepApp.model
    show(params)
    shows = model.scope.launch { while (true) { kotlinx.coroutines.delay(1_000); show(params) } }
    work = model.scope.launch {
      val again = model.kept.fetch()
      end()
      jobFinished(params, again)
    }
    return true
  }

  override fun onStopJob(params: JobParameters): Boolean {
    work?.cancel()
    end()
    return true
  }

  private fun end() {
    shows?.cancel()
    getSystemService(NotificationManager::class.java).cancel(NOTE)
  }

  private fun show(params: JobParameters) {
    val all = TubekeepApp.model.kept.all.values
    val now = all.find { it.stage == Stage.COMES }
    val waits = all.count { it.stage == Stage.WAITS }
    val notes = getSystemService(NotificationManager::class.java)
    notes.createNotificationChannel(NotificationChannel(CHANNEL, "Saving videos", NotificationManager.IMPORTANCE_LOW))
    val note = Notification.Builder(this, CHANNEL).setSmallIcon(android.R.drawable.stat_sys_download).setOngoing(true).setOnlyAlertOnce(true)
      .setContentTitle(now?.card?.title ?: "Saving videos").setContentText(if (waits > 0) "$waits more to come" else "Saving to this phone")
      .setProgress(100, ((now?.part ?: 0f) * 100).toInt(), now == null || now.all == 0L)
      .setContentIntent(PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)).build()
    if (Build.VERSION.SDK_INT >= 34) setNotification(params, NOTE, note, JOB_END_NOTIFICATION_POLICY_REMOVE) else notes.notify(NOTE, note)
  }

  companion object {
    private const val JOB = 1
    private const val NOTE = 7
    private const val CHANNEL = "keeping"

    fun ask(context: Context, wifi: Boolean) {
      val jobs = context.getSystemService(JobScheduler::class.java)
      fun job() = JobInfo.Builder(JOB, ComponentName(context, KeepJob::class.java))
        .setRequiredNetworkType(if (wifi) JobInfo.NETWORK_TYPE_UNMETERED else JobInfo.NETWORK_TYPE_ANY)
      // One that runs already takes the new ones too; scheduling it again would stop it.
      if (TubekeepApp.model.kept.all.values.any { it.stage == Stage.COMES }) return
      // Without a time limit; Android allows it only while the app is looked at.
      if (Build.VERSION.SDK_INT >= 34 && jobs.schedule(job().setUserInitiated(true).build()) == JobScheduler.RESULT_SUCCESS) return
      jobs.schedule(job().setBackoffCriteria(60_000, JobInfo.BACKOFF_POLICY_LINEAR).build())
    }
  }
}
