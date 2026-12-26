package io.github.alneb.tubekeep

import java.time.Instant
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Locale
import kotlin.math.roundToLong

/** 75 → "1:15", 3725 → "1:02:05". */
fun clock(seconds: Double): String {
  val s = seconds.coerceAtLeast(0.0).toLong()
  val (h, m, x) = Triple(s / 3600, s % 3600 / 60, s % 60)
  return if (h > 0) "%d:%02d:%02d".format(Locale.ROOT, h, m, x) else "%d:%02d".format(Locale.ROOT, m, x)
}

private fun instant(date: String): Instant? = runCatching {
  if (date.length == 10) LocalDate.parse(date).atStartOfDay().toInstant(ZoneOffset.UTC) else OffsetDateTime.parse(date).toInstant()
}.getOrNull()

private val UNITS = listOf("year" to 31557600L, "month" to 2629800L, "week" to 604800L, "day" to 86400L, "hour" to 3600L, "minute" to 60L)

/** "2024-05-03" → "2 years ago". */
fun ago(date: String?, now: Instant = Instant.now()): String {
  val t = instant(date ?: return "") ?: return date
  val past = now.epochSecond - t.epochSecond
  for ((unit, n) in UNITS) {
    val k = past / n
    if (k >= 1) return if (k > 1) "$k ${unit}s ago" else if (unit == "day") "yesterday" else "1 $unit ago"
  }
  return "just now"
}

fun day(date: String?): String {
  val t = instant(date ?: return "") ?: return date
  return DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withZone(ZoneOffset.UTC).format(t)
}

/** 1234567 → "1.2M", as on YouTube. */
fun short(n: Long): String {
  fun of(unit: Long, sign: String): String {
    val tenths = n * 10 / unit
    return (if (tenths < 100 && tenths % 10 != 0L) "${tenths / 10}.${tenths % 10}" else "${tenths / 10}") + sign
  }
  return when {
    n >= 1_000_000_000 -> of(1_000_000_000, "B")
    n >= 1_000_000 -> of(1_000_000, "M")
    n >= 1_000 -> of(1_000, "K")
    else -> "$n"
  }
}

fun count(n: Int, word: String): String = "%,d %s%s".format(n, word, if (n == 1) "" else "s")

fun speedName(x: Float): String = if (x == 1f) "Normal" else "${if (x % 1f == 0f) x.toInt().toString() else ((x * 100).toDouble().roundToLong() / 100.0).toString()}×"

/** A piece of a description or a comment. */
sealed interface Piece {
  data class Plain(val text: String) : Piece
  data class Link(val url: String) : Piece
  data class Moment(val seconds: Double, val text: String) : Piece
}

private val TOKEN = Regex("""(https?://[^\s<>"]+[^\s<>".,;:!?)\]'])|(?<![\d:])((?:\d{1,2}:)?\d{1,2}:\d{2})(?![\d:])""")

/** Links, and times that seek; a time past `max` stays plain text. */
fun pieces(text: String, max: Double = Double.MAX_VALUE): List<Piece> = buildList {
  var last = 0
  for (m in TOKEN.findAll(text)) {
    if (m.range.first > last) add(Piece.Plain(text.substring(last, m.range.first)))
    if (m.groupValues[1].isNotEmpty()) add(Piece.Link(m.value)) else {
      val parts = m.value.split(':').map { it.toInt() }
      val t = parts.fold(0) { all, x -> all * 60 + x }.toDouble()
      add(if (parts.drop(1).all { it < 60 } && t <= max) Piece.Moment(t, m.value) else Piece.Plain(m.value))
    }
    last = m.range.last + 1
  }
  if (last < text.length) add(Piece.Plain(text.substring(last)))
}

private val YOUTUBE = Regex("""https?://(?:[\w-]+\.)?(?:youtube\.com|youtu\.be)/\S+""")

/** What another app shared: the YouTube links in it. */
fun linksIn(text: String): List<String> = YOUTUBE.findAll(text).map { it.value }.distinct().toList()
