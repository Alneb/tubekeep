package io.github.alneb.authelia

import android.app.Activity
import android.content.Context
import android.credentials.CredentialManager
import android.credentials.CredentialOption
import android.credentials.GetCredentialException
import android.credentials.GetCredentialRequest
import android.credentials.GetCredentialResponse
import android.os.Build
import android.os.Bundle
import android.os.CancellationSignal
import android.os.OutcomeReceiver
import androidx.annotation.ChecksSdkIntAtLeast
import androidx.annotation.RequiresApi
import java.net.URI
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine

/**
 * Asks for a security key or passkey through Android's credential manager, in the name of Authelia's address.
 *
 * An app that keeps keys (Authnkey for a YubiKey; password managers) shows itself and does the rest. Some of them, Google's
 * among them, answer only to browsers they know: then this throws [AutheliaTrouble.NoKeys], and the web page is the way.
 */
public object SecurityKeys {
  /** Android 14 brought the credential manager that lets an app ask in a site's name. */
  @get:ChecksSdkIntAtLeast(api = Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
  public val here: Boolean get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE

  /** The key's answer to `options` ([Authelia.keyOptions], [Authelia.passkeyOptions]); `null` when the person said no. */
  public suspend fun ask(activity: Activity, authelia: Authelia, options: String): String? {
    if (!here) throw AutheliaTrouble.NoKeys("needs Android 14")
    val at = URI(authelia.address)
    if (at.scheme != "https") throw AutheliaTrouble.NoKeys("keys need https")
    return ask(activity, "https://${at.rawAuthority.lowercase()}", options)
  }

  @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
  private suspend fun ask(activity: Activity, origin: String, options: String): String? = suspendCancellableCoroutine { waits ->
    val stop = CancellationSignal()
    waits.invokeOnCancellation { stop.cancel() }
    val question = Bundle().apply {
      putString(SUBTYPE, SUBTYPE_GET)
      putString(REQUEST, options)
    }
    val request = GetCredentialRequest.Builder(Bundle())
      .addCredentialOption(CredentialOption.Builder(TYPE, question, question).build())
      .setOrigin(origin)
      .build()
    val heard = object : OutcomeReceiver<GetCredentialResponse, GetCredentialException> {
      override fun onResult(result: GetCredentialResponse) {
        val answer = result.credential.data.getString(ANSWER)
        if (answer != null) waits.resume(answer) else waits.resumeWithException(AutheliaTrouble.NoKeys("an answer without a key"))
      }

      override fun onError(error: GetCredentialException) {
        if (error.type == GetCredentialException.TYPE_USER_CANCELED) waits.resume(null)
        else waits.resumeWithException(AutheliaTrouble.NoKeys("${error.type}: ${error.message}", error))
      }
    }
    try {
      val manager = activity.getSystemService(Context.CREDENTIAL_SERVICE) as? CredentialManager
      if (manager == null) waits.resumeWithException(AutheliaTrouble.NoKeys("no credential manager"))
      else manager.getCredential(activity, request, stop, activity.mainExecutor, heard)
    } catch (e: SecurityException) {
      waits.resumeWithException(AutheliaTrouble.NoKeys("CREDENTIAL_MANAGER_SET_ORIGIN isn't in the app's manifest", e))
    }
  }

  // The names androidx.credentials and every app that keeps keys go by.
  private const val TYPE = "androidx.credentials.TYPE_PUBLIC_KEY_CREDENTIAL"
  private const val SUBTYPE = "androidx.credentials.BUNDLE_KEY_SUBTYPE"
  private const val SUBTYPE_GET = "androidx.credentials.BUNDLE_VALUE_SUBTYPE_GET_PUBLIC_KEY_CREDENTIAL_OPTION"
  private const val REQUEST = "androidx.credentials.BUNDLE_KEY_REQUEST_JSON"
  private const val ANSWER = "androidx.credentials.BUNDLE_KEY_AUTHENTICATION_RESPONSE_JSON"
}
