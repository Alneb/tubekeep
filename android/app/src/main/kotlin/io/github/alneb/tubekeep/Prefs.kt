package io.github.alneb.tubekeep

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import io.github.alneb.tubekeep.player.Act
import io.github.alneb.tubekeep.player.Category
import io.github.alneb.tubekeep.ui.Palette
import java.util.Locale
import kotlin.properties.ReadWriteProperty
import kotlin.reflect.KProperty

enum class Hours(val says: String) { SYSTEM("Like the phone"), DARK("Dark"), LIGHT("Light") }

enum class CaptionSize(val says: String, val share: Float) { SMALL("Small", 3.4f), MEDIUM("Medium", 4.2f), LARGE("Large", 5.2f), HUGE("Huge", 6.6f) }

enum class CaptionBack(val says: String, val alpha: Float) { NONE("Outline", 0f), LIGHT("Light", .5f), DARK("Dark", .8f), SOLID("Solid", 1f) }

/** What the person chose on this phone. Each is Compose state, so what shows it follows. */
class Prefs(context: Context) {
  private val kept: SharedPreferences = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

  private inner class Kept<T>(first: T, private val key: String, private val write: SharedPreferences.Editor.(String, T) -> Unit) : ReadWriteProperty<Prefs, T> {
    private var now by mutableStateOf(first)
    override fun getValue(thisRef: Prefs, property: KProperty<*>): T = now
    override fun setValue(thisRef: Prefs, property: KProperty<*>, value: T) {
      now = value
      kept.edit { write(key, value) }
    }
  }

  private fun yes(key: String, first: Boolean) = Kept(kept.getBoolean(key, first), key) { k, v -> putBoolean(k, v) }
  private inline fun <reified E : Enum<E>> one(key: String, first: E) =
    Kept(enumValues<E>().find { it.name == kept.getString(key, null) } ?: first, key) { k, v -> putString(k, v.name) }

  var palette by one("palette", Palette.BLUE)
  var hours by one("hours", Hours.SYSTEM)

  var speed by Kept(kept.getFloat("speed", 1f), "speed") { k, v -> putFloat(k, v) }
  var holdSpeed by Kept(kept.getFloat("holdSpeed", 2f), "holdSpeed") { k, v -> putFloat(k, v) }
  var step by Kept(kept.getInt("step", 10), "step") { k, v -> putInt(k, v) }
  var autoplay by yes("autoplay", false)
  var loop by yes("loop", false)
  var swipes by yes("swipes", true)
  var background by yes("background", true)
  var pip by yes("pip", true)
  var dislikes by yes("dislikes", true)
  var hideWatched by yes("hideWatched", false)
  var wifiOnly by yes("wifiOnly", true)

  var captionsOn by yes("captionsOn", false)
  var captionSize by one("captionSize", CaptionSize.MEDIUM)
  var captionBack by one("captionBack", CaptionBack.DARK)
  private var langs by Kept(kept.getString("captionLangs", "").orEmpty(), "captionLangs") { k, v -> putString(k, v) }

  /** The caption languages in order: those chosen, else the phone's. */
  var captionLangs: List<String>
    get() = langs.split(',').filter { it.isNotEmpty() }.ifEmpty { listOf(Locale.getDefault().language) }
    set(value) { langs = value.distinct().take(20).joinToString(",") }

  private val acts = mutableStateMapOf<String, Act>().apply {
    for (c in Category.entries) put(c.id, Act.entries.find { it.name == kept.getString("sb_${c.id}", null) } ?: c.first)
  }

  fun act(category: String): Act = acts[category] ?: Act.SHOW

  fun act(category: Category, does: Act) {
    acts[category.id] = does
    kept.edit { putString("sb_${category.id}", does.name) }
  }

  var homeSort by Kept(kept.getString("homeSort", "newest")!!, "homeSort") { k, v -> putString(k, v) }

  /** Who was signed in last: the name to show without the server. */
  var who by Kept(kept.getString("who", "").orEmpty(), "who") { k, v -> putString(k, v) }

  var address: String?
    get() = kept.getString("address", null)
    set(value) = kept.edit { putString("address", value) }

  var cookies: Map<String, String>
    get() = kept.getStringSet("cookies", null).orEmpty().associate { it.substringBefore('=') to it.substringAfter('=') }
    set(value) = kept.edit { putStringSet("cookies", value.map { "${it.key}=${it.value}" }.toSet()) }

  var searches by Kept(kept.getString("searches", "").orEmpty(), "searches") { k, v -> putString(k, v) }
}
