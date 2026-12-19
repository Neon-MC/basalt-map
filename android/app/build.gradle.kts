plugins {
  id("com.android.application")
}

android {
  namespace = "io.neonmc.basaltmap"
  compileSdk = 35
  ndkVersion = "27.2.12479018"

  defaultConfig {
    applicationId = "io.neonmc.basaltmap"
    minSdk = 26
    targetSdk = 35
    versionCode = 1
    versionName = "0.1.0"

    ndk {
      abiFilters += listOf("arm64-v8a")
    }
  }

  buildTypes {
    release {
      isMinifyEnabled = false
      proguardFiles(
        getDefaultProguardFile("proguard-android-optimize.txt"),
        "proguard-rules.pro"
      )
    }
  }

  packaging {
    jniLibs {
      useLegacyPackaging = false
    }
  }
}
