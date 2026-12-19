import SwiftUI
import AVKit
import MediaPlayer

enum Theme {
    static let bg = Color(red: 14 / 255, green: 20 / 255, blue: 48 / 255)
    static let panel = Color(red: 23 / 255, green: 30 / 255, blue: 69 / 255)
    static let panel2 = Color(red: 32 / 255, green: 40 / 255, blue: 90 / 255)
    static let teal = Color(red: 46 / 255, green: 196 / 255, blue: 182 / 255)
    static let amber = Color(red: 1, green: 179 / 255, blue: 71 / 255)
    static let ink = Color(red: 238 / 255, green: 241 / 255, blue: 250 / 255)
    static let muted = Color(red: 154 / 255, green: 163 / 255, blue: 199 / 255)
    static let danger = Color(red: 1, green: 122 / 255, blue: 122 / 255)
    static let signal = LinearGradient(colors: [teal, amber], startPoint: .bottomLeading, endPoint: .topTrailing)
}

@main
struct RadioApp: App {
    @StateObject private var library = Library()
    @StateObject private var player = Player()
    @StateObject private var home = HomeReceiver()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environmentObject(library)
                .environmentObject(player)
                .environmentObject(home)
                .preferredColorScheme(.dark)
                .task {
                    player.home = home
                    player.findBackups = { [library] s in await library.backups(for: s) }
                    #if DEBUG
                    // Test hooks for the simulator: environment DEBUG_STATION='<station JSON>', DEBUG_EQ=1, DEBUG_MUTE=1
                    let env = ProcessInfo.processInfo.environment
                    if let json = env["DEBUG_STATION"], let st = try? JSONDecoder().decode(Station.self, from: Data(json.utf8)) {
                        if env["DEBUG_MUTE"] == "1" { player.setMuted(true) }
                        player.setEqualizer(env["DEBUG_EQ"] == "1" ? EQSettings(bass: 6, mid: 0, treble: 3) : EQSettings())
                        player.play(st)
                        return
                    }
                    #endif
                    await home.refresh()
                }
                .onChange(of: phase) { p in
                    if p == .active { Task { await home.refresh() } }
                }
        }
    }
}

struct ContentView: View {
    @EnvironmentObject var library: Library
    @EnvironmentObject var player: Player
    enum Tab: Hashable { case favorites, explore, search }
    @State private var tab: Tab = .favorites

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    NowPlayingCard()
                    Picker("", selection: $tab) {
                        Text(L("Favorites", "Favoriler")).tag(Tab.favorites)
                        Text(L("Explore", "Keşfet")).tag(Tab.explore)
                        Text(L("Search", "Ara")).tag(Tab.search)
                    }
                    .pickerStyle(.segmented)
                    switch tab {
                    case .favorites: FavoritesView()
                    case .explore: ExploreView()
                    case .search: SearchView()
                    }
                }
                .padding(.horizontal, 14)
                .padding(.bottom, 24)
            }
            .background(Theme.bg.ignoresSafeArea())
            .toolbar {
                ToolbarItem(placement: .principal) {
                    HStack(spacing: 8) {
                        Image(systemName: "dot.radiowaves.left.and.right").foregroundStyle(Theme.signal)
                        Text("TT Radio").font(.headline.weight(.heavy))
                    }
                }
                ToolbarItem(placement: .primaryAction) { OutputMenu() }
            }
        }
        .tint(Theme.teal)
    }
}

// MARK: Now playing

struct NowPlayingCard: View {
    @EnvironmentObject var player: Player
    @EnvironmentObject var library: Library
    @EnvironmentObject var home: HomeReceiver
    @State private var showEQ = false

    var body: some View {
        VStack(spacing: 14) {
            HStack(spacing: 16) {
                StationLogo(station: player.current, size: 84, corner: 22)
                VStack(alignment: .leading, spacing: 6) {
                    Text(player.current?.name ?? "TT Radio")
                        .font(.system(size: 26, weight: .heavy))
                        .lineLimit(2)
                    if let t = player.track {
                        Text(t).font(.subheadline.weight(.semibold)).lineLimit(2)
                    }
                    Text(statusText).font(.subheadline).foregroundStyle(statusColor).lineLimit(3)
                }
                Spacer(minLength: 0)
            }
            HStack(spacing: 28) {
                RoundButton(system: "backward.end.fill") { player.step(-1) }
                Button {
                    if player.current == nil, let first = library.favoriteStations.first {
                        player.play(first, from: library.favoriteStations)
                    } else {
                        player.toggle()
                    }
                } label: {
                    ZStack {
                        Circle().fill(Theme.signal).frame(width: 78, height: 78)
                        if [.connecting, .reconnecting, .buffering, .waitingForNetwork].contains(player.status) {
                            ProgressView().tint(Theme.bg)
                        } else {
                            Image(systemName: player.isActive ? (home.selected != nil ? "stop.fill" : "pause.fill") : "play.fill")
                                .font(.system(size: 30, weight: .bold))
                                .foregroundStyle(Theme.bg)
                        }
                    }
                }
                .accessibilityLabel(player.isActive ? L("Pause", "Duraklat") : L("Play", "Oynat"))
                RoundButton(system: "forward.end.fill") { player.step(1) }
            }
            if home.selected?.control != nil {
                HStack(spacing: 12) {
                    RoundButton(system: home.status?.mute == true ? "speaker.slash.fill" : "speaker.wave.2.fill") {
                        player.setMuted(!(home.status?.mute ?? false))
                    }
                    RoundButton(system: "minus") { Task { await home.volume(up: false) } }
                    Text(home.volumeText).font(.body.weight(.semibold).monospacedDigit()).frame(minWidth: 80)
                    RoundButton(system: "plus") { Task { await home.volume(up: true) } }
                    RoundButton(system: "power") { Task { await home.power() } }
                }
            } else if home.selected == nil {
                HStack(spacing: 12) {
                    Button {
                        player.setMuted(!player.muted)
                    } label: {
                        Image(systemName: player.muted ? "speaker.slash.fill" : "speaker.wave.2.fill")
                            .font(.system(size: 17, weight: .bold))
                            .foregroundStyle(player.muted ? Theme.amber : Theme.ink)
                            .frame(width: 40, height: 40)
                    }
                    .accessibilityLabel(player.muted ? L("Unmute", "Sesi aç") : L("Mute", "Sessize al"))
                    SystemVolume().frame(height: 34)
                }
            }
            HStack(spacing: 10) {
                Button { showEQ = true } label: {
                    Label(L("Sound", "Ses ayarı"), systemImage: "slider.vertical.3")
                }
                .buttonStyle(ChipStyle(on: !player.eq.isFlat))
                SleepMenu()
                if let s = player.current {
                    Button {
                        library.toggleFavorite(s)
                    } label: {
                        Label(library.isFavorite(s) ? L("In favorites", "Favorilerde") : L("Add to favorites", "Favorilere ekle"),
                              systemImage: library.isFavorite(s) ? "star.fill" : "star")
                    }
                    .buttonStyle(ChipStyle(on: library.isFavorite(s)))
                }
            }
        }
        .padding(18)
        .background(Theme.panel, in: RoundedRectangle(cornerRadius: 28))
        .sheet(isPresented: $showEQ) { EqualizerSheet().presentationDetents([.medium]) }
    }

    private var statusText: String {
        switch player.status {
        case .idle: return L("Tap play to listen", "Dinlemek için oynat'a dokunun")
        case .connecting: return L("Connecting…", "Bağlanıyor…")
        case .reconnecting:
            return player.onBackup ? L("Reconnecting on a backup link…", "Yedek bağlantıyla yeniden bağlanıyor…") : L("Reconnecting…", "Yeniden bağlanıyor…")
        case .buffering:
            let have = Int(player.cushionSeconds.rounded(.down)), want = Int(player.cushionTarget)
            return L("Weak connection, buffering \(have)/\(want) s", "Bağlantı zayıf, tampon doluyor \(have)/\(want) sn")
        case .waitingForNetwork:
            return L("No connection. Plays again when it is back.", "Bağlantı yok. Gelince kaldığı yerden çalar.")
        case .playing:
            if let d = home.selected { return L("Live on \(d.name)", "\(d.name) üzerinde canlı") }
            return player.onBackup ? L("Live, backup link", "Canlı, yedek bağlantı") : L("Live", "Canlı")
        case .paused: return L("Paused", "Duraklatıldı")
        case .failed(let m): return m
        }
    }

    private var statusColor: Color {
        switch player.status {
        case .playing: return Theme.teal
        case .failed: return Theme.danger
        default: return Theme.muted
        }
    }
}

struct RoundButton: View {
    let system: String
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            Image(systemName: system).font(.system(size: 18, weight: .bold))
                .frame(width: 50, height: 50)
                .overlay(Circle().stroke(Theme.ink.opacity(0.15)))
        }
        .foregroundStyle(Theme.ink)
    }
}

struct ChipStyle: ButtonStyle {
    var on = false
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.subheadline.weight(.semibold))
            .padding(.horizontal, 14).padding(.vertical, 9)
            .foregroundStyle(on ? Theme.amber : Theme.muted)
            .overlay(Capsule().stroke(on ? Theme.amber.opacity(0.5) : Theme.ink.opacity(0.12)))
            .opacity(configuration.isPressed ? 0.6 : 1)
    }
}

struct SleepMenu: View {
    @EnvironmentObject var player: Player
    var body: some View {
        Menu {
            ForEach([15, 30, 45, 60, 90, 120], id: \.self) { m in
                Button(L("\(m) min", "\(m) dk")) { player.sleep(minutes: m) }
            }
            if player.sleepEnd != nil {
                Button(L("Turn off timer", "Zamanlayıcıyı kapat"), role: .destructive) { player.sleep(minutes: nil) }
            }
        } label: {
            if let end = player.sleepEnd {
                Label(L("Stops at \(end.formatted(date: .omitted, time: .shortened))", "\(end.formatted(date: .omitted, time: .shortened)) durur"), systemImage: "timer")
            } else {
                Label(L("Sleep timer", "Uyku zamanlayıcı"), systemImage: "timer")
            }
        }
        .buttonStyle(ChipStyle(on: player.sleepEnd != nil))
    }
}

// MARK: Where the sound goes

struct OutputMenu: View {
    @EnvironmentObject var home: HomeReceiver
    @EnvironmentObject var player: Player

    var body: some View {
        HStack(spacing: 6) {
            RoutePicker().frame(width: 30, height: 30)
            if home.available {
                Menu {
                    Button {
                        switchTo(nil)
                    } label: {
                        Label(L("This iPhone (Bluetooth, AirPlay)", "Bu iPhone (Bluetooth, AirPlay)"), systemImage: home.selected == nil ? "checkmark" : "iphone")
                    }
                    ForEach(home.devices) { d in
                        Button {
                            switchTo(d)
                        } label: {
                            Label(d.name, systemImage: home.selected == d ? "checkmark" : "hifireceiver")
                        }
                    }
                    Button(L("Find receivers again", "Alıcıları yeniden ara")) { Task { await home.discover() } }
                } label: {
                    Label(home.selected?.name ?? L("This iPhone", "Bu iPhone"), systemImage: home.selected == nil ? "iphone" : "hifireceiver")
                        .labelStyle(.titleAndIcon)
                        .font(.subheadline.weight(.semibold))
                }
            }
        }
    }

    private func switchTo(_ d: HomeReceiver.Device?) {
        let wasPlaying = player.isActive
        if wasPlaying { player.pause() }
        home.selected = d
        Task { await home.refreshStatus() }
        if wasPlaying, let s = player.current { player.play(s) }
    }
}

/// The system route picker: Bluetooth (car, headphones), AirPlay, the speaker.
#if os(iOS)
struct RoutePicker: UIViewRepresentable {
    func makeUIView(context: Context) -> AVRoutePickerView {
        let v = AVRoutePickerView()
        v.activeTintColor = UIColor(Theme.teal)
        v.tintColor = UIColor(Theme.ink)
        v.prioritizesVideoDevices = false
        v.accessibilityLabel = L("Play on Bluetooth or AirPlay", "Bluetooth veya AirPlay'de çal")
        return v
    }
    func updateUIView(_ uiView: AVRoutePickerView, context: Context) {}
}
#else
struct RoutePicker: View {
    var body: some View { Image(systemName: "airplayaudio") }
}
#endif

extension View {
    /// Keyboard settings for typing a web address (iPhone only).
    @ViewBuilder func linkField() -> some View {
        #if os(iOS)
        self.textInputAutocapitalization(.never).keyboardType(.URL).autocorrectionDisabled()
        #else
        self
        #endif
    }
}

// MARK: Station lists

struct StationLogo: View {
    let station: Station?
    var size: CGFloat = 100
    var corner: CGFloat = 22

    var body: some View {
        ZStack {
            if let url = station?.logoURL {
                AsyncImage(url: url) { phase in
                    if let img = phase.image {
                        ZStack { Color.white; img.resizable().scaledToFit().padding(size * 0.09) }
                    } else {
                        monogram
                    }
                }
            } else {
                monogram
            }
        }
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: corner))
    }

    private var monogram: some View {
        ZStack {
            Theme.signal
            Text(station?.monogram ?? "").font(.system(size: size * 0.26, weight: .heavy)).foregroundStyle(Theme.bg)
        }
    }
}

struct StationGrid: View {
    let stations: [Station]
    @EnvironmentObject var player: Player

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 100), spacing: 12)], spacing: 14) {
            ForEach(stations) { s in
                Button {
                    player.play(s, from: stations)
                } label: {
                    VStack(spacing: 7) {
                        StationLogo(station: s, size: 104)
                            .overlay(RoundedRectangle(cornerRadius: 22).stroke(player.current?.id == s.id ? Theme.teal : .clear, lineWidth: 3))
                        Text(s.name).font(.footnote.weight(.semibold)).lineLimit(2).multilineTextAlignment(.center)
                            .foregroundStyle(Theme.ink)
                    }
                }
            }
        }
    }
}

struct FavoritesView: View {
    @EnvironmentObject var library: Library
    var body: some View {
        if library.favoriteStations.isEmpty {
            Text(L("No favorites yet. Find a station in Explore or Search and tap the star.",
                   "Henüz favori yok. Keşfet veya Ara'dan bir istasyon bulup yıldıza dokunun."))
                .foregroundStyle(Theme.muted).multilineTextAlignment(.center).padding(.top, 24)
        } else {
            StationGrid(stations: library.favoriteStations)
        }
    }
}

struct ExploreView: View {
    @EnvironmentObject var library: Library
    @State private var adding = false
    @State private var name = ""
    @State private var link = ""
    @EnvironmentObject var player: Player

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(library.collections) { c in
                Text(c.title).font(.title3.weight(.bold)).padding(.top, 10)
                StationGrid(stations: c.ids.compactMap(library.station))
            }
            Button(L("Add a station by link", "Bağlantıyla istasyon ekle")) { adding = true }
                .buttonStyle(.bordered).padding(.top, 16).frame(maxWidth: .infinity)
        }
        .alert(L("Add a station by link", "Bağlantıyla istasyon ekle"), isPresented: $adding) {
            TextField(L("Station name", "İstasyon adı"), text: $name)
            TextField("https://", text: $link).linkField()
            Button(L("Add station", "İstasyonu ekle")) {
                if let s = library.add(name: name, url: link) { player.play(s, from: library.favoriteStations) }
                name = ""; link = ""
            }
            Button(L("Cancel", "Vazgeç"), role: .cancel) {}
        }
    }
}

struct SearchView: View {
    @EnvironmentObject var library: Library
    @EnvironmentObject var player: Player
    @State private var text = ""
    @State private var country = ""
    private let countries = ["TR", "CA", "US", "GB", "DE", "FR", "NL", "IT", "ES", "AZ", "AE", "GR"]

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                TextField(L("Station, genre or city", "İstasyon, tür veya şehir"), text: $text)
                    .textFieldStyle(.roundedBorder)
                    .submitLabel(.search)
                    .onSubmit { Task { await library.search(text, country: country) } }
                Picker("", selection: $country) {
                    Text(L("Any country", "Tüm ülkeler")).tag("")
                    ForEach(countries, id: \.self) { cc in
                        Text(Locale.current.localizedString(forRegionCode: cc) ?? cc).tag(cc)
                    }
                }
                .onChange(of: country) { _ in Task { await library.search(text, country: country) } }
            }
            if library.searching { ProgressView().frame(maxWidth: .infinity) }
            if let e = library.searchError { Text(e).foregroundStyle(Theme.muted) }
            ForEach(library.results) { s in
                HStack(spacing: 12) {
                    StationLogo(station: s, size: 52, corner: 14)
                    VStack(alignment: .leading) {
                        Text(s.name).font(.body.weight(.semibold)).lineLimit(1)
                        Text(Locale.current.localizedString(forRegionCode: s.country ?? "") ?? "").font(.footnote).foregroundStyle(Theme.muted)
                    }
                    Spacer()
                    Button { library.toggleFavorite(s) } label: {
                        Image(systemName: library.isFavorite(s) ? "star.fill" : "star")
                            .foregroundStyle(library.isFavorite(s) ? Theme.amber : Theme.muted)
                    }
                }
                .contentShape(Rectangle())
                .onTapGesture { player.play(s, from: library.results) }
                .padding(.vertical, 4)
            }
        }
    }
}

// MARK: Volume and equalizer

/// The phone's own volume slider (it also moves with the volume buttons and the car's knob over Bluetooth).
#if os(iOS)
struct SystemVolume: UIViewRepresentable {
    func makeUIView(context: Context) -> MPVolumeView {
        let v = MPVolumeView(frame: .zero)
        v.showsRouteButton = false
        v.tintColor = UIColor(Theme.teal)
        return v
    }
    func updateUIView(_ uiView: MPVolumeView, context: Context) {}
}
#else
struct SystemVolume: View {
    var body: some View { Slider(value: .constant(0.5)) }
}
#endif

struct EqualizerSheet: View {
    @EnvironmentObject var player: Player
    @EnvironmentObject var home: HomeReceiver

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(L("Sound", "Ses ayarı")).font(.title2.weight(.bold))
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(EQSettings.presets, id: \.en) { p in
                        Button(L(p.en, p.tr)) { player.setEqualizer(p.eq) }
                            .buttonStyle(ChipStyle(on: player.eq == p.eq))
                    }
                }
            }
            band(L("Bass", "Bas"), \.bass)
            band(L("Mid", "Orta"), \.mid)
            band(L("Treble", "Tiz"), \.treble)
            Text(note).font(.footnote).foregroundStyle(Theme.muted)
            Spacer(minLength: 0)
        }
        .padding(20)
        .background(Theme.bg.ignoresSafeArea())
    }

    private var note: String {
        if let d = home.selected {
            return L("While \(d.name) plays, the home server applies the sound settings, so a change takes a few seconds.",
                     "\(d.name) çalarken ses ayarını ev sunucusu uygular, değişiklik birkaç saniye sürer.")
        }
        if player.eqWorks == false {
            return L("This station streams only in a format (HLS) where the phone cannot change the sound. The settings apply to other stations.",
                     "Bu istasyon sadece telefonun sesi değiştiremediği bir biçimde (HLS) yayın yapıyor. Ayarlar diğer istasyonlarda geçerli.")
        }
        return L("Changes are heard right away and kept for next time.", "Değişiklik hemen duyulur ve bir dahaki sefere saklanır.")
    }

    private func band(_ title: String, _ key: WritableKeyPath<EQSettings, Int>) -> some View {
        HStack {
            Text(title).font(.subheadline.weight(.semibold)).frame(width: 56, alignment: .leading)
            Slider(value: Binding(
                get: { Double(player.eq[keyPath: key]) },
                set: { v in var e = player.eq; e[keyPath: key] = Int(v.rounded()); if e != player.eq { player.setEqualizer(e) } }
            ), in: -12...12, step: 1)
            Text(String(format: "%+d dB", player.eq[keyPath: key])).font(.footnote.monospacedDigit()).frame(width: 52, alignment: .trailing)
        }
    }
}
