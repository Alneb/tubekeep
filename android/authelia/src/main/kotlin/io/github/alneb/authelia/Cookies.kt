package io.github.alneb.authelia

/** The cookies of one login, all set by the host `from`. */
internal class Cookies(private val from: String) {
  private class Cookie(val value: String, val domain: String?)

  private val kept = LinkedHashMap<String, Cookie>()

  /** One `Set-Cookie` line. */
  fun take(line: String) {
    val parts = line.split(';').map { it.trim() }
    val name = parts[0].substringBefore('=').trim()
    if (name.isEmpty() || '=' !in parts[0]) return
    val value = parts[0].substringAfter('=').trim()
    val said = parts.drop(1).associate { it.substringBefore('=').trim().lowercase() to it.substringAfter('=', "").trim() }
    val gone = said["max-age"]?.toLongOrNull()?.let { it <= 0 } ?: said["expires"].orEmpty().contains("1970")
    val domain = said["domain"]?.removePrefix(".")?.lowercase()?.ifEmpty { null }
    // As a browser: nobody sets a cookie for somebody else's domain.
    if (domain != null && !under(from, domain)) return
    if (gone || value.isEmpty()) kept.remove(name) else kept[name] = Cookie(value, domain)
  }

  fun value(suffix: String): String? = kept.entries.firstOrNull { it.key.endsWith(suffix) }?.value?.value

  /** What a request to `host` carries, `null` for nothing. */
  fun header(host: String, but: String? = null): String? =
    kept.entries
      .filter { (name, cookie) -> (but == null || !name.endsWith(but)) && if (cookie.domain == null) host.equals(from, ignoreCase = true) else under(host, cookie.domain) }
      .joinToString("; ") { (name, cookie) -> "$name=${cookie.value}" }
      .ifEmpty { null }
}

/** Whether `host` is `domain` or below it. */
internal fun under(host: String, domain: String): Boolean =
  host.equals(domain, ignoreCase = true) || host.endsWith(".$domain", ignoreCase = true)
