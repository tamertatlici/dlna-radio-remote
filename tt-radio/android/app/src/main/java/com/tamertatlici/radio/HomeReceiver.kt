package com.tamertatlici.radio

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

data class Receiver(val ip: String, val name: String, val hasControl: Boolean)

data class ReceiverStatus(val power: Boolean?, val volume: Double?, val unit: String, val mute: Boolean?) {
    val text: String
        get() = when {
            power == false -> tr("Standby", "Beklemede")
            mute == true -> tr("Muted", "Sessiz")
            volume == null -> tr("Volume", "Ses")
            unit == "dB" -> String.format("%.1f dB", volume)
            else -> volume.toInt().toString()
        }
}

/**
 * The home receiver (Pioneer VSX-824) and other speakers, reached through the
 * radio-server on the home Linux computer. Only available on the home Wi-Fi.
 */
class HomeReceiver(private val base: String = "http://10.0.0.53:8091/api/") {

    class Failure(message: String) : Exception(message)

    suspend fun available(): Boolean = withContext(Dispatchers.IO) {
        try {
            val c = URL(base + "ping").openConnection() as HttpURLConnection
            c.connectTimeout = 1500; c.readTimeout = 1500
            c.responseCode == 200
        } catch (_: Exception) {
            false
        }
    }

    suspend fun known(): List<Receiver> = devices(call("known_devices"))
    suspend fun discover(): List<Receiver> = devices(call("discover_devices", timeout = 20_000))

    private fun devices(v: Any?): List<Receiver> {
        val a = v as? JSONArray ?: return emptyList()
        return (0 until a.length()).map {
            val d = a.getJSONObject(it)
            Receiver(d.getString("ip"), d.optString("name", d.getString("ip")), !d.isNull("control"))
        }
    }

    suspend fun status(r: Receiver): ReceiverStatus? {
        if (!r.hasControl) return null
        val o = try { call("device_status", JSONObject().put("ip", r.ip)) as? JSONObject } catch (_: Exception) { null } ?: return null
        return ReceiverStatus(
            power = if (o.isNull("power")) null else o.getBoolean("power"),
            volume = if (o.isNull("volume")) null else o.getDouble("volume"),
            unit = o.optString("volume_unit"),
            mute = if (o.isNull("mute")) null else o.getBoolean("mute"),
        )
    }

    suspend fun play(r: Receiver, s: Station) {
        call("play_on_device", JSONObject().put("ip", r.ip).put("url", s.url).put("title", s.name).put("logo", s.logo ?: ""), timeout = 45_000)
    }

    suspend fun stop(r: Receiver) { call("stop_device", JSONObject().put("ip", r.ip)) }
    suspend fun volume(r: Receiver, up: Boolean) { call("device_volume", JSONObject().put("ip", r.ip).put("up", up)) }
    suspend fun mute(r: Receiver, on: Boolean) { call("device_mute", JSONObject().put("ip", r.ip).put("on", on)) }

    /** The home server's equalizer, used when the receiver plays. */
    suspend fun setEqualizer(bass: Int, mid: Int, treble: Int) {
        call("set_eq", JSONObject().put("bass", bass).put("mid", mid).put("treble", treble), timeout = 45_000)
    }

    suspend fun power(r: Receiver, on: Boolean) { call("device_power", JSONObject().put("ip", r.ip).put("on", on)) }

    suspend fun nowPlaying(s: Station): String? =
        try { call("now_playing", JSONObject().put("url", s.url), timeout = 5000) as? String } catch (_: Exception) { null }

    /** Plain words for what went wrong. */
    fun describe(r: Receiver, e: Exception): String {
        val m = (e.message ?: "").lowercase()
        return if (listOf("route", "timed out", "timeout", "refused", "answer", "connect", "unreachable").any { m.contains(it) }) {
            tr("${r.name} is not answering; it may be off. Switch it on, or choose This phone.",
                "${r.name} yanıt vermiyor, kapalı olabilir. Açın ya da Bu telefonu seçin.")
        } else e.message ?: tr("Something went wrong.", "Bir sorun oluştu.")
    }

    private suspend fun call(cmd: String, args: JSONObject = JSONObject(), timeout: Int = 12_000): Any? = withContext(Dispatchers.IO) {
        val c = URL(base + cmd).openConnection() as HttpURLConnection
        c.connectTimeout = 3000; c.readTimeout = timeout
        c.requestMethod = "POST"
        c.doOutput = true
        c.setRequestProperty("Content-Type", "application/json")
        c.outputStream.use { it.write(args.toString().toByteArray()) }
        val body = (if (c.responseCode < 400) c.inputStream else c.errorStream).bufferedReader().use { it.readText() }
        val o = JSONObject(body)
        if (o.has("error") && !o.isNull("error")) throw Failure(o.getString("error"))
        if (o.isNull("result")) null else o.get("result")
    }
}
