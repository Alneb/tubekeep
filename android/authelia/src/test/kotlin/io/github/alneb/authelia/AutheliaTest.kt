package io.github.alneb.authelia

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

private const val NOBODY = """{"username":"","authentication_level":0,"factor_knowledge":false}"""
private const val HALF = """{"username":"ada","authentication_level":1,"factor_knowledge":true}"""

class AutheliaTest {
  /** A person with a password, then a code or a key, as Authelia does it. */
  private fun twoSteps(asked: Asked): Said {
    val cookies = asked.headers["cookie"].orEmpty()
    val half = "s=half" in cookies
    val token = asked.headers["x-csrf-token"]
    return when (asked.path) {
      "state" -> if (half) ok(HALF, "Set-Cookie" to "s_csrf=t; Path=/; SameSite=Strict") else ok(NOBODY)
      "firstfactor" -> when {
        half && token != "t" -> Said(403, "403 Forbidden")
        asked.body.getString("password") != "right" -> NO
        else -> ok(null, "Set-Cookie" to "s=half; Domain=127.0.0.1; Path=/; HttpOnly; Secure")
      }
      "user/info" -> ok("""{"method":"webauthn","has_totp":true,"has_webauthn":true}""")
      "configuration" -> ok("""{"available_methods":["totp","webauthn"]}""")
      "secondfactor/webauthn" ->
        if (asked.method == "GET") ok("""{"publicKey":{"challenge":"c","allowCredentials":[]}}""")
        else if (asked.body.getJSONObject("response").getString("id") == "mine") done(asked) else NO
      "secondfactor/totp" -> if (asked.body.getString("token") == "123456") done(asked) else NO
      "logout" -> if (token == "t") ok(null, "Set-Cookie" to "s=; Max-Age=0") else Said(403, "403 Forbidden")
      else -> Said(404, "404 Not Found")
    }
  }

  private fun done(asked: Asked) = ok("""{"redirect":"${asked.body.getString("targetURL")}"}""", "Set-Cookie" to "s=whole; Domain=127.0.0.1; Path=/")

  private fun at(fake: Fake): Authelia = runBlocking { checkNotNull(Authelia.inFrontOf("${fake.at}/music")) }

  @Test fun itIsFoundAsABrowserFindsIt() = Fake(api = ::twoSteps).use { fake ->
    val found = at(fake)
    assertEquals("${fake.at}/auth", found.address)
    assertEquals("${fake.at}/music", found.target)
    assertNull(found.cookie())
  }

  @Test fun nothingInFrontOrAnotherLoginIsNotAnAuthelia(): Unit = runBlocking {
    Fake({ _, _ -> Said(200, "music") }, ::twoSteps).use { assertNull(Authelia.inFrontOf(it.at)) }
    Fake({ _, fake -> Said(302, "", "Location" to "${fake.at}/again") }, ::twoSteps).use { assertNull(Authelia.inFrontOf(it.at)) }
    Fake(api = { Said(200, "<html>") }).use { assertNull(Authelia.inFrontOf(it.at)) }
  }

  @Test fun aPasswordAndACode() = Fake(api = ::twoSteps).use { fake ->
    runBlocking {
      val login = at(fake)
      assertThrows(AutheliaTrouble.Refused::class.java) { runBlocking { login.password("ada", "wrong", true) } }
      assertEquals(Next.SECOND_FACTOR, login.password("ada", "right", true))
      // Once more, from the second step: now it asks for its token.
      assertEquals(Next.SECOND_FACTOR, login.password("ada", "right", true))
      val ways = login.ways()
      assertTrue(ways.key && ways.code && ways.prefersKey)
      assertFalse(ways.password)
      assertThrows(AutheliaTrouble.Refused::class.java) { runBlocking { login.code("000000") } }
      assertEquals(Next.DONE, login.code("123 456"))
      assertEquals("s=whole", login.cookie())
      assertNull(login.cookie("http://elsewhere.example/"))
      login.signOut()
      assertNull(login.cookie())
    }
  }

  @Test fun aPasswordAndAKey() = Fake(api = ::twoSteps).use { fake ->
    runBlocking {
      val login = at(fake)
      login.password("ada", "right", false)
      assertEquals("c", org.json.JSONObject(login.keyOptions()).getString("challenge"))
      assertEquals(Next.DONE, login.key("""{"id":"mine","type":"public-key"}"""))
      val said = fake.asked.last { it.path.endsWith("webauthn") }.body
      assertEquals("public-key", said.getJSONObject("response").getString("type"))
      assertEquals("${fake.at}/music", said.getString("targetURL"))
    }
  }

  @Test fun onePasswordIsEnoughWhereItSaysSo() = Fake(api = { if (it.path == "state") ok(NOBODY) else done(it) }).use { fake ->
    assertEquals(Next.DONE, runBlocking { at(fake).password("ada", "right", true) })
  }

  @Test fun aPasskeyIsOfferedOnlyWhereItIs() = Fake(api = ::twoSteps).use { fake -> assertNull(runBlocking { at(fake).passkeyOptions() }) }

  @Test fun theKeysOfAnotherSiteAreNotAskedFor() = Fake(api = { if (it.path == "state") ok(HALF) else ok("""{"publicKey":{"rpId":"bank.example"}}""") }).use { fake ->
    assertThrows(AutheliaTrouble.Unexpected::class.java) { runBlocking { at(fake).keyOptions() } }
    Unit
  }

  @Test fun tooManyTriesSayHowLong() = Fake(api = { if (it.path == "state") ok(NOBODY) else Said(429, "", "Retry-After" to "90") }).use { fake ->
    val e = assertThrows(AutheliaTrouble.TooMany::class.java) { runBlocking { at(fake).password("a", "b", true) } }
    assertEquals(90L, e.seconds)
  }

  @Test fun aPasswordIsNeverSentInTheClearForASafeAddress() {
    assertThrows(IllegalArgumentException::class.java) { Authelia("http://auth.example.com", "https://music.example.com") }
  }

  @Test fun cookiesGoWhereABrowserSendsThem() {
    val kept = Cookies("auth.example.com")
    kept.take("s=1; Domain=example.com; Path=/; Expires=Fri, 01 Jan 2100 00:00:00 GMT")
    kept.take("own=2; Path=/")
    kept.take("s_csrf=3; Domain=.example.com")
    kept.take("bad=4; Domain=example.org")
    kept.take("nonsense")
    assertEquals("s=1", kept.header("music.example.com", but = "_csrf"))
    assertEquals("s=1; own=2; s_csrf=3", kept.header("auth.example.com"))
    assertNull(kept.header("notexample.com"))
    kept.take("s=; Expires=Thu, 01 Jan 1970 00:00:00 GMT")
    assertEquals("3", kept.value("_csrf"))
    assertNull(kept.header("music.example.com", but = "_csrf"))
  }
}
