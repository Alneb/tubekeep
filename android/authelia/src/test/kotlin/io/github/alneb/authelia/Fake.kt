package io.github.alneb.authelia

import java.io.InputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URLEncoder
import kotlin.concurrent.thread
import org.json.JSONObject

internal class Asked(val method: String, val path: String, val headers: Map<String, String>, val body: JSONObject)

internal class Said(val status: Int, val body: String = "", vararg val headers: Pair<String, String>)

internal fun ok(data: String? = null, vararg headers: Pair<String, String>) =
  Said(200, if (data == null) """{"status":"OK"}""" else """{"status":"OK","data":$data}""", *headers)

internal val NO = Said(401, """{"status":"KO","message":"Authentication failed. Check your credentials."}""")

/** A gate with an Authelia, both on this computer: the gate at `/`, Authelia at `/auth`. */
internal class Fake(private val gate: (Asked, Fake) -> Said = ::sent, private val api: (Asked) -> Said) : AutoCloseable {
  private val socket = ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))
  val at = "http://127.0.0.1:${socket.localPort}"
  val asked: MutableList<Asked> = java.util.Collections.synchronizedList(mutableListOf())

  init {
    thread(isDaemon = true) {
      while (!socket.isClosed) runCatching { socket.accept().use(::answer) }
    }
  }

  private fun answer(on: Socket) {
    val input = on.getInputStream()
    val (method, path) = line(input).split(' ')
    val headers = generateSequence { line(input).ifEmpty { null } }.associate { it.substringBefore(':').lowercase() to it.substringAfter(':').trim() }
    val body = ByteArray(headers["content-length"]?.toInt() ?: 0)
    var got = 0
    while (got < body.size) got += input.read(body, got, body.size - got)
    val one = Asked(method, path, headers, JSONObject(String(body).ifEmpty { "{}" }))
    asked += one
    val said = if (path.startsWith("/auth/api/")) api(Asked(method, path.removePrefix("/auth/api/"), headers, one.body)) else gate(one, this)
    val bytes = said.body.toByteArray()
    val head = listOf("HTTP/1.1 ${said.status} X", "Content-Length: ${bytes.size}", "Connection: close") + said.headers.map { "${it.first}: ${it.second}" }
    on.getOutputStream().apply {
      write(head.joinToString("\r\n", postfix = "\r\n\r\n").toByteArray())
      write(bytes)
      flush()
    }
  }

  private fun line(input: InputStream): String = buildString {
    while (true) {
      val c = input.read()
      if (c < 0 || c == '\n'.code) break
      if (c != '\r'.code) append(c.toChar())
    }
  }

  override fun close() = socket.close()
}

/** As the gates that send only a browser to the login. */
internal fun sent(asked: Asked, fake: Fake): Said =
  if (asked.headers["sec-fetch-mode"] == null) Said(401)
  else Said(302, "", "Location" to "${fake.at}/auth/?rd=${URLEncoder.encode(fake.at + asked.path, "UTF-8")}&rm=GET")
