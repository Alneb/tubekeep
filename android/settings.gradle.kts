pluginManagement {
  repositories {
    google()
    // Google's copy of Maven Central first: the original turns GitHub's runners away (429).
    maven("https://maven-central.storage-download.googleapis.com/maven2/")
    mavenCentral()
    gradlePluginPortal()
  }
}
dependencyResolutionManagement {
  repositoriesMode = RepositoriesMode.FAIL_ON_PROJECT_REPOS
  repositories {
    google()
    // Google's copy of Maven Central first: the original turns GitHub's runners away (429).
    maven("https://maven-central.storage-download.googleapis.com/maven2/")
    mavenCentral()
  }
}
rootProject.name = "tubekeep-android"
include(":app", ":authelia")
