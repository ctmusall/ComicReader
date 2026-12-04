// The APK is NativeActivity plus libcomicreader.so (and libpdfium.so) from src/main/jniLibs, which build-android.ps1
// fills before running Gradle. The only Java is DownloadService, which keeps background downloads alive.
plugins {
    id("com.android.application")
}

android {
    namespace = "io.github.ctmusall.comicreader"
    compileSdk = 35

    defaultConfig {
        applicationId = "io.github.ctmusall.comicreader"
        minSdk = 30 // isExternalStorageManager / "All files access"
        // ponytail: targetSdk 35 forces edge-to-edge and egui-winit has no Android safe-area insets yet; raise it with inset support.
        targetSdk = 34
        versionCode = (System.getenv("VERSION_CODE") ?: "1").toInt()
        // Unset VERSION_NAME: the version from Cargo.toml (its first `version = "..."` line is [package]'s).
        versionName = System.getenv("VERSION_NAME")
            ?: Regex("(?m)^version\\s*=\\s*\"([^\"]+)\"").find(file("../../Cargo.toml").readText())?.groupValues?.get(1)
            ?: "dev"
    }

    signingConfigs {
        // CI signs with a fixed key so installed copies update in place. Locally the debug key is used.
        create("release") {
            val ks = System.getenv("ANDROID_KEYSTORE")
            if (ks != null) {
                storeFile = file(ks)
                storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = if (System.getenv("ANDROID_KEYSTORE") != null) signingConfigs.getByName("release") else signingConfigs.getByName("debug")
        }
    }

    packaging {
        jniLibs.useLegacyPackaging = false
    }
}
