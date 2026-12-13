package io.todoru.app

import android.content.Context
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.net.ConnectException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.security.KeyStore
import java.security.cert.CertificateException
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

data class SyncResult(val ok: Boolean, val reason: String = "")

object TodoruApi {

    private val jsonMedia = "application/json; charset=utf-8".toMediaType()

    private fun readEmbeddedCaPem(context: Context): String {
        return try {
            context.resources.openRawResource(R.raw.embedded_ca).bufferedReader().use { it.readText() }.trim()
        } catch (_: Exception) {
            ""
        }
    }

    fun defaultServerUrl(context: Context): String {
        return try {
            context.resources.openRawResource(R.raw.default_server_url)
                .bufferedReader().use { it.readText() }.trim().trimEnd('/')
        } catch (_: Exception) {
            ""
        }
    }

    private fun bootstrapIfNeeded(context: Context, store: TodoruStore): SyncResult? {
        if (store.loadConfig() != null) return null
        val server = defaultServerUrl(context)
        if (server.isEmpty()) {
            store.setSyncStatus(false, "未配置 Token")
            return SyncResult(false, "未配置 Token")
        }
        return try {
            val client = buildClient(context, "")
            val body = JSONObject().apply { put("label", "android") }.toString()
            val req = Request.Builder()
                .url("$server/api/bootstrap")
                .post(body.toRequestBody(jsonMedia))
                .build()
            client.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) {
                    val err = httpErr(resp.code)
                    store.setSyncStatus(false, err)
                    return SyncResult(false, err)
                }
                val json = JSONObject(resp.body?.string().orEmpty())
                val token = json.optString("token").trim()
                if (token.isEmpty()) {
                    store.setSyncStatus(false, "服务器返回异常")
                    return SyncResult(false, "服务器返回异常")
                }
                store.saveConfig(ConnectionConfig(server, token, ""))
                null
            }
        } catch (e: Exception) {
            val msg = friendlyError(e)
            store.setSyncStatus(false, msg)
            SyncResult(false, msg)
        }
    }

    /**
     * Combines System default CAs + build-time embedded CA + optional user CA PEM.
     * Always enforces full strict TLS verification.
     */
    private fun buildClient(context: Context, userCaPem: String): OkHttpClient {
        val builder = OkHttpClient.Builder()
            .connectTimeout(8, TimeUnit.SECONDS)
            .readTimeout(12, TimeUnit.SECONDS)

        val extraPems = listOf(readEmbeddedCaPem(context), userCaPem.trim()).filter { it.isNotBlank() }
        if (extraPems.isNotEmpty()) {
            val defaultTmf = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).apply {
                init(null as KeyStore?)
            }
            val systemTm = defaultTmf.trustManagers.filterIsInstance<X509TrustManager>().first()

            val cf = CertificateFactory.getInstance("X.509")
            val ks = KeyStore.getInstance(KeyStore.getDefaultType()).apply { load(null, null) }
            var idx = 0
            for (pem in extraPems) {
                val certs = cf.generateCertificates(ByteArrayInputStream(pem.toByteArray()))
                for (c in certs) {
                    ks.setCertificateEntry("ca_${idx++}", c)
                }
            }
            val customTmf = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).apply {
                init(ks)
            }
            val customTm = customTmf.trustManagers.filterIsInstance<X509TrustManager>().first()

            val combinedTm = object : X509TrustManager {
                override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
                    systemTm.checkClientTrusted(chain, authType)
                }

                override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
                    try {
                        customTm.checkServerTrusted(chain, authType)
                    } catch (_: CertificateException) {
                        systemTm.checkServerTrusted(chain, authType)
                    }
                }

                override fun getAcceptedIssuers(): Array<X509Certificate> =
                    systemTm.acceptedIssuers + customTm.acceptedIssuers
            }

            val ssl = SSLContext.getInstance("TLS").apply { init(null, arrayOf(combinedTm), null) }
            builder.sslSocketFactory(ssl.socketFactory, combinedTm)
        }
        return builder.build()
    }

    fun syncAll(context: Context, store: TodoruStore, forceFull: Boolean = false): SyncResult {
        store.ensureSchemaSyncVersion()
        val bootErr = bootstrapIfNeeded(context, store)
        if (bootErr != null) return bootErr
        val cfg = store.loadConfig() ?: run {
            store.setSyncStatus(false, "未配置 Token")
            return SyncResult(false, "未配置 Token")
        }
        return try {
            val client = buildClient(context, cfg.caPem)
            val flushErr = flushOutbox(client, cfg, store)
            if (flushErr != null) {
                store.setSyncStatus(false, flushErr)
                return SyncResult(false, flushErr)
            }
            val deltaErr = deltaSync(client, cfg, store, forceFull)
            if (deltaErr != null) {
                store.setSyncStatus(false, deltaErr)
                return SyncResult(false, deltaErr)
            }
            store.setSyncStatus(true, "")
            SyncResult(true, "")
        } catch (e: Exception) {
            val msg = friendlyError(e)
            store.setSyncStatus(false, msg)
            SyncResult(false, msg)
        }
    }

    private fun friendlyError(e: Exception): String = when (e) {
        is SSLHandshakeException, is CertificateException -> "TLS 证书校验失败"
        is SocketTimeoutException -> "连接超时"
        is UnknownHostException -> "域名无法解析"
        is ConnectException -> "无法连接服务器"
        else -> e.message?.take(60) ?: "网络错误"
    }

    private fun httpErr(code: Int): String = when (code) {
        401, 403 -> "Token 无效 (HTTP $code)"
        404 -> "地址路径错误 (HTTP 404)"
        in 500..599 -> "服务端异常 (HTTP $code)"
        else -> "请求失败 (HTTP $code)"
    }

    private fun flushOutbox(client: OkHttpClient, cfg: ConnectionConfig, store: TodoruStore): String? {
        for (entry in store.peekOutbox()) {
            val req = when (entry.op) {
                "create" -> Request.Builder()
                    .url("${cfg.serverUrl}/api/todos")
                    .header("Authorization", "Bearer ${cfg.token}")
                    .post(entry.payload.toString().toRequestBody(jsonMedia))
                    .build()

                "update" -> {
                    val id = entry.payload.getString("id")
                    val body = JSONObject(entry.payload.toString()).apply { remove("id") }
                    Request.Builder()
                        .url("${cfg.serverUrl}/api/todos/$id")
                        .header("Authorization", "Bearer ${cfg.token}")
                        .patch(body.toString().toRequestBody(jsonMedia))
                        .build()
                }

                "delete" -> {
                    val id = entry.payload.getString("id")
                    Request.Builder()
                        .url("${cfg.serverUrl}/api/todos/$id")
                        .header("Authorization", "Bearer ${cfg.token}")
                        .delete()
                        .build()
                }

                "page_create" -> Request.Builder()
                    .url("${cfg.serverUrl}/api/pages")
                    .header("Authorization", "Bearer ${cfg.token}")
                    .post(entry.payload.toString().toRequestBody(jsonMedia))
                    .build()

                "page_update" -> {
                    val id = entry.payload.getString("id")
                    val body = JSONObject(entry.payload.toString()).apply { remove("id") }
                    Request.Builder()
                        .url("${cfg.serverUrl}/api/pages/$id")
                        .header("Authorization", "Bearer ${cfg.token}")
                        .patch(body.toString().toRequestBody(jsonMedia))
                        .build()
                }

                "page_delete" -> {
                    val id = entry.payload.getString("id")
                    val deleteTodos = entry.payload.optBoolean("delete_todos", false)
                    val mode = if (deleteTodos) "delete_todos" else "move_to_default"
                    Request.Builder()
                        .url("${cfg.serverUrl}/api/pages/$id?mode=$mode")
                        .header("Authorization", "Bearer ${cfg.token}")
                        .delete()
                        .build()
                }

                else -> {
                    store.popOutbox(entry.seq)
                    continue
                }
            }

            client.newCall(req).execute().use { resp ->
                if (resp.isSuccessful || resp.code == 404 || resp.code == 400) {
                    if (resp.isSuccessful && entry.op != "delete" && entry.op != "page_delete") {
                        val text = resp.body?.string().orEmpty()
                        if (text.isNotEmpty()) {
                            val obj = JSONObject(text)
                            if (entry.op == "page_create" || entry.op == "page_update") {
                                parsePage(obj)?.let { store.upsertPage(it) }
                            } else {
                                parseTodo(obj)?.let { store.upsertTodo(it) }
                            }
                        }
                    }
                    store.popOutbox(entry.seq)
                } else {
                    return httpErr(resp.code)
                }
            }
        }
        return null
    }

    private fun deltaSync(
        client: OkHttpClient,
        cfg: ConnectionConfig,
        store: TodoruStore,
        forceFull: Boolean
    ): String? {
        val since = if (forceFull) null else store.lastSyncMs()
        val url = if (since != null) {
            val safeSince = (since - 60_000L).coerceAtLeast(0L)
            "${cfg.serverUrl}/api/todos?since=$safeSince&include_deleted=true"
        } else {
            "${cfg.serverUrl}/api/todos?include_deleted=true"
        }
        val req = Request.Builder()
            .url(url)
            .header("Authorization", "Bearer ${cfg.token}")
            .get()
            .build()

        client.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) return httpErr(resp.code)
            val root = JSONObject(resp.body?.string().orEmpty())
            val pages = root.optJSONArray("pages")
            if (pages != null) {
                for (i in 0 until pages.length()) {
                    parsePage(pages.getJSONObject(i))?.let { store.upsertPage(it) }
                }
            }
            val items = root.optJSONArray("items")
            if (items != null) {
                for (i in 0 until items.length()) {
                    parseTodo(items.getJSONObject(i))?.let { store.upsertTodo(it) }
                }
            }
            val serverTime = root.optLong("server_time", System.currentTimeMillis())
            store.setLastSyncMs(serverTime)
            return null
        }
    }

    private fun parsePage(obj: JSONObject): PageItem? {
        val id = obj.optString("id")
        if (id.isEmpty()) return null
        return PageItem(
            id = id,
            name = obj.optString("name", ""),
            sortOrder = obj.optDouble("sort_order", 0.0),
            createdAt = obj.optLong("created_at", 0L),
            updatedAt = obj.optLong("updated_at", 0L),
            deleted = obj.optBoolean("deleted", false)
        )
    }

    private fun parseTodo(obj: JSONObject): TodoItem? {
        val id = obj.optString("id")
        if (id.isEmpty()) return null
        val compAt = if (obj.isNull("completed_at")) null else obj.optLong("completed_at")
        val parentId = if (obj.isNull("parent_id")) null else obj.optString("parent_id", "").takeIf { it.isNotBlank() }
        val pageId = if (obj.isNull("page_id")) null else obj.optString("page_id", "").takeIf { it.isNotBlank() }
        return TodoItem(
            id = id,
            title = obj.optString("title", ""),
            done = obj.optBoolean("done", false),
            priority = obj.optInt("priority", 0).coerceIn(0, 2),
            sortOrder = obj.optDouble("sort_order", 0.0),
            createdAt = obj.optLong("created_at", 0L),
            updatedAt = obj.optLong("updated_at", 0L),
            completedAt = compAt,
            parentId = parentId,
            pageId = pageId,
            deleted = obj.optBoolean("deleted", false)
        )
    }
}
