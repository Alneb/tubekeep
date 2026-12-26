package io.github.alneb.tubekeep

import android.Manifest
import android.app.PendingIntent
import android.app.PictureInPictureParams
import android.app.RemoteAction
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Bundle
import android.util.Rational
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import io.github.alneb.tubekeep.ui.App
import kotlinx.coroutines.launch

private const val TOGGLE = "io.github.alneb.tubekeep.TOGGLE"

class MainActivity : ComponentActivity() {
  /** In the small window: only the picture is shown. */
  private var small by mutableStateOf(false)
  private val model get() = TubekeepApp.model
  private val asks = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}

  private val buttons = object : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = model.engine.toggle()
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    setContent { App(model, small) }
    ContextCompat.registerReceiver(this, buttons, IntentFilter(TOGGLE), ContextCompat.RECEIVER_NOT_EXPORTED)
    lifecycleScope.launch {
      snapshotFlow { Triple(model.engine.playing && !model.engine.listening && model.prefs.pip, model.engine.shape, model.me != null) }.collect { (on, _, _) ->
        if (Build.VERSION.SDK_INT >= 26 && hasPip()) runCatching { setPictureInPictureParams(window(on)) }
      }
    }
    lifecycleScope.launch {
      // Asked once something plays: that is when a notification makes sense.
      snapshotFlow { model.engine.started }.collect {
        if (it && Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED && !shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS)) {
          asks.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
      }
    }
  }

  private fun hasPip() = packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)

  private fun window(auto: Boolean): PictureInPictureParams {
    val shape = model.engine.shape.coerceIn(0.42f, 2.38f)
    val playing = model.engine.playing
    val action = RemoteAction(
      Icon.createWithResource(this, if (playing) android.R.drawable.ic_media_pause else android.R.drawable.ic_media_play),
      if (playing) "Pause" else "Play", if (playing) "Pause" else "Play",
      PendingIntent.getBroadcast(this, 0, Intent(TOGGLE).setPackage(packageName), PendingIntent.FLAG_IMMUTABLE),
    )
    return PictureInPictureParams.Builder().setAspectRatio(Rational((shape * 1000).toInt(), 1000)).setActions(listOf(action))
      .apply { if (Build.VERSION.SDK_INT >= 31) setAutoEnterEnabled(auto).setSeamlessResizeEnabled(true) }.build()
  }

  /** Android 12 goes into the small window by itself (setAutoEnterEnabled); before it, here. */
  override fun onUserLeaveHint() {
    super.onUserLeaveHint()
    if (Build.VERSION.SDK_INT < 31 && model.prefs.pip && model.engine.playing && !model.engine.listening && hasPip()) runCatching { enterPictureInPictureMode(window(true)) }
  }

  override fun onPictureInPictureModeChanged(on: Boolean, newConfig: Configuration) {
    super.onPictureInPictureModeChanged(on, newConfig)
    small = on
  }

  override fun onStart() {
    super.onStart()
    model.engine.seen(true)
  }

  // The small window is still "started"; closed with its cross, it stops, and so does the video.
  override fun onStop() {
    super.onStop()
    if (small) model.engine.player.pause()
    model.engine.seen(false)
  }

  override fun onDestroy() {
    unregisterReceiver(buttons)
    super.onDestroy()
  }
}
