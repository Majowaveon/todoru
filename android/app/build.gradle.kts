import groovy.json.JsonSlurper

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

// Generate Kotlin Design Tokens from repo-root design/theme-tokens.json (SSOT shared with desktop)
val tokensJsonFile = rootProject.file("../design/theme-tokens.json")
val generatedTokensDir = layout.buildDirectory.dir("generated/source/todoruTokens/kotlin")

val generateThemeTokens = tasks.register("generateThemeTokens") {
    inputs.file(tokensJsonFile)
    outputs.dir(generatedTokensDir)
    doLast {
        fun cssHexToArgbLiteral(hexRaw: String): String {
            val h = hexRaw.trim().removePrefix("#").uppercase()
            val argb = when (h.length) {
                6 -> "FF$h"
                8 -> h.substring(6, 8) + h.substring(0, 6) // CSS #RRGGBBAA -> Android #AARRGGBB
                else -> error("Unsupported color hex `$hexRaw` in theme-tokens.json")
            }
            return "0x${argb}.toInt()"
        }

        @Suppress("UNCHECKED_CAST")
        val root = JsonSlurper().parse(tokensJsonFile) as Map<String, Any>
        @Suppress("UNCHECKED_CAST")
        val defaults = root["defaults"] as Map<String, Any>
        @Suppress("UNCHECKED_CAST")
        val geom = root["geometry"] as Map<String, Any>
        @Suppress("UNCHECKED_CAST")
        val sem = root["semantic"] as Map<String, Any>
        @Suppress("UNCHECKED_CAST")
        val bases = root["bases"] as Map<String, Any>
        @Suppress("UNCHECKED_CAST")
        val dark = bases["dark"] as Map<String, Any>
        @Suppress("UNCHECKED_CAST")
        val light = bases["light"] as Map<String, Any>
        @Suppress("UNCHECKED_CAST")
        val accents = root["accents"] as List<Map<String, Any>>

        val defaultDark = (defaults["mode"]?.toString() ?: "dark") != "light"
        val defaultAccentStr = defaults["accent"]?.toString() ?: "yellow"
        val defaultAccentId = accents.indexOfFirst { it["id"]?.toString() == defaultAccentStr }.coerceAtLeast(0)
        val defaultOpacityPct = (defaults["opacity_pct"] as? Number)?.toInt()?.coerceIn(0, 100) ?: 100
        val defaultShowDecor = (defaults["show_decor"] as? Boolean) ?: false

        fun baseBlock(name: String, m: Map<String, Any>): String {
            fun c(k: String) = cssHexToArgbLiteral(m[k]?.toString() ?: error("Missing base.$k"))
            return """
    val $name = BaseTokens(
        bg = ${c("bg")},
        bgSolid = ${c("bg_solid")},
        surface1 = ${c("surface_1")},
        surface2 = ${c("surface_2")},
        inputBg = ${c("input_bg")},
        menuBg = ${c("menu_bg")},
        rowHover = ${c("row_hover")},
        rowEditing = ${c("row_editing")},
        border = ${c("border")},
        borderSubtle = ${c("border_subtle")},
        borderStrong = ${c("border_strong")},
        corner = ${c("corner")},
        text = ${c("text")},
        textMuted = ${c("text_muted")},
        textDim = ${c("text_dim")},
        textDone = ${c("text_done")},
        textDeleted = ${c("text_deleted")},
        guideLine = ${c("guide_line")},
        hazardAlt = ${c("hazard_alt")},
        cyan = ${c("cyan")},
        cyanSoft = ${c("cyan_soft")},
        cyanBorder = ${c("cyan_border")}
    )
""".trimEnd()
        }

        val accentsCode = accents.joinToString(",\n") { a ->
            fun c(k: String) = cssHexToArgbLiteral(a[k]?.toString() ?: error("Missing accent.$k"))
            val id = a["id"].toString()
            val label = a["label"].toString()
            """        AccentTokens(
            id = "$id",
            label = "$label",
            fill = ${c("fill")},
            onFill = ${c("on_fill")},
            inkDark = ${c("ink_dark")},
            inkLight = ${c("ink_light")},
            borderDark = ${c("border_dark")},
            borderLight = ${c("border_light")},
            softDark = ${c("soft_dark")},
            softLight = ${c("soft_light")}
        )"""
        }

        fun s(k: String) = cssHexToArgbLiteral(sem[k]?.toString() ?: error("Missing semantic.$k"))
        fun g(k: String, fallback: Float) = (geom[k] as? Number)?.toFloat() ?: fallback

        val outFile = generatedTokensDir.get().file("io/todoru/app/TodoruThemeTokens.kt").asFile
        outFile.parentFile.mkdirs()
        outFile.writeText(
            """
// AUTO-GENERATED from design/theme-tokens.json by android/app/build.gradle.kts
// Do not edit directly; update design/theme-tokens.json instead.
package io.todoru.app

object TodoruThemeTokens {
    const val DEFAULT_IS_DARK: Boolean = $defaultDark
    const val DEFAULT_ACCENT_ID: Int = $defaultAccentId
    const val DEFAULT_OPACITY_PCT: Int = $defaultOpacityPct
    const val DEFAULT_SHOW_DECOR: Boolean = $defaultShowDecor

    const val RADIUS_NONE_DP: Float = ${g("radius_none", 0f)}f
    const val RADIUS_MICRO_DP: Float = ${g("radius_micro", 1f)}f
    const val CHAMFER_SM_DP: Float = ${g("chamfer_sm", 5f)}f
    const val CHAMFER_MD_DP: Float = ${g("chamfer_md", 8f)}f
    const val BORDER_WIDTH_DP: Float = ${g("border_width", 1f)}f

    const val PRIO_HIGH: Int = ${s("prio_high")}
    const val PRIO_HIGH_BG: Int = ${s("prio_high_bg")}
    const val PRIO_HIGH_HOVER: Int = ${s("prio_high_hover")}
    const val PRIO_URGENT: Int = ${s("prio_urgent")}
    const val PRIO_URGENT_BG: Int = ${s("prio_urgent_bg")}
    const val PRIO_URGENT_HOVER: Int = ${s("prio_urgent_hover")}
    const val PRIO_URGENT_BORDER: Int = ${s("prio_urgent_border")}
    const val SCRIM: Int = ${s("scrim")}

    data class BaseTokens(
        val bg: Int,
        val bgSolid: Int,
        val surface1: Int,
        val surface2: Int,
        val inputBg: Int,
        val menuBg: Int,
        val rowHover: Int,
        val rowEditing: Int,
        val border: Int,
        val borderSubtle: Int,
        val borderStrong: Int,
        val corner: Int,
        val text: Int,
        val textMuted: Int,
        val textDim: Int,
        val textDone: Int,
        val textDeleted: Int,
        val guideLine: Int,
        val hazardAlt: Int,
        val cyan: Int,
        val cyanSoft: Int,
        val cyanBorder: Int
    )

    data class AccentTokens(
        val id: String,
        val label: String,
        val fill: Int,
        val onFill: Int,
        val inkDark: Int,
        val inkLight: Int,
        val borderDark: Int,
        val borderLight: Int,
        val softDark: Int,
        val softLight: Int
    )
${baseBlock("DARK", dark)}
${baseBlock("LIGHT", light)}

    val ACCENTS: List<AccentTokens> = listOf(
$accentsCode
    )

    data class ResolvedTheme(
        val isDark: Boolean,
        val accentId: Int,
        val opacityPct: Int,
        val showDecor: Boolean,
        val bg: Int,
        val bgSolid: Int,
        val surface1: Int,
        val surface2: Int,
        val inputBg: Int,
        val menuBg: Int,
        val rowHover: Int,
        val rowEditing: Int,
        val border: Int,
        val borderSubtle: Int,
        val borderStrong: Int,
        val corner: Int,
        val text: Int,
        val textMuted: Int,
        val textDim: Int,
        val textDone: Int,
        val textDeleted: Int,
        val guideLine: Int,
        val cyan: Int,
        val cyanSoft: Int,
        val cyanBorder: Int,
        val accent: Int,
        val onAccent: Int,
        val accentInk: Int,
        val accentBorder: Int,
        val accentSoft: Int
    )

    fun withAlphaPct(color: Int, pct: Int): Int {
        val clamped = pct.coerceIn(0, 100)
        val a = (clamped * 255 + 50) / 100
        return (color and 0x00FFFFFF) or (a shl 24)
    }

    fun resolve(
        isDark: Boolean = DEFAULT_IS_DARK,
        accentId: Int = DEFAULT_ACCENT_ID,
        opacityPct: Int = 100,
        showDecor: Boolean = DEFAULT_SHOW_DECOR
    ): ResolvedTheme {
        val base = if (isDark) DARK else LIGHT
        val idx = accentId.coerceIn(0, ACCENTS.lastIndex)
        val ac = ACCENTS[idx]
        val pct = opacityPct.coerceIn(0, 100)
        return ResolvedTheme(
            isDark = isDark,
            accentId = idx,
            opacityPct = pct,
            showDecor = showDecor,
            bg = withAlphaPct(base.bg, pct),
            bgSolid = base.bgSolid,
            surface1 = withAlphaPct(base.surface1, pct),
            surface2 = withAlphaPct(base.surface2, pct),
            inputBg = withAlphaPct(base.inputBg, pct),
            menuBg = base.menuBg,
            rowHover = base.rowHover,
            rowEditing = base.rowEditing,
            border = base.border,
            borderSubtle = base.borderSubtle,
            borderStrong = base.borderStrong,
            corner = base.corner,
            text = base.text,
            textMuted = base.textMuted,
            textDim = base.textDim,
            textDone = base.textDone,
            textDeleted = base.textDeleted,
            guideLine = base.guideLine,
            cyan = base.cyan,
            cyanSoft = base.cyanSoft,
            cyanBorder = base.cyanBorder,
            accent = ac.fill,
            onAccent = ac.onFill,
            accentInk = if (isDark) ac.inkDark else ac.inkLight,
            accentBorder = if (isDark) ac.borderDark else ac.borderLight,
            accentSoft = if (isDark) ac.softDark else ac.softLight
        )
    }
}
""".trimStart()
        )
    }
}

tasks.configureEach {
    if (name == "preBuild") {
        dependsOn(generateEmbeddedCa, generateThemeTokens)
    }
}

android {
    namespace = "io.todoru.app"
    compileSdk = 35

    sourceSets {
        getByName("main") {
            java.srcDir(generatedTokensDir)
        }
    }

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
