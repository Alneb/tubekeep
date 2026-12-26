import java.util.Properties

plugins {
  id("com.android.application")
  id("org.jetbrains.kotlin.android")
  id("org.jetbrains.kotlin.plugin.compose")
  id("org.jetbrains.kotlin.plugin.serialization")
}

/** The release key, written for the build and never committed. */
val keys = rootProject.file("keystore.properties").takeIf { it.exists() }?.let { file ->
  Properties().apply { file.inputStream().use(::load) }
}

android {
  namespace = "io.github.alneb.tubekeep"
  compileSdk = 36

  defaultConfig {
    applicationId = "io.github.alneb.tubekeep"
    minSdk = 26
    targetSdk = 36
    versionName = providers.gradleProperty("tubekeep.version").getOrElse("0.1.0")
    versionCode = providers.gradleProperty("tubekeep.code").getOrElse("1").toInt()
  }

  signingConfigs {
    if (keys != null) {
      create("release") {
        storeFile = file(keys.getProperty("storeFile"))
        storePassword = keys.getProperty("password")
        keyAlias = keys.getProperty("keyAlias")
        keyPassword = keys.getProperty("password")
      }
    }
  }

  buildTypes {
    debug { applicationIdSuffix = ".debug" }
    release {
      // Not shrunk: what is published is what was tried.
      isMinifyEnabled = false
      signingConfig = signingConfigs.findByName("release")
    }
  }

  compileOptions {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
  }

  buildFeatures { compose = true; buildConfig = true }

  lint {
    abortOnError = true
    disable += setOf("GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion", "OldTargetApi")
  }
}

kotlin { compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 } }

dependencies {
  // Authelia's login page, without the page (the same module as in chorus).
  implementation(project(":authelia"))
  implementation(platform("androidx.compose:compose-bom:2026.01.01"))
  implementation("androidx.compose.ui:ui")
  implementation("androidx.compose.foundation:foundation")
  implementation("androidx.compose.material3:material3")
  implementation("androidx.activity:activity-compose:1.12.4")
  implementation("androidx.lifecycle:lifecycle-runtime-compose:2.10.0")
  val media3 = "1.9.3"
  implementation("androidx.media3:media3-exoplayer:$media3")
  implementation("androidx.media3:media3-session:$media3")
  implementation("androidx.media3:media3-datasource-okhttp:$media3")
  // Passkeys and security keys on the login's web page.
  implementation("androidx.webkit:webkit:1.14.0")
  implementation("com.squareup.okhttp3:okhttp:5.3.2")
  implementation("io.coil-kt.coil3:coil-compose:3.3.0")
  implementation("io.coil-kt.coil3:coil-network-okhttp:3.3.0")
  implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.9.0")
  implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
  testImplementation("junit:junit:4.13.2")
}
