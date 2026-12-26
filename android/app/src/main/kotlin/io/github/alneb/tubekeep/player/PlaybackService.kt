package io.github.alneb.tubekeep.player

import android.app.PendingIntent
import android.content.Intent
import androidx.annotation.OptIn
import androidx.media3.common.ForwardingPlayer
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSourceBitmapLoader
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.session.CacheBitmapLoader
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import io.github.alneb.tubekeep.MainActivity
import io.github.alneb.tubekeep.TubekeepApp

/** Holds the player's media session: what plays goes on in the background, with its controls in the notification. */
@OptIn(UnstableApi::class)
class PlaybackService : MediaSessionService() {
  private var session: MediaSession? = null

  /** "Next" is the next video here, though the player knows only the one. */
  private class Along(private val engine: Engine) : ForwardingPlayer(engine.player) {
    override fun getAvailableCommands(): Player.Commands = super.getAvailableCommands().buildUpon()
      .addIf(Player.COMMAND_SEEK_TO_NEXT, engine.next != null).addIf(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM, engine.next != null).build()
    override fun isCommandAvailable(command: Int): Boolean = availableCommands.contains(command)
    override fun seekToNext() = engine.next()
    override fun seekToNextMediaItem() = engine.next()
  }

  override fun onCreate() {
    super.onCreate()
    val model = TubekeepApp.model
    val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    session = MediaSession.Builder(this, Along(model.engine))
      .setSessionActivity(open)
      // The pictures are behind the login too.
      .setBitmapLoader(CacheBitmapLoader(DataSourceBitmapLoader.Builder(this).setDataSourceFactory(DefaultDataSource.Factory(this, OkHttpDataSource.Factory { model.api.http.newCall(it) })).build()))
      .build()
  }

  /** The app's own, and what the phone trusts: a headset, a watch, the lock screen. */
  override fun onGetSession(controller: MediaSession.ControllerInfo): MediaSession? =
    session.takeIf { controller.isTrusted || controller.packageName == packageName }

  override fun onTaskRemoved(rootIntent: Intent?) {
    TubekeepApp.model.engine.close()
    stopSelf()
  }

  override fun onDestroy() {
    session?.release()
    session = null
    super.onDestroy()
  }
}
