plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// Generate res/raw/embedded_ca.pem & default_server_url.txt from env vars (empty if unset)
val embeddedCaFile = file("src/main/res/raw/embedded_ca.pem")
val defaultServerFile = file("src/main/res/raw/default_server_url.txt")
val generateEmbeddedCa = tasks.register("generateEmbeddedCa") {
    doLast {
        embeddedCaFile.parentFile.mkdirs()
        embeddedCaFile.writeText(System.getenv("TODORU_EMBEDDED_CA_PEM")?.trim().orEmpty())
        defaultServerFile.writeText(
            System.getenv("TODORU_DEFAULT_SERVER_URL")?.trim()?.trimEnd('/').orEmpty()
        )
    }
}

tasks.configureEach {
    if (name == "preBuild") {
        dependsOn(generateEmbeddedCa)
    }
}

android {
    namespace = "io.todoru.app"
    compileSdk = 35

    defaultConfig {
        applicationId = "io.todoru.app"
        minSdk = 26
        targetSdk = 35
        versionCode = (project.findProperty("buildCode") as String?)?.toIntOrNull() ?: 1
        versionName = (project.findProperty("buildVersion") as String?) ?: "dev"
    }

    val signStoreFile = System.getenv("SIGNING_STORE_FILE")?.takeIf { it.isNotBlank() }
    val signStorePass = System.getenv("SIGNING_STORE_PASSWORD")?.takeIf { it.isNotBlank() }
    val signKeyAlias = System.getenv("SIGNING_KEY_ALIAS")?.takeIf { it.isNotBlank() }
    val signKeyPass = System.getenv("SIGNING_KEY_PASSWORD")?.takeIf { it.isNotBlank() }
    val hasReleaseSigning = signStoreFile != null
        && signStorePass != null
        && signKeyAlias != null
        && signKeyPass != null

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = file(signStoreFile!!)
                storePassword = signStorePass
                keyAlias = signKeyAlias
                keyPassword = signKeyPass
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            signingConfig = if (hasReleaseSigning) {
                signingConfigs.getByName("release")
            } else {
                signingConfigs.getByName("debug")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.work:work-runtime-ktx:2.10.0")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
}
