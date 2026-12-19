import Foundation

/// The home receiver (Pioneer VSX-824), reached through the radio-server running on
/// the home Linux computer. Only available on the home Wi-Fi; elsewhere the app
/// simply plays on the phone.
@MainActor
final class HomeReceiver: ObservableObject {
    struct Device: Codable, Identifiable, Hashable {
        struct Control: Codable, Hashable { var protocol_: String?; enum CodingKeys: String, CodingKey { case protocol_ = "protocol" } }
        var ip: String
        var name: String
        var manufacturer: String?
        var model: String?
        var control: Control?
        var id: String { ip }
    }

    struct Status: Decodable {
        var power: Bool?
        var volume: Double?
        var volume_unit: String?
        var mute: Bool?
    }

    @Published private(set) var available = false
    @Published private(set) var devices: [Device] = []
    @Published var selected: Device? {
        didSet { UserDefaults.standard.set(selected?.ip, forKey: "receiver") }
    }
    @Published private(set) var status: Status?

    /// Address of radio-server on the home network; can be changed in settings later.
    var base = URL(string: UserDefaults.standard.string(forKey: "homeServer") ?? "http://10.0.0.53:8091/api/")!

    private struct Reply<T: Decodable>: Decodable { let result: T?; let error: String? }

    enum Failure: LocalizedError {
        case server(String)
        var errorDescription: String? { if case .server(let s) = self { return s }; return nil }
    }

    /// Checks whether the home server answers (quickly, so it never slows the app down).
    func refresh() async {
        var req = URLRequest(url: base.appendingPathComponent("ping"), timeoutInterval: 2)
        req.httpMethod = "GET"
        let ok = (try? await URLSession.shared.data(for: req)).map { ($0.1 as? HTTPURLResponse)?.statusCode == 200 } ?? false
        available = ok
        guard ok else {
            if selected != nil { selected = nil }
            return
        }
        if let list: [Device] = try? await call("known_devices") , !list.isEmpty {
            devices = list
        }
        if selected == nil, let ip = UserDefaults.standard.string(forKey: "receiver") {
            selected = devices.first { $0.ip == ip }
        }
        await refreshStatus()
    }

    func discover() async {
        if let list: [Device] = try? await call("discover_devices", timeout: 20), !list.isEmpty {
            devices = list
        }
    }

    func refreshStatus() async {
        guard let d = selected, d.control != nil else { status = nil; return }
        status = try? await call("device_status", ["ip": d.ip])
    }

    func play(_ s: Station) async throws {
        guard let d = selected else { return }
        let _: AnyDecodable? = try await call("play_on_device", ["ip": d.ip, "url": s.url, "title": s.name, "logo": s.logo ?? ""], timeout: 45)
        await refreshStatus()
    }

    /// The song title the home server reads from the station while the receiver plays it.
    func nowPlaying(_ s: Station) async -> String? {
        let t: String?? = try? await call("now_playing", ["url": s.url], timeout: 5)
        return t ?? nil
    }

    func stop() async throws {
        guard let d = selected else { return }
        let _: AnyDecodable? = try await call("stop_device", ["ip": d.ip])
    }

    func mute(_ on: Bool) async {
        guard let d = selected, d.control != nil else { return }
        let _: AnyDecodable? = try? await call("device_mute", ["ip": d.ip, "on": on])
        await refreshStatus()
    }

    /// The home server's equalizer, used when the receiver plays.
    func setEqualizer(_ e: EQSettings) async {
        let _: AnyDecodable? = try? await call("set_eq", ["bass": e.bass, "mid": e.mid, "treble": e.treble], timeout: 45)
    }

    func volume(up: Bool) async {
        guard let d = selected else { return }
        let _: AnyDecodable? = try? await call("device_volume", ["ip": d.ip, "up": up])
        try? await Task.sleep(nanoseconds: 300_000_000)
        await refreshStatus()
    }

    func power() async {
        guard let d = selected else { return }
        let on = !(status?.power ?? false)
        let _: AnyDecodable? = try? await call("device_power", ["ip": d.ip, "on": on])
        try? await Task.sleep(nanoseconds: on ? 3_000_000_000 : 800_000_000)
        await refreshStatus()
    }

    var volumeText: String {
        guard let s = status else { return L("Volume", "Ses") }
        if s.power == false { return L("Standby", "Beklemede") }
        if s.mute == true { return L("Muted", "Sessiz") }
        guard let v = s.volume else { return L("Volume", "Ses") }
        return s.volume_unit == "dB" ? String(format: "%.1f dB", v) : String(Int(v))
    }

    /// Plain words for what went wrong, for the status line.
    func describe(_ error: Error) -> String {
        let text = (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
        let lower = text.lowercased()
        let name = selected?.name ?? L("The receiver", "Amfi")
        if lower.contains("route") || lower.contains("timed out") || lower.contains("refused") || lower.contains("answer") || lower.contains("connect") || lower.contains("offline") {
            return L("\(name) is not answering; it may be off. Switch it on, or choose This iPhone.",
                     "\(name) yanıt vermiyor, kapalı olabilir. Açın ya da Bu iPhone'u seçin.")
        }
        return text
    }

    private func call<T: Decodable>(_ cmd: String, _ args: [String: Any] = [:], timeout: TimeInterval = 12) async throws -> T? {
        var req = URLRequest(url: base.appendingPathComponent(cmd), timeoutInterval: timeout)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: args)
        let (data, _) = try await URLSession.shared.data(for: req)
        let r = try JSONDecoder().decode(Reply<T>.self, from: data)
        if let e = r.error { throw Failure.server(e) }
        return r.result
    }
}

/// Accepts any JSON value (for replies whose content we do not need).
struct AnyDecodable: Decodable {
    init(from decoder: Decoder) throws {}
}
