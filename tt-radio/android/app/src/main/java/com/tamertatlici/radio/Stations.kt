package com.tamertatlici.radio

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.util.Locale

data class Station(
    val id: String,
    val name: String,
    val url: String,
    val logo: String? = null,
    val country: String? = null,
    /** Other links for the same station, tried when the main one fails. */
    val alts: List<String> = emptyList(),
) {
    /** Letters shown when a station has no logo ("KISS 92.5" -> "K925"). */
    val monogram: String
        get() {
            val words = name.split(Regex("[^\\p{L}\\p{N}.]+")).filter { it.isNotEmpty() }
            if (words.size > 1 && words[1].first().isDigit()) {
                return (words[0].take(1) + words[1].filter { it.isDigit() }.take(3)).uppercase()
            }
            return words.take(2).joinToString("") { it.take(1) }.uppercase()
        }

    fun toJson(): JSONObject = JSONObject().put("id", id).put("name", name).put("url", url)
        .put("logo", logo ?: JSONObject.NULL).put("country", country ?: JSONObject.NULL)
        .put("alts", JSONArray(alts))

    companion object {
        fun from(o: JSONObject) = Station(
            id = o.getString("id"),
            name = o.getString("name"),
            url = o.getString("url"),
            logo = o.optString("logo").takeIf { it.isNotBlank() && it != "null" },
            country = o.optString("country").takeIf { it.isNotBlank() && it != "null" },
            alts = o.optJSONArray("alts")?.let { a -> (0 until a.length()).map { a.getString(it) } } ?: emptyList(),
        )
    }
}

data class Shelf(val id: String, val en: String, val tr: String, val ids: List<String>) {
    val title: String get() = tr(en, tr)
}

/** English or Turkish, following the phone's language. */
fun tr(en: String, tr: String): String = if (Locale.getDefault().language == "tr") tr else en

/** Built-in stations, the user's favorites and added stations, and directory search. */
class Library(private val context: Context) {
    val stations: List<Station>
    val shelves: List<Shelf>
    private val defaultFavorites: List<String>
    private val prefs = context.getSharedPreferences("library", Context.MODE_PRIVATE)
    private val found = HashMap<String, Station>()

    init {
        val o = JSONObject(context.assets.open("Stations.json").bufferedReader().use { it.readText() })
        val st = o.getJSONArray("stations")
        stations = (0 until st.length()).map { Station.from(st.getJSONObject(it)) }
        val fav = o.getJSONArray("favorites")
        defaultFavorites = (0 until fav.length()).map { fav.getString(it) }
        val cols = o.getJSONArray("collections")
        shelves = (0 until cols.length()).map {
            val c = cols.getJSONObject(it)
            val ids = c.getJSONArray("ids")
            Shelf(c.getString("id"), c.getString("en"), c.getString("tr"), (0 until ids.length()).map { i -> ids.getString(i) })
        }
    }

    var favorites: List<String>
        get() = prefs.getString("favorites", null)?.let { s ->
            val a = JSONArray(s); (0 until a.length()).map { a.getString(it) }
        } ?: defaultFavorites
        private set(v) { prefs.edit().putString("favorites", JSONArray(v).toString()).apply() }

    var custom: List<Station>
        get() = prefs.getString("custom", null)?.let { s ->
            val a = JSONArray(s); (0 until a.length()).map { Station.from(a.getJSONObject(it)) }
        } ?: emptyList()
        private set(v) { prefs.edit().putString("custom", JSONArray(v.map { it.toJson() }).toString()).apply() }

    fun station(id: String): Station? = stations.firstOrNull { it.id == id } ?: custom.firstOrNull { it.id == id } ?: found[id]

    fun favoriteStations(): List<Station> = favorites.mapNotNull(::station)

    fun isFavorite(s: Station) = favorites.contains(s.id)

    fun toggleFavorite(s: Station) {
        val f = favorites.toMutableList()
        if (!f.remove(s.id)) {
            if (stations.none { it.id == s.id } && custom.none { it.id == s.id }) custom = custom + s
            f.add(s.id)
        }
        favorites = f
    }

    fun add(name: String, url: String): Station? {
        val n = name.trim()
        val u = url.trim()
        if (n.isEmpty() || !(u.startsWith("http://") || u.startsWith("https://"))) return null
        val s = Station("c-${System.currentTimeMillis()}", n, u)
        custom = custom + s
        favorites = favorites + s.id
        return s
    }

    /** Searches the free Radio Browser directory (radio-browser.info). */
    suspend fun search(text: String, country: String): List<Station>? = withContext(Dispatchers.IO) {
        val q = text.trim()
        if (q.isEmpty() && country.isEmpty()) return@withContext emptyList()
        val params = buildList {
            add("hidebroken=true"); add("order=clickcount"); add("reverse=true"); add("limit=60")
            if (q.isNotEmpty()) add("name=" + URLEncoder.encode(q, "UTF-8"))
            if (country.isNotEmpty()) add("countrycode=$country")
        }.joinToString("&")
        for (host in listOf("de1.api.radio-browser.info", "fi1.api.radio-browser.info", "de2.api.radio-browser.info")) {
            try {
                val c = URL("https://$host/json/stations/search?$params").openConnection() as HttpURLConnection
                c.connectTimeout = 8000; c.readTimeout = 8000
                c.setRequestProperty("User-Agent", "Radio/1.0 (Android)")
                if (c.responseCode != 200) continue
                val a = JSONArray(c.inputStream.bufferedReader().use { it.readText() })
                val list = (0 until a.length()).mapNotNull { i ->
                    val r = a.getJSONObject(i)
                    val u = r.optString("url_resolved").ifBlank { r.optString("url") }
                    if (!u.startsWith("http")) return@mapNotNull null
                    val logo = r.optString("favicon").takeIf { it.startsWith("https://") }
                    val name = r.optString("name").trim().ifEmpty { "Radio" }
                    Station("rb-" + r.getString("stationuuid"), name, u, logo, r.optString("countrycode").ifBlank { null })
                }
                list.forEach { found[it.id] = it }
                return@withContext list
            } catch (_: Exception) {
                continue
            }
        }
        null
    }
}
