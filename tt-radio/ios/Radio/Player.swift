import AVFoundation
import MediaPlayer
import Network
import os
#if os(iOS)
import UIKit
#endif

/// Plays stations on the phone with AVPlayer. Sound goes wherever iOS routes it:
/// the speaker, AirPods, a car's Bluetooth system or an AirPlay receiver. Keeps
/// playing with the screen locked, shows the station on the lock screen and the
/// car display, and answers play/pause/next/previous from headsets and steering
/// wheel buttons.
///
/// Weak connections: when the stream stalls, playback pauses until a cushion of
/// sound has been buffered again, so the next short dropout plays from it. A stall
/// that lasts too long, or a stream that fails, reconnects with growing pauses and
/// moves on to the station's backup links.
@MainActor
final class Player: NSObject, ObservableObject {
    enum Status: Equatable {
        case idle, connecting, playing, paused, reconnecting, buffering, waitingForNetwork
        case failed(String)
    }

    @Published private(set) var status: Status = .idle {
        didSet { if status != oldValue { log.notice("status \(String(describing: self.status), privacy: .public)") } }
    }
    private let log = Logger(subsystem: "com.tamertatlici.radio", category: "player")
    @Published private(set) var current: Station?
    @Published private(set) var track: String?
    @Published private(set) var sleepEnd: Date?
    @Published private(set) var muted = false
    @Published private(set) var eq = EQSettings.load()
    /// Whether the equalizer can work on the current station on this phone (nil: not known yet).
    @Published private(set) var eqWorks: Bool?
    /// Seconds of sound buffered ahead, while refilling the cushion.
    @Published private(set) var cushionSeconds: Double = 0
    @Published private(set) var cushionTarget: Double = 4
    /// True while a backup link of the station is playing.
    @Published private(set) var onBackup = false

    /// Stations that next/previous step through (the list the station was chosen from).
    var queue: [Station] = []
    /// When set, stations play on the home receiver instead of the phone.
    weak var home: HomeReceiver?
    /// Finds more links for a station (from the station directory) when its own fail.
    var findBackups: ((Station) async -> [String])?

    private let player = AVPlayer()
    /// Plays MP3/AAC streams through the equalizer while it is on (AVPlayer cannot).
    private var stream: StreamEngine?
    private var output: AVPlayerItemMetadataOutput?
    private var statusObservation: NSKeyValueObservation?
    private var itemObservation: NSKeyValueObservation?
    private var retryTask: Task<Void, Never>?
    private var sleepTask: Task<Void, Never>?
    private var cushionTask: Task<Void, Never>?
    private var connectWatch: Task<Void, Never>?
    private var titleTask: Task<Void, Never>?
    private var pausedAt: Date?
    private var artwork: MPMediaItemArtwork?
    private let monitor = NWPathMonitor()
    private var networkUp = true
    private var onCellular = false

    // Links for the current station and where we are among them.
    private var links: [String] = []
    private var linkIndex = 0
    private var linkFailures = 0
    private var attempts = 0
    private var backupsAsked = false

    override init() {
        super.init()
        player.automaticallyWaitsToMinimizeStalling = true
        configureSession()
        configureRemoteCommands()
        statusObservation = player.observe(\.timeControlStatus, options: [.new]) { [weak self] p, _ in
            let s = p.timeControlStatus
            Task { @MainActor in self?.timeControlChanged(s) }
        }
        let nc = NotificationCenter.default
        nc.addObserver(self, selector: #selector(itemFailed(_:)), name: .AVPlayerItemFailedToPlayToEndTime, object: nil)
        nc.addObserver(self, selector: #selector(itemEnded(_:)), name: .AVPlayerItemDidPlayToEndTime, object: nil)
        #if os(iOS)
        nc.addObserver(self, selector: #selector(interruption(_:)), name: AVAudioSession.interruptionNotification, object: nil)
        nc.addObserver(self, selector: #selector(routeChanged(_:)), name: AVAudioSession.routeChangeNotification, object: nil)
        #endif
        // When the phone moves between Wi-Fi and mobile data, reconnect at once.
        monitor.pathUpdateHandler = { [weak self] path in
            let up = path.status == .satisfied
            let cellular = path.usesInterfaceType(.cellular) || path.isExpensive
            Task { @MainActor in self?.networkChanged(up, cellular: cellular) }
        }
        monitor.start(queue: DispatchQueue(label: "radio.network"))
    }

    var isActive: Bool {
        switch status {
        case .connecting, .playing, .reconnecting, .buffering, .waitingForNetwork: return true
        default: return false
        }
    }

    private var onReceiver: Bool { home?.selected != nil }

    // MARK: Playing

    func play(_ station: Station, from list: [Station]? = nil) {
        if let list { queue = list }
        current = station
        track = nil
        attempts = 0
        linkFailures = 0
        linkIndex = 0
        backupsAsked = false
        links = [station.url] + (station.alts ?? []).filter { $0 != station.url }
        // HLS streams cannot go through the phone's equalizer: with the equalizer on,
        // start on the station's MP3/AAC link when it has one.
        if !eq.isFlat, links[0].contains(".m3u8"), let i = links.firstIndex(where: { !$0.contains(".m3u8") }) {
            links.insert(links.remove(at: i), at: 0)
        }
        onBackup = false
        retryTask?.cancel()
        stopCushion()
        loadArtwork(for: station)
        if let home, home.selected != nil {
            player.pause()
            player.replaceCurrentItem(with: nil)
            stream?.stop()
            stream = nil
            status = .connecting
            updateNowPlaying()
            Task {
                do {
                    try await home.play(station)
                    if current?.id == station.id {
                        status = .playing
                        pollReceiverTitles(station, home)
                    }
                } catch {
                    if current?.id == station.id { status = .failed(home.describe(error)) }
                }
                updateNowPlaying()
            }
            return
        }
        start(station)
    }

    /// While the home receiver plays, ask the home server for song titles now and then.
    private func pollReceiverTitles(_ station: Station, _ home: HomeReceiver) {
        titleTask?.cancel()
        titleTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self, self.current?.id == station.id, self.status == .playing, home.selected != nil else { return }
                if let t = await home.nowPlaying(station) { self.setTrack(t) }
                try? await Task.sleep(nanoseconds: 15_000_000_000)
            }
        }
    }

    private func start(_ station: Station) {
        let link = links.indices.contains(linkIndex) ? links[linkIndex] : station.url
        guard let url = URL(string: link) else {
            status = .failed(L("This station's link is not valid.", "Bu istasyonun bağlantısı geçersiz."))
            return
        }
        activateSession()
        stopCushion()
        onBackup = linkIndex > 0
        eqWorks = nil
        log.notice("start link \(self.linkIndex)/\(self.links.count) \(link, privacy: .public)")
        stream?.stop()
        stream = nil
        status = attempts > 0 ? .reconnecting : .connecting
        let hls = link.contains(".m3u8")
        eqWorks = !hls
        if !eq.isFlat, !hls {
            // Equalizer on: play through the audio engine so the sound can be shaped.
            player.replaceCurrentItem(with: nil)
            startEngine(url, station)
            return
        }
        // AVPlayer asks Shoutcast/Icecast servers for song titles by itself.
        let asset = AVURLAsset(url: url, options: [AVURLAssetHTTPUserAgentKey: "Radio/1.0 (iPhone)"])
        let item = makeItem(asset)
        player.isMuted = muted
        player.replaceCurrentItem(with: item)
        player.play()
        watchConnecting(station)
        updateNowPlaying()
    }

    private func makeItem(_ asset: AVAsset) -> AVPlayerItem {
        let item = AVPlayerItem(asset: asset)
        // Buffer ahead as far as the stream allows (HLS keeps tens of seconds in hand).
        item.preferredForwardBufferDuration = 30
        let out = AVPlayerItemMetadataOutput(identifiers: nil)
        out.setDelegate(self, queue: .main)
        item.add(out)
        output = out
        itemObservation = item.observe(\.status, options: [.new]) { [weak self] it, _ in
            let st = it.status
            Task { @MainActor in
                if st == .failed, it === self?.player.currentItem { self?.failed() }
            }
        }
        return item
    }

    private func startEngine(_ url: URL, _ station: Station) {
        let engine = StreamEngine(cushion: onCellular ? 10 : 4)
        engine.setEqualizer(eq)
        engine.setMuted(muted)
        engine.onEvent = { [weak self, weak engine] event in
            guard let self, let engine, engine === self.stream, self.current?.id == station.id else { return }
            switch event {
            case .playing:
                self.connectWatch?.cancel()
                self.status = .playing
                self.attempts = 0
                self.linkFailures = 0
            case .buffering(let have, let want):
                if self.status == .playing || self.status == .buffering {
                    self.status = .buffering
                    self.cushionSeconds = have
                    self.cushionTarget = want
                }
            case .failed(let why):
                self.log.notice("stream engine failed: \(why, privacy: .public)")
                self.failed()
            case .title(let t):
                self.setTrack(t)
            }
            self.updateNowPlaying()
        }
        stream = engine
        engine.start(url)
        watchConnecting(station)
        updateNowPlaying()
        log.notice("playing through the equalizer")
    }

    /// A connection that neither plays nor fails within 20 seconds counts as failed.
    private func watchConnecting(_ s: Station) {
        connectWatch?.cancel()
        connectWatch = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 20_000_000_000)
            guard !Task.isCancelled, let self, self.current?.id == s.id else { return }
            if self.status == .connecting || self.status == .reconnecting { self.failed() }
        }
    }

    func toggle() {
        if isActive { pause() } else if let s = current { resume(s) }
    }

    func pause() {
        retryTask?.cancel()
        connectWatch?.cancel()
        stopCushion()
        if let home, home.selected != nil {
            Task { try? await home.stop() }
        }
        player.pause()
        stream?.stop()
        stream = nil
        pausedAt = Date()
        status = .paused
        updateNowPlaying()
    }

    private func resume(_ s: Station) {
        // A live stream paused for a while is restarted, so it plays what is on air now.
        if !onReceiver, stream == nil, player.currentItem != nil, let p = pausedAt, Date().timeIntervalSince(p) < 10 {
            player.play()
            status = .connecting
            watchConnecting(s)
            updateNowPlaying()
        } else {
            play(s)
        }
    }

    func step(_ dir: Int) {
        let list = queue.isEmpty ? [current].compactMap { $0 } : queue
        guard !list.isEmpty else { return }
        let i = list.firstIndex(where: { $0.id == current?.id }) ?? -1
        let next = list[(i + dir + list.count) % list.count]
        play(next)
    }

    // MARK: Mute and equalizer

    func setMuted(_ on: Bool) {
        muted = on
        if let home, home.selected != nil {
            Task { await home.mute(on) }
        } else {
            player.isMuted = on
            stream?.setMuted(on)
        }
    }

    func setEqualizer(_ e: EQSettings) {
        let v = e.clamped()
        eq = v
        v.save()
        stream?.setEqualizer(v)
        if !onReceiver, !v.isFlat, stream == nil, let s = current, isActive {
            if eqWorks == false, let i = links.firstIndex(where: { !$0.contains(".m3u8") }) {
                // The current link is HLS: move to the station's MP3/AAC link so the sound can change.
                linkIndex = i
                linkFailures = 0
                attempts = 0
                start(s)
            } else if eqWorks == true {
                // Same link, now through the audio engine.
                start(s)
            }
        }
        if let home, home.selected != nil {
            // The server restarts the receiver's stream for a new sound, so wait until the slider rests.
            eqPush?.cancel()
            eqPush = Task {
                try? await Task.sleep(nanoseconds: 1_200_000_000)
                guard !Task.isCancelled else { return }
                await home.setEqualizer(v)
            }
        }
    }

    private var eqPush: Task<Void, Never>?

    // MARK: Sleep timer

    func sleep(minutes: Int?) {
        sleepTask?.cancel()
        guard let minutes else { sleepEnd = nil; return }
        let end = Date().addingTimeInterval(TimeInterval(minutes * 60))
        sleepEnd = end
        sleepTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(minutes) * 60 * 1_000_000_000)
            guard !Task.isCancelled else { return }
            self?.pause()
            self?.sleepEnd = nil
        }
    }

    // MARK: Weak connections

    private func timeControlChanged(_ s: AVPlayer.TimeControlStatus) {
        guard !onReceiver, stream == nil else { return }
        switch s {
        case .playing:
            connectWatch?.cancel()
            stopCushion()
            status = .playing
            attempts = 0
            linkFailures = 0
        case .waitingToPlayAtSpecifiedRate:
            // The buffer ran dry in the middle of playing: refill a cushion first.
            if status == .playing { beginCushion() }
        case .paused:
            break
        @unknown default:
            break
        }
        updateNowPlaying()
    }

    private func bufferedAhead() -> Double {
        guard let item = player.currentItem else { return 0 }
        let now = item.currentTime().seconds
        for v in item.loadedTimeRanges {
            let r = v.timeRangeValue
            let start = r.start.seconds, end = (r.start + r.duration).seconds
            if now >= start - 0.5, now <= end { return max(0, end - now) }
        }
        return 0
    }

    /// Pauses until enough sound is buffered to ride out the next short dropout. On
    /// mobile data the cushion is bigger, because dropouts there are more common.
    private func beginCushion() {
        guard let s = current, cushionTask == nil else { return }
        let target: Double = onCellular ? 10 : 4
        cushionTarget = target
        cushionSeconds = bufferedAhead()
        status = .buffering
        player.pause()
        cushionTask = Task { [weak self] in
            let began = Date()
            var best = 0.0
            var lastGrowth = Date()
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 500_000_000)
                guard let self, !Task.isCancelled, self.current?.id == s.id, self.status == .buffering else { return }
                let ahead = self.bufferedAhead()
                self.cushionSeconds = ahead
                if ahead > best + 0.25 { best = ahead; lastGrowth = Date() }
                if ahead >= target || (ahead >= 1.5 && Date().timeIntervalSince(began) > 25) {
                    self.cushionTask = nil
                    self.status = .connecting
                    self.player.play()
                    self.watchConnecting(s)
                    return
                }
                // Nothing arriving for 15 seconds: the connection is gone, reconnect.
                if Date().timeIntervalSince(lastGrowth) > 15 {
                    self.cushionTask = nil
                    self.failed()
                    return
                }
            }
        }
        updateNowPlaying()
    }

    private func stopCushion() {
        cushionTask?.cancel()
        cushionTask = nil
    }

    private func failed() {
        guard let s = current, !onReceiver, isActive else { return }
        stream?.stop()
        stream = nil
        stopCushion()
        connectWatch?.cancel()
        if !networkUp {
            // No connection at all: wait for one instead of using up the retries.
            status = .waitingForNetwork
            updateNowPlaying()
            return
        }
        attempts += 1
        linkFailures += 1
        if attempts > 12 {
            status = .failed(L("This station is not answering. Try another one.", "Bu istasyon yanıt vermiyor. Başka bir istasyon deneyin."))
            updateNowPlaying()
            return
        }
        status = .reconnecting
        updateNowPlaying()
        let delay = min(15.0, pow(2.0, Double(max(0, linkFailures - 1))))
        retryTask?.cancel()
        retryTask = Task { [weak self] in
            guard let self else { return }
            // Two failures on one link: move on to the next link of the station.
            if self.linkFailures >= 2 {
                await self.nextLink(for: s)
            }
            try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
            guard !Task.isCancelled, self.current?.id == s.id, self.status == .reconnecting else { return }
            self.start(s)
        }
    }

    private func nextLink(for s: Station) async {
        if linkIndex + 1 >= links.count, !backupsAsked, let find = findBackups {
            backupsAsked = true
            let more = await find(s)
            for l in more where !links.contains(l) { links.append(l) }
        }
        guard links.count > 1 else { return }
        linkIndex = (linkIndex + 1) % links.count
        linkFailures = 0
    }

    @objc private func itemFailed(_ n: Notification) {
        Task { @MainActor in self.failed() }
    }

    @objc private func itemEnded(_ n: Notification) {
        // A live stream that "ends" has dropped; reconnect.
        Task { @MainActor in self.failed() }
    }

    private func networkChanged(_ up: Bool, cellular: Bool) {
        let wasUp = networkUp
        networkUp = up
        onCellular = cellular
        guard up, !onReceiver, let s = current else { return }
        if status == .waitingForNetwork || (!wasUp && (status == .reconnecting || status == .buffering || status == .playing)) {
            attempts = 0
            linkFailures = 0
            start(s)
        }
    }

    // MARK: Audio session (iPhone)

    private func configureSession() {
        #if os(iOS)
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .default, policy: .longFormAudio, options: [])
        #endif
    }

    private func activateSession() {
        #if os(iOS)
        try? AVAudioSession.sharedInstance().setActive(true)
        #endif
    }

    #if os(iOS)
    @objc private func interruption(_ n: Notification) {
        guard let raw = n.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
              let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
        Task { @MainActor in
            switch type {
            case .began:
                if self.isActive {
                    self.stopCushion()
                    self.connectWatch?.cancel()
                    self.status = .paused
                    self.pausedAt = Date()
                }
            case .ended:
                let opts = (n.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt).map(AVAudioSession.InterruptionOptions.init) ?? []
                if opts.contains(.shouldResume), let s = self.current { self.play(s) }
            @unknown default:
                break
            }
            self.updateNowPlaying()
        }
    }

    @objc private func routeChanged(_ n: Notification) {
        guard let raw = n.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt,
              let reason = AVAudioSession.RouteChangeReason(rawValue: raw) else { return }
        // Headphones unplugged or the car's Bluetooth went away: stop, as other audio apps do.
        if reason == .oldDeviceUnavailable {
            Task { @MainActor in if !self.onReceiver, self.isActive { self.pause() } }
        }
    }
    #endif

    // MARK: Lock screen, car display, headset and steering wheel buttons

    private func configureRemoteCommands() {
        let c = MPRemoteCommandCenter.shared()
        c.playCommand.addTarget { [weak self] _ in
            Task { @MainActor in if let s = self?.current, self?.isActive == false { self?.resume(s) } }
            return .success
        }
        c.pauseCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.pause() }
            return .success
        }
        c.togglePlayPauseCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.toggle() }
            return .success
        }
        c.nextTrackCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.step(1) }
            return .success
        }
        c.previousTrackCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.step(-1) }
            return .success
        }
        c.changePlaybackPositionCommand.isEnabled = false
        c.skipForwardCommand.isEnabled = false
        c.skipBackwardCommand.isEnabled = false
    }

    private func updateNowPlaying() {
        guard let s = current else {
            MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
            return
        }
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: track ?? s.name,
            MPMediaItemPropertyArtist: track == nil ? "TT Radio" : s.name,
            MPNowPlayingInfoPropertyIsLiveStream: true,
            MPNowPlayingInfoPropertyPlaybackRate: status == .playing ? 1.0 : 0.0,
            MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.audio.rawValue,
        ]
        if let artwork { info[MPMediaItemPropertyArtwork] = artwork }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info
        #if os(iOS)
        MPNowPlayingInfoCenter.default().playbackState = isActive ? .playing : .paused
        #endif
    }

    private func loadArtwork(for s: Station) {
        artwork = nil
        guard let url = s.logoURL else { return }
        Task {
            guard let (data, _) = try? await URLSession.shared.data(from: url) else { return }
            #if os(iOS)
            guard let img = UIImage(data: data), current?.id == s.id else { return }
            artwork = MPMediaItemArtwork(boundsSize: img.size) { _ in img }
            #endif
            updateNowPlaying()
        }
    }

    fileprivate func setTrack(_ raw: String) {
        guard let s = current else { return }
        var t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        // Turkish Shoutcast servers often send Latin-5 text that arrives as Latin-1.
        if s.country == "TR" {
            let map: [Character: Character] = ["Ð": "Ğ", "Ý": "İ", "Þ": "Ş", "ð": "ğ", "ý": "ı", "þ": "ş"]
            t = String(t.map { map[$0] ?? $0 })
        }
        let norm: (String) -> String = { $0.lowercased().filter { $0.isLetter || $0.isNumber } }
        let n = norm(t), sn = norm(s.name)
        let useless = t.isEmpty || n.isEmpty || n.contains(sn) || sn.contains(n)
            || t.range(of: #"^\d+\s*-\s*\d+$"#, options: .regularExpression) != nil || t.contains("nrjaudio_")
        let value = useless ? nil : t
        if value != track {
            track = value
            updateNowPlaying()
        }
    }
}

extension Player: AVPlayerItemMetadataOutputPushDelegate {
    nonisolated func metadataOutput(_ output: AVPlayerItemMetadataOutput, didOutputTimedMetadataGroups groups: [AVTimedMetadataGroup], from track: AVPlayerItemTrack?) {
        // ICY StreamTitle and HLS ID3 titles both arrive here.
        var title: String?
        var artist: String?
        for g in groups {
            for item in g.items {
                let key = item.identifier?.rawValue ?? ""
                let value = item.stringValue
                if key.contains("StreamTitle") || item.commonKey == .commonKeyTitle {
                    title = value ?? title
                } else if item.commonKey == .commonKeyArtist {
                    artist = value ?? artist
                }
            }
        }
        guard var t = title else { return }
        if let a = artist, !a.isEmpty, !t.contains(a) { t = "\(a) - \(t)" }
        let text = t
        Task { @MainActor in self.setTrack(text) }
    }
}
