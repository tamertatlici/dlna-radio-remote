package com.tamertatlici.radio

import android.app.Application
import android.content.ComponentName
import android.os.Bundle
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionToken
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.guava.await
import kotlinx.coroutines.launch

enum class Phase { Idle, Connecting, Playing, Paused, Failed }

class RadioModel(app: Application) : AndroidViewModel(app) {
    val library = Library(app)
    private val home = HomeReceiver()
    private var controller: MediaController? = null

    var current by mutableStateOf<Station?>(null); private set
    var track by mutableStateOf<String?>(null); private set
    var phase by mutableStateOf(Phase.Idle); private set
    var message by mutableStateOf<String?>(null); private set
    var sleepEnd by mutableStateOf<Long?>(null); private set
    val favorites = mutableStateListOf<Station>()
    val results = mutableStateListOf<Station>()
    var searching by mutableStateOf(false); private set
    var searchError by mutableStateOf<String?>(null); private set

    var homeAvailable by mutableStateOf(false); private set
    val receivers = mutableStateListOf<Receiver>()
    var receiver by mutableStateOf<Receiver?>(null); private set
    var receiverStatus by mutableStateOf<ReceiverStatus?>(null); private set

    private var queue: List<Station> = emptyList()
    private var titles: Job? = null
    private var sleepJob: Job? = null
    private val prefs = app.getSharedPreferences("player", 0)

    init {
        refreshFavorites()
    }

    fun refreshFavorites() {
        favorites.clear(); favorites.addAll(library.favoriteStations())
    }

    // MARK: connection to the playback service

    fun connect() {
        if (controller != null) return
        val app = getApplication<Application>()
        val token = SessionToken(app, ComponentName(app, PlaybackService::class.java))
        viewModelScope.launch {
            val c = try { MediaController.Builder(app, token).buildAsync().await() } catch (_: Exception) { return@launch }
            controller = c
            c.addListener(listener)
            syncFromPlayer(c)
        }
        refreshHome()
    }

    fun disconnect() {
        controller?.removeListener(listener)
        controller?.release()
        controller = null
    }

    override fun onCleared() = disconnect()

    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) = syncFromPlayer(player)
        override fun onPlayerError(error: PlaybackException) {
            if (receiver == null) {
                phase = Phase.Connecting
                message = tr("Reconnecting…", "Yeniden bağlanıyor…")
            }
        }
    }

    private fun syncFromPlayer(p: Player) {
        if (receiver != null) return
        val id = p.currentMediaItem?.mediaId
        if (id != null) {
            val s = library.station(id) ?: queue.firstOrNull { it.id == id }
            if (s != null && s.id != current?.id) { current = s; track = null }
        }
        setTrack(p.mediaMetadata)
        phase = when {
            p.isPlaying -> Phase.Playing
            p.playWhenReady && (p.playbackState == Player.STATE_BUFFERING || p.playerError != null) -> Phase.Connecting
            p.playWhenReady && p.playbackState == Player.STATE_IDLE -> Phase.Connecting
            current != null && !p.playWhenReady -> Phase.Paused
            else -> Phase.Idle
        }
        message = if (phase == Phase.Connecting && p.playerError != null) tr("Reconnecting…", "Yeniden bağlanıyor…") else null
    }

    private fun setTrack(m: MediaMetadata) {
        val s = current ?: return
        track = useful(m.title?.toString(), s)
    }

    private fun useful(raw: String?, s: Station): String? {
        var t = raw?.trim().orEmpty()
        // Turkish Shoutcast servers often send Latin-5 text that arrives as Latin-1.
        if (s.country == "TR") t = t.map { mapOf('Ð' to 'Ğ', 'Ý' to 'İ', 'Þ' to 'Ş', 'ð' to 'ğ', 'ý' to 'ı', 'þ' to 'ş')[it] ?: it }.joinToString("")
        val norm = { x: String -> x.lowercase().filter { it.isLetterOrDigit() } }
        val n = norm(t); val sn = norm(s.name)
        if (t.isEmpty() || n.isEmpty() || n.contains(sn) || sn.contains(n) || Regex("^\\d+\\s*-\\s*\\d+$").matches(t) || t.contains("nrjaudio_")) return null
        return t
    }

    // MARK: playing

    fun play(s: Station, list: List<Station>? = null) {
        if (list != null) queue = list
        if (queue.none { it.id == s.id }) queue = listOf(s)
        current = s
        track = null
        message = null
        val r = receiver
        if (r != null) {
            controller?.pause()
            phase = Phase.Connecting
            viewModelScope.launch {
                try {
                    home.play(r, s)
                    if (current?.id == s.id) { phase = Phase.Playing; pollTitles(s) }
                    receiverStatus = home.status(r)
                } catch (e: Exception) {
                    if (current?.id == s.id) { phase = Phase.Failed; message = home.describe(r, e) }
                }
            }
            return
        }
        val c = controller ?: return
        phase = Phase.Connecting
        c.setMediaItems(queue.map(PlaybackService::item), queue.indexOfFirst { it.id == s.id }.coerceAtLeast(0), 0)
        c.prepare()
        c.play()
    }

    fun toggle() {
        val s = current ?: favorites.firstOrNull()?.let { play(it, favorites.toList()); return } ?: return
        val r = receiver
        if (r != null) {
            if (phase == Phase.Playing || phase == Phase.Connecting) {
                phase = Phase.Paused
                viewModelScope.launch { try { home.stop(r) } catch (_: Exception) {} }
            } else play(s)
            return
        }
        val c = controller ?: return
        if (c.isPlaying || c.playWhenReady) c.pause()
        else if (c.mediaItemCount == 0 || c.playerError != null) play(s)
        else { c.seekToDefaultPosition(); c.prepare(); c.play() }
    }

    fun step(dir: Int) {
        val list = queue.ifEmpty { listOfNotNull(current) }
        if (list.isEmpty()) return
        val i = list.indexOfFirst { it.id == current?.id }
        play(list[((i + dir) % list.size + list.size) % list.size])
    }

    private fun pollTitles(s: Station) {
        titles?.cancel()
        titles = viewModelScope.launch {
            while (current?.id == s.id && phase == Phase.Playing && receiver != null) {
                track = useful(home.nowPlaying(s), s)
                delay(15_000)
            }
        }
    }

    fun sleep(minutes: Int?) {
        sleepJob?.cancel()
        sleepEnd = minutes?.let { System.currentTimeMillis() + it * 60_000L }
        controller?.sendCustomCommand(SessionCommand(PlaybackService.SLEEP, Bundle.EMPTY), Bundle().apply { putInt("minutes", minutes ?: 0) })
        if (minutes != null) sleepJob = viewModelScope.launch {
            delay(minutes * 60_000L)
            receiver?.let { r -> try { home.stop(r) } catch (_: Exception) {} }
            phase = if (current != null) Phase.Paused else Phase.Idle
            sleepEnd = null
        }
    }

    // MARK: favorites and search

    fun toggleFavorite(s: Station) { library.toggleFavorite(s); refreshFavorites() }
    fun isFavorite(s: Station) = favorites.any { it.id == s.id }

    fun add(name: String, url: String): Boolean {
        val s = library.add(name, url) ?: return false
        refreshFavorites(); play(s, favorites.toList()); return true
    }

    fun search(text: String, country: String) {
        viewModelScope.launch {
            searching = true; searchError = null
            val r = library.search(text, country)
            searching = false
            results.clear()
            if (r == null) searchError = tr("Search is unavailable. Check your connection and try again.", "Arama yapılamıyor. Bağlantınızı kontrol edip tekrar deneyin.")
            else results.addAll(r)
        }
    }

    // MARK: home receiver

    fun refreshHome() {
        viewModelScope.launch {
            homeAvailable = home.available()
            if (!homeAvailable) { if (receiver != null) receiver = null; return@launch }
            val list = try { home.known() } catch (_: Exception) { emptyList() }
            if (list.isNotEmpty()) { receivers.clear(); receivers.addAll(list) }
            val saved = prefs.getString("receiver", null)
            if (receiver == null && saved != null) receiver = receivers.firstOrNull { it.ip == saved }
            receiver?.let { receiverStatus = home.status(it) }
        }
    }

    fun findReceivers() {
        viewModelScope.launch {
            val list = try { home.discover() } catch (_: Exception) { emptyList() }
            if (list.isNotEmpty()) { receivers.clear(); receivers.addAll(list) }
        }
    }

    fun choose(r: Receiver?) {
        val wasPlaying = phase == Phase.Playing || phase == Phase.Connecting
        if (wasPlaying) {
            val old = receiver
            if (old != null) viewModelScope.launch { try { home.stop(old) } catch (_: Exception) {} } else controller?.pause()
        }
        receiver = r
        prefs.edit().putString("receiver", r?.ip).apply()
        receiverStatus = null
        if (r != null) viewModelScope.launch { receiverStatus = home.status(r) }
        val s = current
        if (wasPlaying && s != null) play(s) else if (s != null) phase = Phase.Paused
    }

    fun volume(up: Boolean) {
        val r = receiver ?: return
        viewModelScope.launch {
            try { home.volume(r, up) } catch (_: Exception) {}
            delay(300); receiverStatus = home.status(r)
        }
    }

    fun power() {
        val r = receiver ?: return
        viewModelScope.launch {
            val on = receiverStatus?.power != true
            try { home.power(r, on) } catch (_: Exception) {}
            delay(if (on) 3000 else 800); receiverStatus = home.status(r)
        }
    }
}
