import AVFoundation
import AudioToolbox
import os

/// Plays an Icecast/Shoutcast stream (MP3 or AAC) through AVAudioEngine, so the sound
/// can pass through an equalizer. AVPlayer cannot do that for live streams.
///
/// The stream is read with URLSession, song titles are taken out of the ICY metadata,
/// AudioFileStream splits the bytes into packets and AVAudioConverter decodes them.
/// Playback starts once a little sound is buffered; when the buffer runs dry it waits
/// for a bigger cushion before playing again.
final class StreamEngine: NSObject, URLSessionDataDelegate {
    enum Event {
        case playing
        case buffering(have: Double, want: Double)
        case failed(String)
        case title(String)
    }

    /// Called on the main queue.
    var onEvent: ((Event) -> Void)?

    private let engine = AVAudioEngine()
    private let node = AVAudioPlayerNode()
    private let eq = AVAudioUnitEQ(numberOfBands: 3)
    private let queue = DispatchQueue(label: "radio.stream-engine")
    private var session: URLSession?
    private var task: URLSessionDataTask?
    private var fileStream: AudioFileStreamID?
    private var converter: AVAudioConverter?
    private var inFormat: AVAudioFormat?
    private var outFormat: AVAudioFormat?
    private var maxPacketSize: UInt32 = 4096
    private var framesPerPacket: UInt32 = 1152
    private var graphReady = false

    // ICY metadata.
    private var metaInterval = 0
    private var untilMeta = 0
    private var metaLeft = -1
    private var metaBytes = Data()

    // Buffering.
    private var scheduledFrames: Int64 = 0
    private var started = false
    private var waiting = true
    private var stopped = false
    private var lastData = Date()
    private var lastReport = Date.distantPast
    private var watchdog: DispatchSourceTimer?
    private let firstStart = 1.5
    private let cushion: Double

    init(cushion: Double) {
        self.cushion = cushion
        super.init()
        engine.attach(node)
        engine.attach(eq)
        eq.bands[0].filterType = .lowShelf
        eq.bands[0].frequency = 100
        eq.bands[1].filterType = .parametric
        eq.bands[1].frequency = 1_000
        eq.bands[1].bandwidth = 1.5
        eq.bands[2].filterType = .highShelf
        eq.bands[2].frequency = 8_000
        for b in eq.bands { b.bypass = false; b.gain = 0 }
        NotificationCenter.default.addObserver(self, selector: #selector(configurationChanged), name: .AVAudioEngineConfigurationChange, object: engine)
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    // MARK: Control

    func start(_ url: URL) {
        queue.async { [self] in
            var req = URLRequest(url: url, timeoutInterval: 15)
            req.setValue("1", forHTTPHeaderField: "Icy-MetaData")
            req.setValue("Radio/1.0 (iPhone)", forHTTPHeaderField: "User-Agent")
            let ops = OperationQueue()
            ops.underlyingQueue = queue
            ops.maxConcurrentOperationCount = 1
            let config = URLSessionConfiguration.default
            config.timeoutIntervalForRequest = 15
            session = URLSession(configuration: config, delegate: self, delegateQueue: ops)
            task = session?.dataTask(with: req)
            lastData = Date()
            task?.resume()
            let timer = DispatchSource.makeTimerSource(queue: queue)
            timer.schedule(deadline: .now() + 1, repeating: 1)
            timer.setEventHandler { [weak self] in self?.tick() }
            timer.resume()
            watchdog = timer
        }
    }

    func stop() {
        queue.sync { [self] in
            stopped = true
            watchdog?.cancel()
            watchdog = nil
            task?.cancel()
            session?.invalidateAndCancel()
            session = nil
            node.stop()
            engine.stop()
            if let fs = fileStream { AudioFileStreamClose(fs) }
            fileStream = nil
            converter = nil
        }
    }

    func setEqualizer(_ e: EQSettings) {
        eq.bands[0].gain = Float(e.bass)
        eq.bands[1].gain = Float(e.mid)
        eq.bands[2].gain = Float(e.treble)
        // Leave headroom for boosts so loud passages do not clip.
        eq.globalGain = -Float(max(0, max(e.bass, max(e.mid, e.treble)))) * 0.6
    }

    func setMuted(_ on: Bool) {
        engine.mainMixerNode.outputVolume = on ? 0 : 1
    }

    // MARK: Network

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            completionHandler(.cancel)
            fail("HTTP \((response as? HTTPURLResponse)?.statusCode ?? 0)")
            return
        }
        metaInterval = Int(http.value(forHTTPHeaderField: "icy-metaint") ?? "") ?? 0
        untilMeta = metaInterval
        let type = (http.value(forHTTPHeaderField: "Content-Type") ?? "").lowercased()
        let hint: AudioFileTypeID = type.contains("aac") ? kAudioFileAAC_ADTSType : type.contains("mpeg") || type.contains("mp3") ? kAudioFileMP3Type : 0
        let me = Unmanaged.passUnretained(self).toOpaque()
        var fs: AudioFileStreamID?
        let err = AudioFileStreamOpen(me, { client, stream, prop, _ in
            Unmanaged<StreamEngine>.fromOpaque(client).takeUnretainedValue().property(stream, prop)
        }, { client, bytes, packets, data, descs in
            Unmanaged<StreamEngine>.fromOpaque(client).takeUnretainedValue().packets(bytes, packets, data, descs)
        }, hint, &fs)
        guard err == noErr, let fs else {
            completionHandler(.cancel)
            fail("stream open \(err)")
            return
        }
        fileStream = fs
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard !stopped else { return }
        lastData = Date()
        if metaInterval > 0 { feedWithMetadata(data) } else { parse(data) }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard !stopped else { return }
        // A live stream never ends on its own: any end is a dropped connection.
        fail(error?.localizedDescription ?? "stream ended")
    }

    /// Takes the ICY metadata blocks out of the audio bytes and reads the song titles.
    private func feedWithMetadata(_ data: Data) {
        var i = data.startIndex
        while i < data.endIndex {
            if metaLeft >= 0 {
                if metaLeft == 0 {
                    // The length byte: 16 bytes per unit.
                    metaLeft = Int(data[i]) * 16
                    i += 1
                    if metaLeft == 0 { metaLeft = -1; untilMeta = metaInterval }
                    continue
                }
                let n = min(metaLeft, data.endIndex - i)
                metaBytes.append(data[i..<(i + n)])
                i += n
                metaLeft -= n
                if metaLeft == 0 {
                    readTitle(metaBytes)
                    metaBytes.removeAll()
                    metaLeft = -1
                    untilMeta = metaInterval
                }
                continue
            }
            let n = min(untilMeta, data.endIndex - i)
            if n > 0 { parse(data[i..<(i + n)]) }
            i += n
            untilMeta -= n
            if untilMeta == 0 { metaLeft = 0 }
        }
    }

    private func readTitle(_ d: Data) {
        let text = String(data: d, encoding: .utf8) ?? String(data: d, encoding: .isoLatin1) ?? ""
        guard let r = text.range(of: "StreamTitle='") else { return }
        let rest = text[r.upperBound...]
        let end = rest.range(of: "';")?.lowerBound ?? rest.endIndex
        let title = String(rest[..<end])
        DispatchQueue.main.async { [weak self] in self?.onEvent?(.title(title)) }
    }

    private func parse(_ d: Data) {
        guard let fs = fileStream, !d.isEmpty else { return }
        d.withUnsafeBytes { raw in
            _ = AudioFileStreamParseBytes(fs, UInt32(raw.count), raw.baseAddress, [])
        }
    }

    // MARK: Decoding

    private func property(_ fs: AudioFileStreamID, _ prop: AudioFileStreamPropertyID) {
        guard prop == kAudioFileStreamProperty_ReadyToProducePackets else { return }
        var asbd = AudioStreamBasicDescription()
        // Prefer the richest playable format the stream offers (HE-AAC over plain AAC).
        var listSize: UInt32 = 0
        var writable: DarwinBoolean = false
        if AudioFileStreamGetPropertyInfo(fs, kAudioFileStreamProperty_FormatList, &listSize, &writable) == noErr, listSize > 0 {
            let count = Int(listSize) / MemoryLayout<AudioFormatListItem>.size
            var list = [AudioFormatListItem](repeating: AudioFormatListItem(), count: count)
            if AudioFileStreamGetProperty(fs, kAudioFileStreamProperty_FormatList, &listSize, &list) == noErr {
                var index: UInt32 = 0
                var indexSize = UInt32(MemoryLayout<UInt32>.size)
                if AudioFormatGetProperty(kAudioFormatProperty_FirstPlayableFormatFromList, listSize, &list, &indexSize, &index) == noErr,
                   Int(index) < count {
                    asbd = list[Int(index)].mASBD
                }
            }
        }
        if asbd.mFormatID == 0 {
            var size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
            guard AudioFileStreamGetProperty(fs, kAudioFileStreamProperty_DataFormat, &size, &asbd) == noErr else {
                fail("no audio format")
                return
            }
        }
        var packetSize: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        if AudioFileStreamGetProperty(fs, kAudioFileStreamProperty_PacketSizeUpperBound, &size, &packetSize) == noErr, packetSize > 0 {
            maxPacketSize = packetSize
        } else if AudioFileStreamGetProperty(fs, kAudioFileStreamProperty_MaximumPacketSize, &size, &packetSize) == noErr, packetSize > 0 {
            maxPacketSize = packetSize
        }
        framesPerPacket = asbd.mFramesPerPacket > 0 ? asbd.mFramesPerPacket : 1152
        guard let input = AVAudioFormat(streamDescription: &asbd),
              let output = AVAudioFormat(standardFormatWithSampleRate: asbd.mSampleRate, channels: max(1, min(2, asbd.mChannelsPerFrame))),
              let conv = AVAudioConverter(from: input, to: output) else {
            fail("cannot decode this stream")
            return
        }
        inFormat = input
        outFormat = output
        converter = conv
        engine.connect(node, to: eq, format: output)
        engine.connect(eq, to: engine.mainMixerNode, format: output)
        engine.prepare()
        do {
            try engine.start()
            graphReady = true
        } catch {
            fail("audio engine: \(error.localizedDescription)")
        }
    }

    private func packets(_ bytes: UInt32, _ count: UInt32, _ data: UnsafeRawPointer, _ descs: UnsafeMutablePointer<AudioStreamPacketDescription>?) {
        guard graphReady, let input = inFormat, let output = outFormat, let conv = converter, let descs, count > 0 else { return }
        let compressed = AVAudioCompressedBuffer(format: input, packetCapacity: AVAudioPacketCount(count), maximumPacketSize: Int(max(maxPacketSize, bytes)))
        memcpy(compressed.data, data, Int(bytes))
        if let pd = compressed.packetDescriptions {
            for i in 0..<Int(count) { pd[i] = descs[i] }
        }
        compressed.packetCount = AVAudioPacketCount(count)
        compressed.byteLength = bytes
        let capacity = AVAudioFrameCount(count) * max(framesPerPacket, 1024) * 2
        guard let pcm = AVAudioPCMBuffer(pcmFormat: output, frameCapacity: capacity) else { return }
        var fed = false
        var error: NSError?
        let status = conv.convert(to: pcm, error: &error) { _, outStatus in
            if fed {
                outStatus.pointee = .noDataNow
                return nil
            }
            fed = true
            outStatus.pointee = .haveData
            return compressed
        }
        guard status != .error, pcm.frameLength > 0 else { return }
        let frames = Int64(pcm.frameLength)
        scheduledFrames += frames
        node.scheduleBuffer(pcm) { [weak self] in
            self?.queue.async {
                guard let self, !self.stopped else { return }
                self.scheduledFrames -= frames
                self.checkUnderrun()
            }
        }
        checkStart()
    }

    // MARK: Buffering

    private var bufferedSeconds: Double {
        guard let f = outFormat else { return 0 }
        return Double(scheduledFrames) / f.sampleRate
    }

    private func checkStart() {
        guard waiting, !stopped else { return }
        let want = started ? cushion : firstStart
        let have = bufferedSeconds
        if have >= want {
            waiting = false
            started = true
            if !engine.isRunning { try? engine.start() }
            node.play()
            DispatchQueue.main.async { [weak self] in self?.onEvent?(.playing) }
        } else if started, Date().timeIntervalSince(lastReport) > 0.5 {
            lastReport = Date()
            DispatchQueue.main.async { [weak self] in self?.onEvent?(.buffering(have: have, want: want)) }
        }
    }

    private func checkUnderrun() {
        guard !waiting, !stopped, bufferedSeconds < 0.15 else { return }
        // Out of sound: hold playback until the cushion is full again.
        waiting = true
        node.pause()
        let want = cushion
        DispatchQueue.main.async { [weak self] in self?.onEvent?(.buffering(have: 0, want: want)) }
    }

    private var ticks = 0

    private func tick() {
        guard !stopped else { return }
        ticks += 1
        if ticks % 10 == 0 {
            Logger(subsystem: "com.tamertatlici.radio", category: "stream").notice("buffered \(String(format: "%.1f", self.bufferedSeconds)) s, playing \(!self.waiting)")
        }
        // Nothing arriving for 15 seconds: the connection is gone.
        if Date().timeIntervalSince(lastData) > 15 {
            fail("no data for 15 s")
        }
    }

    private func fail(_ why: String) {
        guard !stopped else { return }
        stopped = true
        watchdog?.cancel()
        task?.cancel()
        node.stop()
        engine.stop()
        DispatchQueue.main.async { [weak self] in self?.onEvent?(.failed(why)) }
    }

    @objc private func configurationChanged(_ n: Notification) {
        // The output changed (for example a car's Bluetooth connected): start the engine again.
        queue.async { [self] in
            guard !stopped, graphReady else { return }
            try? engine.start()
            if !waiting { node.play() }
        }
    }
}
