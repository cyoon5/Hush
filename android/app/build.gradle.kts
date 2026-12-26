plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "app.hush.phone"
    compileSdk = 37
    buildToolsVersion = "37.0.0"

    defaultConfig {
        applicationId = "app.hush.phone"
        minSdk = 29
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
    }
    buildFeatures.compose = true
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.media3:media3-exoplayer:1.11.2")
    implementation("androidx.media3:media3-session:1.11.2")
    testImplementation("junit:junit:4.13.2")
    // Android's own JSON code only runs on a phone. This is the same code for tests.
    testImplementation("org.json:json:20261213")
}

tasks.withType<Test>().configureEach {
    // Lets a test sync with a running copy of Hush. See SyncTest.
    listOf("HUSH_TEST_ADDRESS", "HUSH_TEST_CODE").forEach { inputs.property(it, System.getenv(it) ?: "") }
}
