# Authelia login for Android apps

Signs a person in at [Authelia](https://www.authelia.com) from inside an app, without its web page. The app gets the
session's cookie and sends it with its requests, so it reaches a server behind Authelia as a browser does.

It has no screens and depends on nothing but Kotlin's coroutines. It knows nothing of chorus, whose app is its first user
(`app/…/ui/AutheliaLogin.kt` is an example of a screen).

| It does | It leaves to the web page |
|---|---|
| Finds the Authelia in front of an address | Duo pushes and recovery codes |
| Name and password, "remember me" | Changing or resetting a password |
| One-time codes | Registering a key or an authenticator app |
| Security keys and passkeys, as second step or in place of the password | Other gates, such as Authentik or oauth2-proxy |

## Use it

Copy this folder beside your app's module, then:

```kotlin
// settings.gradle.kts
include(":app", ":authelia")
// app/build.gradle.kts
implementation(project(":authelia"))
```

```kotlin
val login = Authelia.inFrontOf("https://music.example.com/") ?: return // nothing there, or another gate
var next = login.password(user, password, remember = true)
if (next == Next.SECOND_FACTOR) {
  val ways = login.ways()
  next = when {
    ways.key && SecurityKeys.here ->
      login.key(SecurityKeys.ask(activity, login, login.keyOptions()) ?: return) // null: the person said no
    ways.code -> login.code(typed)
    else -> return // its web page
  }
}
if (next == Next.DONE) request.header("Cookie", login.cookie()!!)
```

Every step throws an `AutheliaTrouble`, which says what kind of trouble it is. When the server answers with the login
again, the session has ended: sign in anew.

## Security keys

They need Android 14 and an app that offers the key and lets other apps ask in a site's name.
[Authnkey](https://github.com/mimi89999/Authnkey) does, for YubiKeys and others over NFC and USB. Google's password
manager only answers to browsers on its own list, so `SecurityKeys.ask` throws `NoKeys`: offer the web page then.

Android wants the permission `CREDENTIAL_MANAGER_SET_ORIGIN` for this. The library's manifest brings it, and nobody is
asked.

## What keeps it safe

- A password goes only over https. Plain http works only when the server itself is on plain http, as on a test network.
- A key is only asked for in the name of the address Authelia was found at, and only for that site's own keys.
- The cookie is only given for addresses Authelia set it for. It opens everything the person can reach there, so store it
  as you would a password and send it nowhere else.
- Show `login.host` before a password is typed: the server decides where the login is.

## Which Authelia

It speaks the API of Authelia's own web page, which Authelia doesn't promise to keep. Read against 4.39.28 and the
development version of 24 December 2026.
