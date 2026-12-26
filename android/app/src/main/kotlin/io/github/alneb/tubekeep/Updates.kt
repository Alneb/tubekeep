package io.github.alneb.tubekeep

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.content.pm.PackageInstaller.SessionParams
import androidx.core.app.PendingIntentCompat
import androidx.core.content.IntentCompat
import androidx.core.content.edit
import kotlinx.coroutines.Dispatchers
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.withContext
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

private const val RELEASES = "https://github.com/Alneb/tubekeep/releases"
private const val APK = "tubekeep.apk"

private const val LATEST = "latest release"
private const val LOOKED = "looked for a release"
private const val DAY_MS = 24 * 60 * 60 * 1000L

/** Is version `a` after `b`? */
internal fun newer(a: String, b: String): Boolean {
  fun parts(v: String) = v.substringBefore('-').split('.').map { it.toIntOrNull() ?: 0 }
  val (x, y) = parts(a) to parts(b)
  for (i in 0 until maxOf(x.size, y.size)) (x.getOrElse(i) { 0 } - y.getOrElse(i) { 0 }).let { if (it != 0) return it > 0 }
  return false
}

/** Newer releases of the app: GitHub is asked once a day which is the latest. Android lets in only an app signed with
 *  the same key as this one. */
class Updates(private val context: Context) {
  private val kept = context.getSharedPreferences("updates", Context.MODE_PRIVATE)

  /** A release newer than this app. */
  var version by mutableStateOf<String?>(null); private set

  suspend fun look() {
    // Android takes no release over a test build: it has another name and key.
    if (BuildConfig.DEBUG) return
    val now = System.currentTimeMillis()
    // A clock set back would keep it from asking for ever.
    if (now - kept.getLong(LOOKED, 0) !in 0 until DAY_MS) {
      try {
        val found = withContext(Dispatchers.IO) { latest() }
        kept.edit { putString(LATEST, found).putLong(LOOKED, now) }
      } catch (_: IOException) {
        // Tomorrow, or the next time the app starts.
      }
    }
    version = kept.getString(LATEST, null)?.takeIf { newer(it, BuildConfig.VERSION_NAME) }
  }

  /** How much of it is here, in percent, while it is being got. */
  var here by mutableStateOf<Int?>(null); private set

  /** Get it and hand it to Android, which asks the person; otherwise why not, in words. */
  suspend fun get(version: String): String? {
    if (here != null) return null
    here = 0
    return try {
      withContext(Dispatchers.IO) { fetchFrom("$RELEASES/download/v$version") }
      null
    } catch (_: NotOut) {
      "The app of $version isn’t published yet. Try again later."
    } catch (e: IOException) {
      "The update couldn’t be downloaded: ${e.message ?: "the connection broke"}"
    } catch (_: SecurityException) {
      "This phone doesn’t let tubekeep install its update."
    } finally {
      here = null
    }
  }

  private fun fetchFrom(release: String) {
    val sums = ask("$release/$APK.sha256") { it.inputStream.reader().readText() }
    val sum = sumOf(sums, APK) ?: throw NotOut()
    ask("$release/$APK") { install(it, sum) }
  }

  private fun install(from: HttpURLConnection, sum: String) {
    val installer = context.packageManager.packageInstaller
    val id = installer.createSession(SessionParams(SessionParams.MODE_FULL_INSTALL).apply { setAppPackageName(context.packageName) })
    var given = false
    try {
      installer.openSession(id).use { session ->
        if (written(from, session) != sum) throw IOException("what arrived isn’t what was published")
        val told = Intent(context, Installed::class.java)
        val tell = PendingIntentCompat.getBroadcast(context, id, told, PendingIntent.FLAG_UPDATE_CURRENT, true)
        session.commit(checkNotNull(tell).intentSender)
        given = true
      }
    } finally {
      if (!given) installer.abandonSession(id)
    }
  }

  /** Put it all into `session`: the checksum of what arrived. */
  private fun written(from: HttpURLConnection, session: PackageInstaller.Session): String {
    val all = from.contentLengthLong
    val digest = MessageDigest.getInstance("SHA-256")
    session.openWrite(APK, 0, all).use { out ->
      val part = ByteArray(64 * 1024)
      var done = 0L
      from.inputStream.use { input ->
        while (true) {
          val n = input.read(part)
          if (n < 0) break
          digest.update(part, 0, n)
          out.write(part, 0, n)
          done += n
          if (all > 0) here = (done * 100 / all).toInt()
        }
      }
      session.fsync(out)
    }
    return digest.digest().joinToString("") { "%02x".format(it) }
  }
}

/** This release has no such file, or there is no such release. */
private class NotOut : IOException()

/** The version of the latest release: its address says where that one is. */
private fun latest(): String = ask("$RELEASES/latest", HttpURLConnection.HTTP_MOVED_TEMP) {
  versionAt(it.getHeaderField("Location").orEmpty()) ?: throw IOException("GitHub names no release")
}

/** The version in a release's address, tagged with a v or without. */
internal fun versionAt(address: String): String? =
  address.substringAfter("/releases/tag/", "").removePrefix("v").takeIf { Regex("""\d+(\.\d+)+""").matches(it) }

private fun <T> ask(url: String, good: Int = HttpURLConnection.HTTP_OK, read: (HttpURLConnection) -> T): T {
  val line = URL(url).openConnection() as HttpURLConnection
  line.instanceFollowRedirects = good == HttpURLConnection.HTTP_OK
  line.connectTimeout = 15_000
  line.readTimeout = 30_000
  // Otherwise it names the phone's model.
  line.setRequestProperty("User-Agent", "tubekeep")
  try {
    val code = line.responseCode
    if (code == HttpURLConnection.HTTP_NOT_FOUND) throw NotOut()
    if (code != good) throw IOException("GitHub answered $code")
    return read(line)
  } finally {
    line.disconnect()
  }
}

/** The checksum of `file` in a list as `sha256sum` writes it. */
internal fun sumOf(sums: String, file: String): String? =
  sums.lines().firstOrNull { it.substringAfter("  ", "") == file }?.substringBefore("  ")

/** What Android says of the installation: first that it wants to ask the person, then how it went. */
class Installed : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
      PackageInstaller.STATUS_PENDING_USER_ACTION ->
        IntentCompat.getParcelableExtra(intent, Intent.EXTRA_INTENT, Intent::class.java)
          ?.let { context.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
      // Installed, or the person said no.
      PackageInstaller.STATUS_SUCCESS, PackageInstaller.STATUS_FAILURE_ABORTED -> Unit
      else -> {
        val why = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: "Android gave no reason"
        TubekeepApp.model.notice = "The update wasn’t installed: $why"
      }
    }
  }
}
