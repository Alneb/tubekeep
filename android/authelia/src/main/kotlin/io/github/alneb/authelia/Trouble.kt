package io.github.alneb.authelia

/** Why a step didn't work. The messages are for logs: what a person reads is the app's to say. */
public sealed class AutheliaTrouble(message: String, cause: Throwable? = null) : Exception(message, cause) {
  /** A wrong name, password, code or key. Authelia doesn't say which, nor whether too many tries locked the name. */
  public class Refused(message: String) : AutheliaTrouble(message)

  /** Too many tries: the next one after `seconds`, where Authelia says. */
  public class TooMany(public val seconds: Long?) : AutheliaTrouble("too many tries")

  /** No answer from its address. */
  public class Unreachable(cause: Throwable) : AutheliaTrouble("no answer: $cause", cause)

  /** Something only its web page can do, such as a password that must be changed first. */
  public class NeedsPage(message: String) : AutheliaTrouble(message)

  /** The phone can't ask for a key: too old, no app that keeps them, or that app turned the request down. */
  public class NoKeys(message: String, cause: Throwable? = null) : AutheliaTrouble(message, cause)

  /** An answer that isn't Authelia's, or not one this library knows. */
  public class Unexpected(message: String) : AutheliaTrouble(message)
}
