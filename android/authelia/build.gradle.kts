// Authelia's login without a web page, for any Android app (README.md). It knows nothing of chorus.
plugins {
  id("com.android.library")
  id("org.jetbrains.kotlin.android")
}

android {
  namespace = "io.github.alneb.authelia"
  compileSdk = 36
  defaultConfig { minSdk = 26 }

  compileOptions {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
  }

  // Off a phone, Java drops the browser's own headers unless told not to.
  testOptions { unitTests.all { it.systemProperty("sun.net.http.allowRestrictedHeaders", "true") } }

  lint {
    warningsAsErrors = true
    abortOnError = true
    disable += setOf("GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion")
  }
}

kotlin {
  explicitApi()
  compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 }
}

dependencies {
  implementation("androidx.annotation:annotation:1.9.1")
  implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
  testImplementation("junit:junit:4.13.2")
  // Android brings its own; its stand-in for tests off a phone is empty.
  testImplementation("org.json:json:20240303")
}
