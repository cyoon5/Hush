plugins {
    id("com.android.application") version "9.5.3" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.5.0" apply false
    // The Android plugin includes Kotlin. This picks the version that matches Compose.
    id("org.jetbrains.kotlin.android") version "2.5.0" apply false
}
