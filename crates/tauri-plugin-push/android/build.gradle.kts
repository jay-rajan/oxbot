import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "dev.oxbot.push"
    compileSdk = 36

    defaultConfig {
        minSdk = 24
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_1_8
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.9.0")
    // The push token and pushes (versions checked 2026-12-04). The app
    // applies the google-services plugin, which gives Firebase its project
    // (gen/android/app/google-services.json, copied in by the build scripts).
    implementation("com.google.firebase:firebase-messaging:26.0.2")
    // Play's in-app updates: "a new version is available" (2.1.0, the
    // latest, checked 2026-12-10).
    implementation("com.google.android.play:app-update:2.1.0")
    implementation(project(":tauri-android"))
}
