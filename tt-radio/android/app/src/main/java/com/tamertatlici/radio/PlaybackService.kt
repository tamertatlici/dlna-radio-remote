package com.tamertatlici.radio

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.media.audiofx.Equalizer
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.Util
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionResult
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import org.json.JSONArray
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import kotlin.concurrent.thread

/**
 * Plays stations in the background with the screen off. Android sends the sound to
 * whatever is connected (speaker, headphones, the car over Bluetooth) and shows the
 * station in the notification, on the lock screen and on the car's display.
 * Headset and steering wheel buttons step through the station list.
 *
 * Weak connections: after the buffer runs dry, playback waits until 8 seconds are
 * buffered again, so the next short dropout plays from that cushion. A stall that
 * lasts too long, or a failing stream, reconnects with growing pauses and moves on
 * to the station's backup links. With no connection at all it waits for one.
 */
class PlaybackService : MediaSessionService() {
    private var session: MediaSession? = null
    private lateinit var player: ExoPlayer
    private val handler = Handler(Looper.getMainLooper())
    private val sleepStop = Runnable { session?.player?.pause() }
    private var equalizer: Equalizer? = null
    private var eqLevels = intArrayOf(0, 0, 0)
    private val prefs by lazy { getSharedPreferences("player", Context.MODE_PRIVATE) }

    // Links for the current station and where we are among them.
    private var linkStation: String? = null
    private var links = mutableListOf<String>()
    private var linkIndex = 0
    private var linkFailures = 0
    private var attempts = 0
    private var backupsAsked = false
    private var bufferingSince = 0L
    private var networkUp = true
    private var waitingForNetwork = false
    private var retryPending: Runnable? = null
    private var connectivity: ConnectivityManager? = null

    override fun onCreate() {
        super.onCreate()
        val http = DefaultHttpDataSource.Factory()
            .setUserAgent("Radio/1.0 (Android)")
            .setAllowCrossProtocolRedirects(true)
            .setConnectTimeoutMs(12_000)
            .setReadTimeoutMs(15_000)
        player = ExoPlayer.Builder(this)
            .setMediaSourceFactory(DefaultMediaSourceFactory(this).setDataSourceFactory(http))
            .setAudioAttributes(
                AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(),
                true,
            )
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            // Buffer up to a minute ahead where the stream allows it (HLS); start fast,
            // but after a dropout wait for an 8-second cushion before playing again.
            .setLoadControl(DefaultLoadControl.Builder().setBufferDurationsMs(30_000, 60_000, 2_000, 8_000).build())
            .build()
        player.repeatMode = Player.REPEAT_MODE_ALL

        // The equalizer works on the player's own audio session, whatever the stream format.
        eqLevels = intArrayOf(prefs.getInt("eq_bass", 0), prefs.getInt("eq_mid", 0), prefs.getInt("eq_treble", 0))
        val audioSession = Util.generateAudioSessionIdV21(this)
        player.audioSessionId = audioSession
        equalizer = try { Equalizer(0, audioSession) } catch (_: Exception) { null }
        applyEqualizer()

        player.addListener(object : Player.Listener {
            override fun onPlayerError(error: PlaybackException) = failed(error)
            override fun onIsPlayingChanged(isPlaying: Boolean) {
                if (isPlaying) {
                    attempts = 0
                    linkFailures = 0
                    waitingForNetwork = false
                    publishState()
                }
            }
            override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
                // The listener pressed play: start counting retries afresh.
                if (playWhenReady && reason == Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST) {
                    attempts = 0
                    linkFailures = 0
                } else if (!playWhenReady) {
                    cancelRetry()
                    waitingForNetwork = false
                    publishState()
                }
            }
            override fun onPlaybackStateChanged(state: Int) {
                bufferingSince = if (state == Player.STATE_BUFFERING) System.currentTimeMillis() else 0L
            }
            override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) = resetLinks(mediaItem)
        })
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        session = MediaSession.Builder(this, player)
            .setSessionActivity(open)
            .setCallback(Callback())
            .build()
        watchNetwork()
        handler.postDelayed(stallWatch, 3_000)
    }

    // MARK: weak connections

    /** A stall with no error that goes on for 20 seconds is treated as a failure. */
    private val stallWatch = object : Runnable {
        override fun run() {
            if (player.playWhenReady && player.playbackState == Player.STATE_BUFFERING && bufferingSince > 0 &&
                System.currentTimeMillis() - bufferingSince > 20_000
            ) {
                bufferingSince = 0L
                failed(null)
            }
            handler.postDelayed(this, 3_000)
        }
    }

    private fun resetLinks(item: MediaItem?) {
        val id = item?.mediaId ?: return
        if (id == linkStation) return
        linkStation = id
        val main = item.requestMetadata.mediaUri?.toString() ?: item.localConfiguration?.uri?.toString() ?: ""
        val alts = item.mediaMetadata.extras?.getStringArrayList("alts").orEmpty()
        links = (listOf(main) + alts).filter { it.startsWith("http") }.distinct().toMutableList()
        linkIndex = 0
        linkFailures = 0
        attempts = 0
        backupsAsked = false
        cancelRetry()
        publishState()
    }

    private fun failed(error: PlaybackException?) {
        resetLinks(player.currentMediaItem)
        if (!player.playWhenReady && error == null) return
        cancelRetry()
        if (!networkUp) {
            // No connection at all: wait for one instead of using up the retries.
            waitingForNetwork = true
            publishState()
            return
        }
        attempts++
        linkFailures++
        if (attempts > 12) {
            player.stop()
            publishState()
            return
        }
        val delay = minOf(15_000L, 1_000L shl (linkFailures - 1).coerceIn(0, 4))
        val retry = Runnable {
            retryPending = null
            if (linkFailures >= 2) nextLink { restart() } else restart()
        }
        retryPending = retry
        handler.postDelayed(retry, delay)
        publishState()
    }

    private fun cancelRetry() {
        retryPending?.let(handler::removeCallbacks)
        retryPending = null
    }

    /** Starts the current station again, on the link we are at now. */
    private fun restart() {
        val item = player.currentMediaItem ?: return
        val link = links.getOrNull(linkIndex) ?: return
        val current = item.localConfiguration?.uri?.toString()
        if (current != link) {
            val replacement = item.buildUpon().setUri(link)
                .setMimeType(if (link.contains(".m3u8")) MimeTypes.APPLICATION_M3U8 else null)
                .build()
            player.replaceMediaItem(player.currentMediaItemIndex, replacement)
        }
        if (player.playbackState == Player.STATE_IDLE || player.playerError != null) player.prepare()
        else player.seekToDefaultPosition()
        player.play()
        publishState()
    }

    /** Moves to the next link, asking the station directory for more when the known ones run out. */
    private fun nextLink(then: () -> Unit) {
        val name = player.currentMediaItem?.mediaMetadata?.station?.toString()
        val country = player.currentMediaItem?.mediaMetadata?.extras?.getString("country")
        val forStation = linkStation
        if (linkIndex + 1 >= links.size && !backupsAsked && name != null) {
            backupsAsked = true
            thread(name = "radio-backups") {
                val more = findBackups(name, country)
                handler.post {
                    if (linkStation == forStation) {
                        more.filter { it !in links }.forEach { links.add(it) }
                        advance()
                    }
                    then()
                }
            }
            return
        }
        advance()
        then()
    }

    private fun advance() {
        if (links.size > 1) {
            linkIndex = (linkIndex + 1) % links.size
            linkFailures = 0
        }
    }

    private fun findBackups(name: String, country: String?): List<String> {
        val q = "name=" + URLEncoder.encode(name, "UTF-8") + "&nameExact=true&hidebroken=true&order=votes&reverse=true&limit=10"
        for (host in listOf("de1.api.radio-browser.info", "fi1.api.radio-browser.info", "de2.api.radio-browser.info")) {
            try {
                val c = URL("https://$host/json/stations/search?$q").openConnection() as HttpURLConnection
                c.connectTimeout = 6000; c.readTimeout = 6000
                c.setRequestProperty("User-Agent", "Radio/1.0 (Android)")
                if (c.responseCode != 200) continue
                val a = JSONArray(c.inputStream.bufferedReader().use { it.readText() })
                val out = mutableListOf<String>()
                for (i in 0 until a.length()) {
                    val r = a.getJSONObject(i)
                    val cc = r.optString("countrycode")
                    if (country != null && cc.isNotEmpty() && cc != country) continue
                    for (u in listOf(r.optString("url_resolved"), r.optString("url"))) {
                        if (u.startsWith("http") && u !in out) out.add(u)
                    }
                }
                return out
            } catch (_: Exception) {
                continue
            }
        }
        return emptyList()
    }

    private fun watchNetwork() {
        val cm = getSystemService(ConnectivityManager::class.java) ?: return
        connectivity = cm
        networkUp = cm.activeNetwork != null
        cm.registerDefaultNetworkCallback(networkCallback)
    }

    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            handler.post {
                val wasDown = !networkUp
                networkUp = true
                // Back online (or moved between Wi-Fi and mobile data): pick the stream up again.
                if (player.playWhenReady && (waitingForNetwork || wasDown || player.playerError != null)) {
                    waitingForNetwork = false
                    attempts = 0
                    linkFailures = 0
                    cancelRetry()
                    restart()
                }
            }
        }

        override fun onLost(network: Network) {
            handler.post { networkUp = connectivity?.activeNetwork != null }
        }

        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
            handler.post { networkUp = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) }
        }
    }

    /** Tells the app what is going on behind the scenes (backup link, waiting for a connection). */
    private fun publishState() {
        session?.setSessionExtras(Bundle().apply {
            putBoolean("backup", linkIndex > 0)
            putBoolean("waitingForNetwork", waitingForNetwork)
            putBoolean("gaveUp", attempts > 12)
            putBoolean("reconnecting", retryPending != null)
            putBoolean("eqOk", equalizer != null)
        })
    }

    // MARK: equalizer

    private fun applyEqualizer() {
        val eq = equalizer ?: return
        try {
            val flat = eqLevels.all { it == 0 }
            eq.enabled = !flat
            if (flat) return
            val range = eq.bandLevelRange
            // Leave headroom for boosts so loud passages do not clip.
            val headroom = (eqLevels.maxOrNull() ?: 0).coerceAtLeast(0) * 60
            for (b in 0 until eq.numberOfBands) {
                val hz = eq.getCenterFreq(b.toShort()) / 1000
                val db = when {
                    hz < 300 -> eqLevels[0]
                    hz > 3500 -> eqLevels[2]
                    else -> eqLevels[1]
                }
                val level = (db * 100 - headroom).coerceIn(range[0].toInt(), range[1].toInt())
                eq.setBandLevel(b.toShort(), level.toShort())
            }
        } catch (_: Exception) {
        }
    }

    private inner class Callback : MediaSession.Callback {
        override fun onConnect(session: MediaSession, controller: MediaSession.ControllerInfo): MediaSession.ConnectionResult {
            val commands = MediaSession.ConnectionResult.DEFAULT_SESSION_COMMANDS.buildUpon()
                .add(SessionCommand(SLEEP, Bundle.EMPTY))
                .add(SessionCommand(EQ, Bundle.EMPTY))
                .build()
            return MediaSession.ConnectionResult.AcceptedResultBuilder(session).setAvailableSessionCommands(commands).build()
        }

        override fun onPostConnect(session: MediaSession, controller: MediaSession.ControllerInfo) = publishState()

        override fun onCustomCommand(
            session: MediaSession, controller: MediaSession.ControllerInfo, customCommand: SessionCommand, args: Bundle,
        ): ListenableFuture<SessionResult> {
            when (customCommand.customAction) {
                SLEEP -> {
                    handler.removeCallbacks(sleepStop)
                    val minutes = args.getInt("minutes", 0)
                    if (minutes > 0) handler.postDelayed(sleepStop, minutes * 60_000L)
                }
                EQ -> {
                    eqLevels = intArrayOf(
                        args.getInt("bass").coerceIn(-12, 12), args.getInt("mid").coerceIn(-12, 12), args.getInt("treble").coerceIn(-12, 12),
                    )
                    prefs.edit().putInt("eq_bass", eqLevels[0]).putInt("eq_mid", eqLevels[1]).putInt("eq_treble", eqLevels[2]).apply()
                    applyEqualizer()
                }
            }
            return Futures.immediateFuture(SessionResult(SessionResult.RESULT_SUCCESS))
        }

        // Items arriving from a controller only carry ids and links; rebuild them fully.
        override fun onAddMediaItems(
            mediaSession: MediaSession, controller: MediaSession.ControllerInfo, mediaItems: MutableList<MediaItem>,
        ): ListenableFuture<MutableList<MediaItem>> =
            Futures.immediateFuture(
                mediaItems.map {
                    val uri = it.requestMetadata.mediaUri ?: it.localConfiguration?.uri
                    it.buildUpon().setUri(uri)
                        .setMimeType(if (uri?.toString()?.contains(".m3u8") == true) MimeTypes.APPLICATION_M3U8 else null)
                        .build()
                }.toMutableList(),
            )
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        val p = session?.player
        if (p == null || !p.playWhenReady || p.mediaItemCount == 0) stopSelf()
    }

    override fun onDestroy() {
        handler.removeCallbacksAndMessages(null)
        try { connectivity?.unregisterNetworkCallback(networkCallback) } catch (_: Exception) {}
        equalizer?.release()
        equalizer = null
        session?.run {
            player.release()
            release()
        }
        session = null
        super.onDestroy()
    }

    companion object {
        const val SLEEP = "radio.sleep"
        const val EQ = "radio.eq"

        fun item(s: Station): MediaItem {
            val uri = Uri.parse(s.url)
            return MediaItem.Builder()
                .setMediaId(s.id)
                .setUri(uri)
                .setRequestMetadata(MediaItem.RequestMetadata.Builder().setMediaUri(uri).build())
                .apply { if (s.url.contains(".m3u8")) setMimeType(MimeTypes.APPLICATION_M3U8) }
                .setMediaMetadata(
                    MediaMetadata.Builder()
                        .setTitle(s.name)
                        .setStation(s.name)
                        .setArtworkUri(s.logo?.let(Uri::parse))
                        .setIsPlayable(true)
                        .setIsBrowsable(false)
                        .setMediaType(MediaMetadata.MEDIA_TYPE_RADIO_STATION)
                        .setExtras(Bundle().apply {
                            putStringArrayList("alts", ArrayList(s.alts))
                            s.country?.let { putString("country", it) }
                        })
                        .build(),
                )
                .build()
        }
    }
}
