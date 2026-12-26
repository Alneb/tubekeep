package io.github.alneb.tubekeep.player

import io.github.alneb.tubekeep.Subtitle
import java.util.Locale

data class Cue(val start: Double, val end: Double, val text: String)

private fun stamp(s: String): Double? {
  var all = 0.0
  for (p in s.trim().split(':')) all = all * 60 + (p.toDoubleOrNull() ?: return null)
  return all
}

private val TAG = Regex("<[^>]*>")
private val SPACE = Regex("\\s+")

private fun plain(s: String) = s.replace(TAG, "").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ").replace("&lrm;", "").replace("&rlm;", "").replace("&amp;", "&")

/** WebVTT as cues, by start. The same rules as the web app's (web/src/lib/text.js). */
fun parseVtt(text: String): List<Cue> = text.replace("\r", "").split(Regex("\n{2,}")).mapNotNull { block ->
  val lines = block.split('\n')
  val i = lines.indexOfFirst { "-->" in it }
  if (i < 0) return@mapNotNull null
  val (a, rest) = lines[i].split("-->", limit = 2)
  val start = stamp(a) ?: return@mapNotNull null
  val end = stamp(rest.trim().split(SPACE)[0]) ?: return@mapNotNull null
  val body = plain(lines.drop(i + 1).joinToString("\n")).trim()
  if (body.isEmpty()) null else Cue(start, end, body)
}.sortedBy { it.start }

/** The last cue begun by `t`, or -1. */
fun cueIndex(cues: List<Cue>, t: Double): Int {
  var lo = 0
  var hi = cues.size
  while (lo < hi) {
    val mid = (lo + hi) ushr 1
    if (cues[mid].start <= t) lo = mid + 1 else hi = mid
  }
  return lo - 1
}

/** What shows at `t`; a long cue may have begun before shorter ones. */
fun textAt(cues: List<Cue>, t: Double): String {
  val last = cueIndex(cues, t)
  if (last < 0) return ""
  return (maxOf(0, last - 7)..last).map { cues[it] }.filter { it.end > t }.joinToString("\n") { it.text }
}

internal fun base(lang: String) = lang.lowercase().split('-', '_')[0]

/** Does the track `lang` answer the wanted `want`? "pt" takes "pt-PT"; "pt-BR" only "pt-BR", or a bare "pt". */
private fun fits(lang: String, want: String): Boolean {
  val (a, w) = lang.lowercase() to want.lowercase()
  return a == w || ('-' !in w && base(a) == w) || ('-' !in a && a == base(w))
}

/** Which audio track a video starts with: the first in its own language, else the first, where the original stands. */
fun originalSound(langs: List<String?>, own: String?): Int =
  langs.indexOfFirst { own != null && it != null && base(it) == base(own) }.coerceAtLeast(0)

/** With captions on, the track a video opens with: per language, the one a person wrote, then the automatic one. */
fun pickTrack(subs: List<Subtitle>, langs: List<String>): Subtitle? = langs.firstNotNullOfOrNull { want ->
  subs.find { !it.auto && fits(it.lang, want) } ?: subs.find { it.auto && fits(it.lang, want) }
}

/** When something must be shown: the wanted languages, else the video's own, else whatever there is. */
fun preferredTrack(subs: List<Subtitle>, own: String?, langs: List<String>): Subtitle? =
  pickTrack(subs, langs) ?: subs.filter { !it.auto }.let { manual -> manual.find { own != null && fits(it.lang, own) } ?: manual.firstOrNull() } ?: subs.firstOrNull()

fun orderTracks(subs: List<Subtitle>, langs: List<String>): List<Subtitle> =
  subs.sortedWith(compareBy({ s -> langs.indexOfFirst { fits(s.lang, it) }.let { if (it < 0) Int.MAX_VALUE else it } }, { it.auto }, { trackName(it) }))

fun trackName(s: Subtitle): String {
  if (s.lang == "und") return "Subtitles"
  val name = Locale.forLanguageTag(s.lang.replace('_', '-')).getDisplayName(Locale.ENGLISH).ifEmpty { s.lang }
  return if (s.auto) "$name (auto)" else name
}
