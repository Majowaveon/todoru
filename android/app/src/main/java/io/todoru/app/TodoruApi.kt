package io.todoru.app

import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.security.KeyStore
import java.security.cert.CertificateFactory
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

object TodoruApi {

    private val jsonMedia = "application/json; charset=utf-8".toMediaType()

    private fun buildClient(caPem: String): OkHttpClient {
        val builder = OkHttpClient.Builder()
            .connectTimeout(8, TimeUnit.SECONDS)
            .readTimeout(12, TimeUnit.SECONDS)

        if (caPem.isNotBlank()) {
            val cf = CertificateFactory.getInstance("X.509")
            val certs = cf.generateCertificates(ByteArrayInputStream(caPem.toByteArray()))
            val ks = KeyStore.getInstance(KeyStore.getDefaultType()).apply { load(null, null) }
            var i = 0
            for (c in certs) {
                ks.setCertificateEntry("custom_ca_${i++}", c)
            }
            val tmf = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).apply {
                init(ks)
            }
            val tm = tmf.trustManagers.filterIsInstance<X509TrustManager>().first()
            val ssl = SSLContext.getInstance("TLS").apply { init(null, arrayOf(tm), null) }
            builder.sslSocketFactory(ssl.socketFactory, tm)
        }
        return builder.build()
    }

    fun syncAll(store: TodoruStore): Boolean {
        val cfg = store.loadConfig() ?: run {
            store.setOffline(true)
            return false
        }
        return try {
            val client = buildClient(cfg.caPem)
            if (!flushOutbox(client, cfg, store)) {
                store.setOffline(true)
                return false
            }
            val ok = deltaSync(client, cfg, store)
            store.setOffline(!ok)
            ok
        } catch (_: Exception) {
            store.setOffline(true)
            false
        }
    }

    private fun flushOutbox(client: OkHttpClient, cfg: ConnectionConfig, store: TodoruStore): Boolean {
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

                else -> {
                    store.popOutbox(entry.seq)
                    continue
                }
            }

            client.newCall(req).execute().use { resp ->
                if (resp.isSuccessful || resp.code == 404 || resp.code == 400) {
                    if (resp.isSuccessful && entry.op != "delete") {
                        val text = resp.body?.string().orEmpty()
                        if (text.isNotEmpty()) {
                            parseTodo(JSONObject(text))?.let { store.upsertTodo(it) }
                        }
                    }
                    store.popOutbox(entry.seq)
                } else {
                    return false
                }
            }
        }
        return true
    }

    private fun deltaSync(client: OkHttpClient, cfg: ConnectionConfig, store: TodoruStore): Boolean {
        val since = store.lastSyncMs()
        val url = if (since != null) {
            "${cfg.serverUrl}/api/todos?since=$since&include_deleted=true"
        } else {
            "${cfg.serverUrl}/api/todos"
        }
        val req = Request.Builder()
            .url(url)
            .header("Authorization", "Bearer ${cfg.token}")
            .get()
            .build()

        client.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) return false
            val root = JSONObject(resp.body?.string().orEmpty())
            val items = root.optJSONArray("items")
            if (items != null) {
                for (i in 0 until items.length()) {
                    parseTodo(items.getJSONObject(i))?.let { store.upsertTodo(it) }
                }
            }
            val serverTime = root.optLong("server_time", System.currentTimeMillis())
            store.setLastSyncMs(serverTime)
            return true
        }
    }

    private fun parseTodo(obj: JSONObject): TodoItem? {
        val id = obj.optString("id")
        if (id.isEmpty()) return null
        return TodoItem(
            id = id,
            title = obj.optString("title", ""),
            done = obj.optBoolean("done", false),
            priority = obj.optInt("priority", 0).coerceIn(0, 2),
            sortOrder = obj.optDouble("sort_order", 0.0),
            createdAt = obj.optLong("created_at", 0L),
            updatedAt = obj.optLong("updated_at", 0L),
            deleted = obj.optBoolean("deleted", false)
        )
    }
}
