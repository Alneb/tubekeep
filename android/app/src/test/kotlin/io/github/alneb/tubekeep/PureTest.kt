package io.github.alneb.tubekeep

import io.github.alneb.tubekeep.player.*
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PureTest {
  @Test fun addresses() {
    assertEquals("https://tube.example.com", addressOf(" tube.example.com/ "))
    assertEquals("http://192.168.1.4:8090", addressOf("192.168.1.4:8090"))
    assertEquals("http://nas:8090", addressOf("http://nas:8090/watch/x"))
    assertNull(addressOf("two words"))
    assertNull(addressOf(""))
  }

  @Test fun words() {
    assertEquals("1:15", clock(75.0))
    assertEquals("1:02:05", clock(3725.9))
    assertEquals("1.2M", short(1_234_567))
    assertEquals("20M", short(20_169_486))
    assertEquals("999", short(999))
    assertEquals("1K", short(1_049))
    val now = Instant.parse("2026-12-26T12:00:00Z")
    assertEquals("yesterday", ago("2026-12-25", now))
    assertEquals("2 years ago", ago("2024-05-03", now))
    assertEquals("Normal", speedName(1f))
    assertEquals("1.25×", speedName(1.25f))
  }

  @Test fun textInPieces() {
    val p = pieces("see https://a.b/c. at 1:02, not 99:99 or 50:00", 120.0)
    assertEquals(Piece.Link("https://a.b/c"), p[1])
    assertEquals(Piece.Moment(62.0, "1:02"), p.filterIsInstance<Piece.Moment>().single())
    assertEquals(listOf("https://youtu.be/jNQXAC9IVRw?si=x"), linksIn("Look: https://youtu.be/jNQXAC9IVRw?si=x"))
  }

  @Test fun vtt() {
    val cues = parseVtt("WEBVTT\r\n\r\nNOTE no\r\n\r\n1\r\n00:01.000 --> 00:03.000 align:start\r\n<c>Tom &amp; Ann</c>\r\n\r\n00:00:02.500 --> 00:00:04.000\r\ntwo\r\nlines\r\n")
    assertEquals(2, cues.size)
    assertEquals("", textAt(cues, 0.5))
    assertEquals("Tom & Ann", textAt(cues, 1.0))
    assertEquals("Tom & Ann\ntwo\nlines", textAt(cues, 2.6))
    assertEquals("", textAt(cues, 4.0))
  }

  @Test fun tracks() {
    val subs = listOf(Subtitle("en", true), Subtitle("pt-PT"), Subtitle("en"))
    assertEquals(Subtitle("en"), pickTrack(subs, listOf("en")))
    assertEquals(Subtitle("pt-PT"), pickTrack(subs, listOf("pt")))
    assertNull(pickTrack(subs, listOf("pt-BR", "de")))
    assertEquals(Subtitle("pt-PT"), preferredTrack(subs, null, listOf("de")))
    assertEquals(Subtitle("en"), orderTracks(subs, listOf("en"))[0])
    assertEquals("English (auto)", trackName(subs[0]))
  }

  @Test fun skips() {
    val s = listOf(Segment("a", "sponsor", 10.0, 20.0), Segment("b", "selfpromo", 20.0, 25.0), Segment("c", "intro", 40.0, 50.0), Segment("h", "poi_highlight", 60.0, 60.0))
    val act = { c: String -> Category.of(c)!!.first }
    assertEquals(25.0, skipFrom(s, 12.0, act, emptySet())!!.to, 0.0)
    assertNull(skipFrom(s, 25.0, act, emptySet()))
    assertNull(skipFrom(s, 9.9, act, emptySet()))
    assertNull(skipFrom(s, 45.0, act, emptySet()))
    assertNull(skipFrom(s, 12.0, act, setOf("a")))
    assertEquals("c", segmentAt(s, 41.0, Act.SHOW, act, emptySet())!!.uuid)
  }

  @Test fun downloadsGoOn() {
    assertEquals(true, goesOn(500, "Mon 1000", "Mon 1000", "bytes 500-999/1000"))
    assertEquals(false, goesOn(500, "Mon 1000", "Tue 1000", "bytes 500-999/1000"))
    assertEquals(false, goesOn(500, null, "Mon 1000", "bytes 500-999/1000"))
    assertEquals(false, goesOn(500, "Mon 1000", "Mon 1000", "bytes 0-999/1000"))
    assertEquals(false, goesOn(0, "Mon 1000", "Mon 1000", null))
  }

  @Test fun versions() {
    assertEquals(true, newer("1.10.0", "1.9.9"))
    assertEquals(false, newer("1.4.0", "1.4.0"))
    assertEquals(false, newer("1.4", "1.4.1"))
    assertEquals("1.4.1", versionAt("https://github.com/Alneb/tubekeep/releases/tag/v1.4.1"))
    assertNull(versionAt("https://github.com/login"))
    assertEquals("ab", sumOf("ab  tubekeep.apk\ncd  other", "tubekeep.apk"))
  }

  @Test fun keptAsItCame() {
    val v = Video("x", "T", media = "/media/x", me = Mine(12.5), subtitles = listOf(Subtitle("en", url = "/subs/x/en.vtt")), votes = Votes(1, 2))
    assertEquals(v, JSON.decodeFromString<Video>(JSON.encodeToString(Video.serializer(), v)))
  }

  @Test fun originalFirst() {
    assertEquals(1, originalSound(listOf("es", "en-US", "en"), "en"))
    assertEquals(0, originalSound(listOf("ja", "en"), null))
    assertEquals(0, originalSound(listOf(null, "en"), "fr"))
  }
}
