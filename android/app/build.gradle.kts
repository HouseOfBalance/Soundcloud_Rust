import java.io.File

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val keystorePathEnv = System.getenv("MOTLY_KEYSTORE_PATH")?.trim()?.takeIf { it.isNotEmpty() }
val rawKeystorePassEnv = System.getenv("MOTLY_KEYSTORE_PASS")?.takeIf { it.isNotBlank() }
val keystorePassEnv = when {
    rawKeystorePassEnv != null -> rawKeystorePassEnv
    keystorePathEnv != null -> throw org.gradle.api.GradleException(
        "MOTLY_KEYSTORE_PASS must be provided when MOTLY_KEYSTORE_PATH is set."
    )
    else -> "motlyscl"
}
val keyAliasEnv = System.getenv("MOTLY_KEY_ALIAS")?.trim()?.takeIf { it.isNotEmpty() } ?: "motly"
val keyPassEnv = System.getenv("MOTLY_KEY_PASS")?.takeIf { it.isNotBlank() } ?: keystorePassEnv

val releaseKeystoreFile: File = if (keystorePathEnv != null) {
    val direct = File(keystorePathEnv)
    when {
        direct.isAbsolute -> direct
        file(keystorePathEnv).exists() -> file(keystorePathEnv)
        else -> rootProject.file(keystorePathEnv)
    }
} else {
    val localJks = file("release-keystore.jks")
    if (localJks.exists()) localJks else rootProject.file("release-keystore.jks")
}

android {
    namespace = "org.motlysuana.scl"
    compileSdk = 34

    defaultConfig {
        applicationId = "org.motlysuana.scl"
        minSdk = 24
        targetSdk = 34
        versionCode = 233
        versionName = "2.3.3"
        resourceConfigurations += listOf("en", "vi")
    }

    signingConfigs {
        if (releaseKeystoreFile.exists()) {
            create("release") {
                storeFile = releaseKeystoreFile
                storePassword = keystorePassEnv
                keyAlias = keyAliasEnv
                keyPassword = keyPassEnv
                enableV1Signing = true
                enableV2Signing = true
            }
        }
    }

    buildTypes {
        debug {
            isMinifyEnabled = false
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            signingConfig = signingConfigs.findByName("release")
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }

    splits {
        abi {
            isEnable = true
            reset()
            include("arm64-v8a", "armeabi-v7a")
            isUniversalApk = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
        resources {
            excludes += setOf(
                "META-INF/*.kotlin_module",
                "META-INF/AL2.0",
                "META-INF/LGPL2.1",
                "META-INF/LICENSE*",
                "META-INF/NOTICE*"
            )
        }
    }
}

dependencies {
    testImplementation("junit:junit:4.13.2")
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.recyclerview:recyclerview:1.3.2")
    implementation("androidx.media:media:1.7.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.8.1")
}
