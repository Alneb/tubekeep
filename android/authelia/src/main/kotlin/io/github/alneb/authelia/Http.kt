package io.github.alneb.authelia

import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL

internal class Answer(val status: Int, val location: String?, val retry: Long?, val cookies: List<String>, val body: String)

private const val PATIENCE = 20_000

/** Nothing Authelia says is longer; a page of another server may be. */
private const val LONGEST = 1 shl 20

/** One request, without following a redirect. `read` = false leaves the body where it is. */
@Throws(IOException::class)
internal fun send(method: String, url: String, headers: Map<String, String>, body: String? = null, read: Boolean = true): Answer {
  val connection = URL(url).openConnection() as HttpURLConnection
  try {
    connection.requestMethod = method
    connection.instanceFollowRedirects = false
    connection.useCaches = false
    connection.connectTimeout = PATIENCE
    connection.readTimeout = PATIENCE
    for ((name, value) in headers) connection.setRequestProperty(name, value)
    if (body != null) {
      connection.doOutput = true
      connection.setRequestProperty("Content-Type", "application/json")
      connection.outputStream.use { it.write(body.toByteArray()) }
    }
    val status = connection.responseCode
    val stream = if (!read) null else if (status >= 400) connection.errorStream else connection.inputStream
    return Answer(
      status,
      connection.getHeaderField("Location"),
      connection.getHeaderField("Retry-After")?.trim()?.toLongOrNull(),
      connection.headerFields.filterKeys { it.equals("Set-Cookie", ignoreCase = true) }.values.flatten(),
      stream?.use(::start).orEmpty(),
    )
  } finally {
    connection.disconnect()
  }
}

private fun start(stream: InputStream): String {
  val out = ByteArrayOutputStream()
  val part = ByteArray(8192)
  while (out.size() < LONGEST) {
    val n = stream.read(part)
    if (n < 0) break
    out.write(part, 0, n)
  }
  return out.toString("UTF-8")
}
