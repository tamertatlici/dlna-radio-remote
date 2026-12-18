import AVFoundation
import MediaPlayer
import Network
#if os(iOS)
import UIKit
#endif

/// Plays stations on the phone with AVPlayer. Sound goes wherever iOS routes it:
/// the speaker, AirPods, a car's Bluetooth system or an AirPlay receiver. Keeps
/// playing with the screen locked, shows the station on the lock screen and the
/// car display, and answers play/pause/next/previous from headsets and steering
/// wheel buttons.
@MainActor
final class Player: NSObject, ObservableObject {
    enum Status: Equatable {
        case idle, connecting, playing, paused, reconnecting
        case failed(String)
    }

    @Published private(set) var status: Status = .idle
    @Published private(set) var current: Station?
    @Published private(set) var track: String?
    @Published private(set) var sleepEnd: Date?

    /// Stations that next/previous step through (the list the station was chosen from).
    var queue: [Station] = []
    /// When set, stations play on the home receiver instead of the phone.
    weak var home: HomeReceiver?

    private let player = AVPlayer()
    private var output: AVPlayerItemMetadataOutput?
    private var statusObservation: NSKeyValueObservation?
    private var itemObservation: NSKeyValueObservation?
    private var retries = 0
    private var retryTask: Task<Void, Never>?
    private var sleepTask: Task<Void, Never>?
    private var pausedAt: Date?
    private var artwork: MPMediaItemArtwork?
    private let monitor = NWPathMonitor()
    private var networkUp = true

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
            Task { @MainActor in self?.networkChanged(up) }
        }
        monitor.start(queue: DispatchQueue(label: "radio.network"))
    }

    var isActive: Bool {
        switch status {
        case .connecting, .playing, .reconnecting: return true
        default: return false
        }
    }

    // MARK: Playing

    func play(_ station: Station, from list: [Station]? = nil) {
        if let list { queue = list }
        current = station
        track = nil
        retries = 0
        retryTask?.cancel()
        loadArtwork(for: station)
        if let home, home.selected != nil {
            player.pause()
            player.replaceCurrentItem(with: nil)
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

    private var titleTask: Task<Void, Never>?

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
        guard let url = station.streamURL else {
            status = .failed(L("This station's link is not valid.", "Bu istasyonun bağlantısı geçersiz."))
            return
        }
        activateSession()
        // AVPlayer asks Shoutcast/Icecast servers for song titles by itself.
        let asset = AVURLAsset(url: url, options: [AVURLAssetHTTPUserAgentKey: "Radio/1.0 (iPhone)"])
        let item = AVPlayerItem(asset: asset)
        item.preferredForwardBufferDuration = 4
        let out = AVPlayerItemMetadataOutput(identifiers: nil)
        out.setDelegate(self, queue: .main)
        item.add(out)
        output = out
        itemObservation = item.observe(\.status, options: [.new]) { [weak self] it, _ in
            let failed = it.status == .failed
            Task { @MainActor in if failed { self?.failed() } }
        }
        status = retries > 0 ? .reconnecting : .connecting
        player.replaceCurrentItem(with: item)
        player.play()
        updateNowPlaying()
    }

    func toggle() {
        if isActive { pause() } else if let s = current { resume(s) }
    }

    func pause() {
        retryTask?.cancel()
        if let home, home.selected != nil {
            Task { try? await home.stop() }
        }
        player.pause()
        pausedAt = Date()
        status = .paused
        updateNowPlaying()
    }

    private func resume(_ s: Station) {
        // A live stream paused for a while is restarted, so it plays what is on air now.
        if home?.selected == nil, player.currentItem != nil, let p = pausedAt, Date().timeIntervalSince(p) < 10 {
            player.play()
            status = .connecting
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

    // MARK: Recovery

    private func timeControlChanged(_ s: AVPlayer.TimeControlStatus) {
        guard home?.selected == nil else { return }
        switch s {
        case .playing:
            status = .playing
            retries = 0
        case .waitingToPlayAtSpecifiedRate:
            if status == .playing { status = .reconnecting }
        case .paused:
            break
        @unknown default:
            break
        }
        updateNowPlaying()
    }

    private func failed() {
        guard let s = current, isActive || status == .reconnecting else { return }
        retries += 1
        if retries > 6 {
            status = .failed(L("This station is not answering. Try another one.", "Bu istasyon yanıt vermiyor. Başka bir istasyon deneyin."))
            updateNowPlaying()
            return
        }
        status = .reconnecting
        let delay = min(15.0, pow(2.0, Double(retries - 1)))
        retryTask?.cancel()
        retryTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
            guard !Task.isCancelled, let self, self.current?.id == s.id, self.status == .reconnecting else { return }
            self.start(s)
        }
    }

    @objc private func itemFailed(_ n: Notification) {
        Task { @MainActor in self.failed() }
    }

    @objc private func itemEnded(_ n: Notification) {
        // A live stream that "ends" has dropped; reconnect.
        Task { @MainActor in self.failed() }
    }

    private func networkChanged(_ up: Bool) {
        defer { networkUp = up }
        guard up, !networkUp, home?.selected == nil, let s = current else { return }
        if status == .reconnecting || status == .playing {
            retries = 0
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
                if self.isActive { self.status = .paused; self.pausedAt = Date() }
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
            Task { @MainActor in if self.home?.selected == nil, self.isActive { self.pause() } }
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
