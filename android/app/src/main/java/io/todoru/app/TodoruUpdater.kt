package io.todoru.app

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import android.widget.Toast
import androidx.core.content.FileProvider
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.io.IOException
import java.net.InetSocketAddress
import java.net.Proxy
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

data class ReleaseUpdate(
    val version: String,
    val assetName: String,
    val downloadUrl: String,
    val checksumsUrl: String?
)

object TodoruUpdater {
    private const val GITHUB_REPO = "Majowaveon/todoru"

    fun parseDailyVersion(raw: String): Pair<Int, Int>? {
        val cleaned = raw.trim().removePrefix("v").removePrefix("V")
        val idx = cleaned.indexOf('-')
        if (idx <= 0 || idx >= cleaned.length - 1) return null
        val day = cleaned.substring(0, idx).toIntOrNull() ?: return null
        val id = cleaned.substring(idx + 1).toIntOrNull() ?: return null
        return day to id
    }

    fun isNewerVersion(current: String, remote: String): Boolean {
        val r = parseDailyVersion(remote) ?: return false
        val c = parseDailyVersion(current) ?: return true
        return if (r.first != c.first) r.first > c.first else r.second > c.second
    }

    fun parseReleaseTagFromLocation(location: String?): String? {
        if (location.isNullOrBlank()) return null
        val marker = "/releases/tag/"
        val idx = location.lastIndexOf(marker)
        if (idx < 0) return null
        val rest = location.substring(idx + marker.length)
        val tag = rest.substringBefore('?').substringBefore('#').substringBefore('/').trim()
        return tag.takeIf { it.isNotEmpty() }
    }

    fun lookupChecksum(checksumsText: String, assetName: String): String? {
        for (line in checksumsText.lineSequence()) {
            val parts = line.trim().split(Regex("\\s+"))
            if (parts.size < 2) continue
            val hash = parts[0]
            val name = parts[1].trimStart('*')
            if (name == assetName && hash.length == 64) {
                return hash.lowercase()
            }
        }
        return null
    }

    private fun parseProxy(raw: String): Proxy? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null
        var type = Proxy.Type.HTTP
        var hostPort = trimmed
        val schemeIdx = trimmed.indexOf("://")
        if (schemeIdx > 0) {
            val scheme = trimmed.substring(0, schemeIdx).lowercase()
            if (scheme.startsWith("socks")) {
                type = Proxy.Type.SOCKS
            }
            hostPort = trimmed.substring(schemeIdx + 3)
        }
        hostPort = hostPort.substringBefore('/')
        val colonIdx = hostPort.lastIndexOf(':')
        if (colonIdx <= 0 || colonIdx >= hostPort.length - 1) return null
        val host = hostPort.substring(0, colonIdx).trim()
        val port = hostPort.substring(colonIdx + 1).toIntOrNull() ?: return null
        if (host.isEmpty() || port !in 1..65535) return null
        return Proxy(type, InetSocketAddress.createUnresolved(host, port))
    }

    /**
     * Probe `https://github.com/<repo>/releases/latest` with redirects disabled and read the tag
     * from the `Location` header. Completely avoids `api.github.com` 60 req/hr IP rate limits.
     */
    private fun fetchLatestTagWithFallback(proxyRaw: String, currentVer: String): String {
        val ua = "todoru-android/$currentVer"
        val req = Request.Builder()
            .url("https://github.com/$GITHUB_REPO/releases/latest")
            .header("User-Agent", ua)
            .get()
            .build()

        // 1) Try configured proxy first (fast 3s connect timeout)
        parseProxy(proxyRaw)?.let { proxy ->
            try {
                val proxied = OkHttpClient.Builder()
                    .proxy(proxy)
                    .followRedirects(false)
                    .followSslRedirects(false)
                    .connectTimeout(3, TimeUnit.SECONDS)
                    .readTimeout(15, TimeUnit.SECONDS)
                    .build()
                proxied.newCall(req).execute().use { resp ->
                    parseReleaseTagFromLocation(resp.header("Location"))?.let { return it }
                }
            } catch (_: Exception) {
                // Fall through to direct connection
            }
        }

        // 2) Fallback to direct connection
        val direct = OkHttpClient.Builder()
            .proxy(Proxy.NO_PROXY)
            .followRedirects(false)
            .followSslRedirects(false)
            .connectTimeout(8, TimeUnit.SECONDS)
            .readTimeout(15, TimeUnit.SECONDS)
            .build()
        direct.newCall(req).execute().use { resp ->
            parseReleaseTagFromLocation(resp.header("Location"))?.let { return it }
            throw IOException("GitHub HTTP ${resp.code}")
        }
    }

    private fun fetchBytesWithProxyFallback(
        proxyRaw: String,
        url: String,
        currentVer: String
    ): ByteArray {
        val ua = "todoru-android/$currentVer"
        val req = Request.Builder()
            .url(url)
            .header("User-Agent", ua)
            .get()
            .build()

        // 1) Try configured proxy first with fast 3s connect timeout
        parseProxy(proxyRaw)?.let { proxy ->
            try {
                val proxied = OkHttpClient.Builder()
                    .proxy(proxy)
                    .connectTimeout(3, TimeUnit.SECONDS)
                    .readTimeout(90, TimeUnit.SECONDS)
                    .followRedirects(true)
                    .build()
                proxied.newCall(req).execute().use { resp ->
                    if (resp.isSuccessful) {
                        return resp.body?.bytes() ?: throw IOException("Empty response")
                    }
                }
            } catch (_: Exception) {
                // Fall through to direct connection
            }
        }

        // 2) Fallback to direct connection
        val direct = OkHttpClient.Builder()
            .proxy(Proxy.NO_PROXY)
            .connectTimeout(8, TimeUnit.SECONDS)
            .readTimeout(90, TimeUnit.SECONDS)
            .followRedirects(true)
            .build()
        direct.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) {
                throw IOException("GitHub HTTP ${resp.code}")
            }
            return resp.body?.bytes() ?: throw IOException("Empty response")
        }
    }

    fun checkLatest(currentVer: String, proxyRaw: String): ReleaseUpdate? {
        val tag = fetchLatestTagWithFallback(proxyRaw, currentVer)
        val version = tag.trim().removePrefix("v").removePrefix("V")
        if (!isNewerVersion(currentVer, version)) return null

        val apkName = "todoru-android-$version.apk"
        val apkUrl = "https://github.com/$GITHUB_REPO/releases/download/$tag/$apkName"
        val checksumsUrl = "https://github.com/$GITHUB_REPO/releases/download/$tag/checksums.txt"

        return ReleaseUpdate(
            version = version,
            assetName = apkName,
            downloadUrl = apkUrl,
            checksumsUrl = checksumsUrl
        )
    }

    fun downloadAndVerify(
        context: Context,
        info: ReleaseUpdate,
        proxyRaw: String,
        currentVer: String
    ): File {
        val target = File(context.cacheDir, "todoru-update-${info.version}.apk")
        // Reuse already-verified cached APK if present and valid
        var expectedSha: String? = null
        if (!info.checksumsUrl.isNullOrEmpty()) {
            try {
                val csText = fetchBytesWithProxyFallback(proxyRaw, info.checksumsUrl, currentVer)
                    .toString(Charsets.UTF_8)
                expectedSha = lookupChecksum(csText, info.assetName)
            } catch (_: Exception) {
            }
        }
        if (target.exists() && target.length() > 100_000L) {
            if (expectedSha == null || sha256Hex(target.readBytes()) == expectedSha) {
                return target
            }
        }

        val apkBytes = fetchBytesWithProxyFallback(proxyRaw, info.downloadUrl, currentVer)
        if (apkBytes.size < 100_000) {
            throw IOException("安装包大小异常")
        }
        if (expectedSha != null) {
            val actual = sha256Hex(apkBytes)
            if (actual != expectedSha) {
                throw IOException("SHA-256 校验失败")
            }
        }

        // Remove stale cached APKs
        context.cacheDir.listFiles()?.forEach { f ->
            if (f.name.startsWith("todoru-update-") && f.name.endsWith(".apk") && f != target) {
                f.delete()
            }
        }

        val tmp = File(context.cacheDir, "todoru-update.apk.tmp")
        tmp.writeBytes(apkBytes)
        if (target.exists()) target.delete()
        if (!tmp.renameTo(target)) {
            target.writeBytes(apkBytes)
            tmp.delete()
        }
        return target
    }

    fun installApk(activity: Activity, apkFile: File): Boolean {
        if (!activity.packageManager.canRequestPackageInstalls()) {
            Toast.makeText(activity, "请允许安装更新包后再次点击安装", Toast.LENGTH_SHORT).show()
            val intent = Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:${activity.packageName}")
            )
            activity.startActivity(intent)
            return false
        }
        val uri = FileProvider.getUriForFile(
            activity,
            "${activity.packageName}.fileprovider",
            apkFile
        )
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        activity.startActivity(intent)
        return true
    }

    private fun sha256Hex(bytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
        val sb = StringBuilder(digest.size * 2)
        for (b in digest) {
            sb.append(String.format("%02x", b))
        }
        return sb.toString()
    }
}
