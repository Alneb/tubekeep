package io.github.alneb.tubekeep.player

import io.github.alneb.tubekeep.Segment

enum class Act(val says: String) { SKIP("Skip"), MUTE("Mute"), ASK("Ask"), SHOW("Only show") }

/** SponsorBlock's categories in its own colours, as in the web app (web/src/lib/player/sponsorblock.js). */
enum class Category(val id: String, val says: String, val colour: Long, val first: Act) {
  SPONSOR("sponsor", "Sponsor", 0xFF00D400, Act.SKIP),
  SELF("selfpromo", "Self-promotion", 0xFFFFFF00, Act.SKIP),
  INTERACTION("interaction", "Interaction reminder", 0xFFCC00FF, Act.SKIP),
  INTRO("intro", "Intro", 0xFF00FFFF, Act.SHOW),
  OUTRO("outro", "Outro / end cards", 0xFF0202ED, Act.SHOW),
  PREVIEW("preview", "Preview / recap", 0xFF008FD6, Act.SHOW),
  MUSIC("music_offtopic", "Non-music section", 0xFFFF9900, Act.SHOW),
  FILLER("filler", "Filler / tangent", 0xFF7300FF, Act.SHOW),
  HIGHLIGHT("poi_highlight", "Highlight", 0xFFFF1684, Act.SHOW);

  companion object { fun of(id: String): Category? = entries.find { it.id == id } }
}

val Segment.point: Boolean get() = category == Category.HIGHLIGHT.id || end <= start

/** A skip lands on the end, and the player may read a hair below it. */
private const val EPS = 0.05

private fun Segment.holds(t: Double) = !point && t >= start && t < end - EPS

data class Skip(val to: Double, val over: List<Segment>)

/** Where to jump from `t`, through segments that touch; `null` for nowhere. `undone`: those the viewer took back. */
fun skipFrom(segments: List<Segment>, t: Double, act: (String) -> Act, undone: Set<String>): Skip? {
  val over = mutableListOf<Segment>()
  var to = t
  while (true) {
    val s = segments.find { it !in over && it.uuid !in undone && act(it.category) == Act.SKIP && it.holds(to) } ?: break
    to = s.end
    over += s
  }
  return if (over.isEmpty()) null else Skip(to, over)
}

fun segmentAt(segments: List<Segment>, t: Double, wanted: Act, act: (String) -> Act, undone: Set<String>): Segment? =
  segments.find { it.uuid !in undone && act(it.category) == wanted && it.holds(t) }
