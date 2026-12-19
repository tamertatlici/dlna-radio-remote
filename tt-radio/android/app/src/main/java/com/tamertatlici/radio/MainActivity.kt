package com.tamertatlici.radio

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import coil.compose.SubcomposeAsyncImage
import java.text.DateFormat
import java.util.Date

private val Night = Color(0xFF0E1430)
private val Panel = Color(0xFF171E45)
private val Teal = Color(0xFF2EC4B6)
private val Amber = Color(0xFFFFB347)
private val Ink = Color(0xFFEEF1FA)
private val Muted = Color(0xFF9AA3C7)
private val Danger = Color(0xFFFF7A7A)
private val Signal = Brush.linearGradient(listOf(Teal, Amber))

class MainActivity : ComponentActivity() {
    private val model: RadioModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            MaterialTheme(
                colorScheme = darkColorScheme(primary = Teal, secondary = Amber, background = Night, surface = Panel, onSurface = Ink, onBackground = Ink),
            ) {
                Surface(color = Night, modifier = Modifier.fillMaxSize()) { RadioScreen(model) }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        model.connect()
    }

    override fun onStop() {
        model.disconnect()
        super.onStop()
    }
}

@Composable
fun RadioScreen(m: RadioModel) {
    var tab by rememberSaveable { mutableIntStateOf(0) }
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val askNotifications = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    val play: (Station, List<Station>) -> Unit = { s, list ->
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) askNotifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        m.play(s, list)
    }

    LazyVerticalGrid(
        columns = GridCells.Adaptive(104.dp),
        modifier = Modifier.fillMaxSize().systemBarsPadding().imePadding(),
        contentPadding = PaddingValues(14.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        full { TopBar(m) }
        full { NowPlaying(m, play) }
        full {
            TabRow(selectedTabIndex = tab, containerColor = Night, contentColor = Teal) {
                listOf(tr("Favorites", "Favoriler"), tr("Explore", "Keşfet"), tr("Search", "Ara")).forEachIndexed { i, t ->
                    Tab(selected = tab == i, onClick = { tab = i }, text = { Text(t, fontWeight = FontWeight.SemiBold) })
                }
            }
        }
        when (tab) {
            0 -> if (m.favorites.isEmpty()) full {
                Text(
                    tr("No favorites yet. Find a station in Explore or Search and tap the star.",
                        "Henüz favori yok. Keşfet veya Ara'dan bir istasyon bulup yıldıza dokunun."),
                    color = Muted, textAlign = TextAlign.Center, modifier = Modifier.padding(24.dp),
                )
            } else tiles(m.favorites.toList(), m, play)
            1 -> {
                m.library.shelves.forEach { shelf ->
                    full { Text(shelf.title, fontSize = 20.sp, fontWeight = FontWeight.Bold, modifier = Modifier.padding(top = 10.dp)) }
                    tiles(shelf.ids.mapNotNull(m.library::station), m, play)
                }
                full { AddStation(m) }
            }
            else -> {
                full { SearchBox(m) }
                m.results.toList().let { list ->
                    items(list, key = { it.id }, span = { GridItemSpan(maxLineSpan) }) { s -> ResultRow(s, m) { play(s, list) } }
                }
            }
        }
    }
}

private fun LazyGridScope.full(content: @Composable () -> Unit) =
    item(span = { GridItemSpan(maxLineSpan) }) { content() }

private fun LazyGridScope.tiles(list: List<Station>, m: RadioModel, play: (Station, List<Station>) -> Unit) =
    items(list, key = { "t-" + it.id }) { s ->
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            modifier = Modifier.clip(RoundedCornerShape(16.dp)).clickable { play(s, list) },
        ) {
            Logo(s, 104.dp, Modifier.then(if (m.current?.id == s.id) Modifier.border(3.dp, Teal, RoundedCornerShape(22.dp)) else Modifier))
            Text(s.name, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 2, textAlign = TextAlign.Center,
                overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 6.dp))
        }
    }

@Composable
private fun TopBar(m: RadioModel) {
    var open by remember { mutableStateOf(false) }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Icon(Icons.Rounded.Radio, null, tint = Teal)
        Spacer(Modifier.width(8.dp))
        Text("TT Radio", fontSize = 22.sp, fontWeight = FontWeight.ExtraBold)
        Spacer(Modifier.weight(1f))
        if (m.homeAvailable) {
            Box {
                TextButton(onClick = { open = true }) {
                    Icon(if (m.receiver == null) Icons.Rounded.PhoneAndroid else Icons.Rounded.Speaker, null)
                    Spacer(Modifier.width(6.dp))
                    Text(m.receiver?.name ?: tr("This phone", "Bu telefon"), fontWeight = FontWeight.SemiBold)
                }
                DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                    DropdownMenuItem(
                        text = { Text(tr("This phone (Bluetooth, headphones)", "Bu telefon (Bluetooth, kulaklık)")) },
                        leadingIcon = { Icon(if (m.receiver == null) Icons.Rounded.Check else Icons.Rounded.PhoneAndroid, null) },
                        onClick = { open = false; m.choose(null) },
                    )
                    m.receivers.forEach { r ->
                        DropdownMenuItem(
                            text = { Text(r.name) },
                            leadingIcon = { Icon(if (m.receiver?.ip == r.ip) Icons.Rounded.Check else Icons.Rounded.Speaker, null) },
                            onClick = { open = false; m.choose(r) },
                        )
                    }
                    DropdownMenuItem(text = { Text(tr("Find receivers again", "Alıcıları yeniden ara")) }, onClick = { open = false; m.findReceivers() })
                }
            }
        }
    }
}

@Composable
private fun NowPlaying(m: RadioModel, play: (Station, List<Station>) -> Unit) {
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(28.dp)).background(Panel).padding(18.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
            Logo(m.current, 84.dp)
            Spacer(Modifier.width(16.dp))
            Column(Modifier.weight(1f)) {
                Text(m.current?.name ?: "TT Radio", fontSize = 24.sp, fontWeight = FontWeight.ExtraBold, maxLines = 2)
                m.track?.let { Text(it, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis) }
                Text(statusText(m), color = statusColor(m.phase), fontSize = 14.sp, maxLines = 3)
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(28.dp)) {
            Round(Icons.Rounded.SkipPrevious, tr("Previous station", "Önceki istasyon")) { m.step(-1) }
            Box(
                Modifier.size(78.dp).clip(CircleShape).background(Signal).clickable {
                    val s = m.current
                    if (s == null) m.favorites.firstOrNull()?.let { play(it, m.favorites.toList()) } else m.toggle()
                },
                contentAlignment = Alignment.Center,
            ) {
                if (m.phase == Phase.Connecting || m.phase == Phase.Buffering || m.phase == Phase.WaitingForNetwork) CircularProgressIndicator(color = Night, strokeWidth = 3.dp, modifier = Modifier.size(30.dp))
                else Icon(
                    when {
                        m.phase != Phase.Playing -> Icons.Rounded.PlayArrow
                        m.receiver != null -> Icons.Rounded.Stop
                        else -> Icons.Rounded.Pause
                    },
                    if (m.phase == Phase.Playing) tr("Pause", "Duraklat") else tr("Play", "Oynat"),
                    tint = Night, modifier = Modifier.size(38.dp),
                )
            }
            Round(Icons.Rounded.SkipNext, tr("Next station", "Sonraki istasyon")) { m.step(1) }
        }
        if (m.receiver?.hasControl == true) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                val mutedAmp = m.receiverStatus?.mute == true
                Round(if (mutedAmp) Icons.Rounded.VolumeOff else Icons.Rounded.VolumeUp, if (mutedAmp) tr("Unmute", "Sesi aç") else tr("Mute", "Sessize al")) {
                    m.applyMute(!mutedAmp)
                }
                Round(Icons.Rounded.Remove, tr("Volume down", "Sesi kıs")) { m.volume(false) }
                Text(m.receiverStatus?.text ?: tr("Volume", "Ses"), fontWeight = FontWeight.SemiBold, modifier = Modifier.widthIn(min = 90.dp), textAlign = TextAlign.Center)
                Round(Icons.Rounded.Add, tr("Volume up", "Sesi aç")) { m.volume(true) }
                Round(Icons.Rounded.PowerSettingsNew, tr("Power", "Güç")) { m.power() }
            }
        }
        if (m.receiver == null) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                IconButton(onClick = { m.applyMute(!m.muted) }) {
                    Icon(
                        if (m.muted) Icons.Rounded.VolumeOff else Icons.Rounded.VolumeUp,
                        if (m.muted) tr("Unmute", "Sesi aç") else tr("Mute", "Sessize al"),
                        tint = if (m.muted) Amber else Ink,
                    )
                }
                Slider(
                    value = m.volume.toFloat(), onValueChange = { m.applyVolume(it.toInt()) },
                    valueRange = 0f..m.maxVolume.toFloat(), steps = (m.maxVolume - 1).coerceAtLeast(0),
                    modifier = Modifier.weight(1f),
                    colors = SliderDefaults.colors(thumbColor = Teal, activeTrackColor = Teal),
                )
            }
        }
        var showEq by remember { mutableStateOf(false) }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Chip(tr("Sound", "Ses ayarı"), Icons.Rounded.Tune, m.eqBass != 0 || m.eqMid != 0 || m.eqTreble != 0) { showEq = true }
            SleepChip(m)
            m.current?.let { s ->
                val fav = m.isFavorite(s)
                Chip(if (fav) tr("In favorites", "Favorilerde") else tr("Add to favorites", "Favorilere ekle"),
                    if (fav) Icons.Rounded.Star else Icons.Rounded.StarBorder, fav) { m.toggleFavorite(s) }
            }
        }
        if (showEq) EqualizerDialog(m) { showEq = false }
    }
}

private fun statusText(m: RadioModel): String = m.message ?: when (m.phase) {
    Phase.Buffering -> tr("Weak connection, buffering ${m.cushion}/8 s", "Bağlantı zayıf, tampon doluyor ${m.cushion}/8 sn")
    Phase.WaitingForNetwork -> tr("No connection. Plays again when it is back.", "Bağlantı yok. Gelince kaldığı yerden çalar.")
    Phase.Idle -> tr("Tap play to listen", "Dinlemek için oynat'a dokunun")
    Phase.Connecting -> tr("Connecting…", "Bağlanıyor…")
    Phase.Playing -> m.receiver?.let { tr("Live on ${it.name}", "${it.name} üzerinde canlı") } ?: tr("Live", "Canlı")
    Phase.Paused -> tr("Paused", "Duraklatıldı")
    Phase.Failed -> tr("This station is not answering. Try another one.", "Bu istasyon yanıt vermiyor. Başka bir istasyon deneyin.")
}

private fun statusColor(p: Phase) = when (p) {
    Phase.Playing -> Teal
    Phase.Failed -> Danger
    else -> Muted
}

@Composable
private fun Round(icon: ImageVector, label: String, onClick: () -> Unit) {
    Box(
        Modifier.size(50.dp).clip(CircleShape).border(1.dp, Ink.copy(alpha = 0.15f), CircleShape).clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { Icon(icon, label, tint = Ink) }
}

@Composable
private fun Chip(text: String, icon: ImageVector, on: Boolean, onClick: () -> Unit) {
    val c = if (on) Amber else Muted
    Row(
        Modifier.clip(RoundedCornerShape(50)).border(1.dp, c.copy(alpha = 0.5f), RoundedCornerShape(50)).clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, tint = c, modifier = Modifier.size(18.dp))
        Spacer(Modifier.width(6.dp))
        Text(text, color = c, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun SleepChip(m: RadioModel) {
    var open by remember { mutableStateOf(false) }
    Box {
        val end = m.sleepEnd
        Chip(
            if (end != null) tr("Stops at ", "Durma: ") + DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(end)) else tr("Sleep timer", "Uyku zamanlayıcı"),
            Icons.Rounded.Timer, end != null,
        ) { open = true }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            listOf(15, 30, 45, 60, 90, 120).forEach { n ->
                DropdownMenuItem(text = { Text(tr("$n min", "$n dk")) }, onClick = { open = false; m.sleep(n) })
            }
            if (end != null) DropdownMenuItem(text = { Text(tr("Turn off timer", "Zamanlayıcıyı kapat")) }, onClick = { open = false; m.sleep(null) })
        }
    }
}

@Composable
private fun Logo(s: Station?, size: Dp, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(size * 0.21f)
    Box(modifier.size(size).clip(shape), contentAlignment = Alignment.Center) {
        val mono: @Composable () -> Unit = {
            Box(Modifier.fillMaxSize().background(Signal), contentAlignment = Alignment.Center) {
                Text(s?.monogram.orEmpty(), color = Night, fontWeight = FontWeight.ExtraBold, fontSize = (size.value * 0.26f).sp)
            }
        }
        if (s?.logo == null) mono()
        else SubcomposeAsyncImage(
            model = s.logo, contentDescription = s.name, contentScale = ContentScale.Fit,
            modifier = Modifier.fillMaxSize().background(Color.White).padding(size * 0.09f),
            loading = { mono() }, error = { mono() },
        )
    }
}

@Composable
private fun AddStation(m: RadioModel) {
    var open by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf("") }
    var link by remember { mutableStateOf("") }
    OutlinedButton(onClick = { open = true }, modifier = Modifier.fillMaxWidth().padding(top = 16.dp)) {
        Text(tr("Add a station by link", "Bağlantıyla istasyon ekle"))
    }
    if (open) AlertDialog(
        onDismissRequest = { open = false },
        title = { Text(tr("Add a station by link", "Bağlantıyla istasyon ekle")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedTextField(name, { name = it }, label = { Text(tr("Station name", "İstasyon adı")) }, singleLine = true)
                OutlinedTextField(link, { link = it }, label = { Text("https://") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri))
            }
        },
        confirmButton = { TextButton(onClick = { if (m.add(name, link)) { open = false; name = ""; link = "" } }) { Text(tr("Add station", "İstasyonu ekle")) } },
        dismissButton = { TextButton(onClick = { open = false }) { Text(tr("Cancel", "Vazgeç")) } },
    )
}

@Composable
private fun SearchBox(m: RadioModel) {
    var text by rememberSaveable { mutableStateOf("") }
    var country by rememberSaveable { mutableStateOf("") }
    var open by remember { mutableStateOf(false) }
    val countries = listOf("TR", "CA", "US", "GB", "DE", "FR", "NL", "IT", "ES", "AZ", "AE", "GR")
    val name = { cc: String -> if (cc.isEmpty()) tr("Any country", "Tüm ülkeler") else java.util.Locale("", cc).displayCountry }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                text, { text = it }, singleLine = true, modifier = Modifier.weight(1f),
                placeholder = { Text(tr("Station, genre or city", "İstasyon, tür veya şehir")) },
                leadingIcon = { Icon(Icons.Rounded.Search, null) },
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { m.search(text, country) }),
            )
            Box {
                TextButton(onClick = { open = true }) { Text(name(country), maxLines = 1) }
                DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                    (listOf("") + countries).forEach { cc ->
                        DropdownMenuItem(text = { Text(name(cc)) }, onClick = { open = false; country = cc; m.search(text, cc) })
                    }
                }
            }
        }
        if (m.searching) LinearProgressIndicator(Modifier.fillMaxWidth())
        m.searchError?.let { Text(it, color = Muted) }
    }
}

@Composable
private fun ResultRow(s: Station, m: RadioModel, onPlay: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(onClick = onPlay).padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Logo(s, 52.dp)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(s.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            s.country?.let { Text(java.util.Locale("", it).displayCountry, color = Muted, fontSize = 13.sp) }
        }
        val fav = m.isFavorite(s)
        IconButton(onClick = { m.toggleFavorite(s) }) {
            Icon(if (fav) Icons.Rounded.Star else Icons.Rounded.StarBorder, tr("Favorite", "Favori"), tint = if (fav) Amber else Muted)
        }
    }
}

private val eqPresets = listOf(
    Triple(tr("Off", "Kapalı"), "off", intArrayOf(0, 0, 0)),
    Triple(tr("Bass", "Bas"), "bass", intArrayOf(6, 0, 1)),
    Triple(tr("Vocal", "Vokal"), "vocal", intArrayOf(-2, 4, 2)),
    Triple(tr("Bright", "Parlak"), "bright", intArrayOf(0, 1, 5)),
    Triple("Loudness", "loud", intArrayOf(5, -1, 4)),
)

@Composable
private fun EqualizerDialog(m: RadioModel, onClose: () -> Unit) {
    AlertDialog(
        onDismissRequest = onClose,
        containerColor = Panel,
        title = { Text(tr("Sound", "Ses ayarı")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    eqPresets.forEach { (label, _, v) ->
                        Chip(label, Icons.Rounded.GraphicEq, m.eqBass == v[0] && m.eqMid == v[1] && m.eqTreble == v[2]) {
                            m.setEqualizer(v[0], v[1], v[2])
                        }
                    }
                }
                EqBand(tr("Bass", "Bas"), m.eqBass) { m.setEqualizer(it, m.eqMid, m.eqTreble) }
                EqBand(tr("Mid", "Orta"), m.eqMid) { m.setEqualizer(m.eqBass, it, m.eqTreble) }
                EqBand(tr("Treble", "Tiz"), m.eqTreble) { m.setEqualizer(m.eqBass, m.eqMid, it) }
                Text(
                    when {
                        m.receiver != null -> tr("While ${m.receiver?.name} plays, the home server applies the sound settings, so a change takes a few seconds.",
                            "${m.receiver?.name} çalarken ses ayarını ev sunucusu uygular, değişiklik birkaç saniye sürer.")
                        !m.eqOk -> tr("This phone does not let apps change the sound.", "Bu telefon uygulamaların sesi değiştirmesine izin vermiyor.")
                        else -> tr("Changes are heard right away and kept for next time.", "Değişiklik hemen duyulur ve bir dahaki sefere saklanır.")
                    },
                    color = Muted, fontSize = 13.sp,
                )
            }
        },
        confirmButton = { TextButton(onClick = onClose) { Text(tr("Done", "Tamam")) } },
    )
}

@Composable
private fun EqBand(label: String, value: Int, onChange: (Int) -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(label, fontWeight = FontWeight.SemiBold, modifier = Modifier.width(56.dp))
        Slider(
            value = value.toFloat(), onValueChange = { val v = Math.round(it); if (v != value) onChange(v) },
            valueRange = -12f..12f, steps = 23, modifier = Modifier.weight(1f),
            colors = SliderDefaults.colors(thumbColor = Teal, activeTrackColor = Teal),
        )
        Text(String.format("%+d dB", value), fontSize = 13.sp, modifier = Modifier.width(52.dp), textAlign = TextAlign.End)
    }
}
