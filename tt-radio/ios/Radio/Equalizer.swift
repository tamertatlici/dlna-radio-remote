import Foundation

/// Three-band equalizer settings in dB (-12...12), with named presets.
struct EQSettings: Codable, Equatable {
    var bass: Int = 0
    var mid: Int = 0
    var treble: Int = 0

    var isFlat: Bool { bass == 0 && mid == 0 && treble == 0 }

    func clamped() -> EQSettings {
        EQSettings(bass: max(-12, min(12, bass)), mid: max(-12, min(12, mid)), treble: max(-12, min(12, treble)))
    }

    static let presets: [(en: String, tr: String, eq: EQSettings)] = [
        ("Off", "Kapalı", EQSettings()),
        ("Bass", "Bas", EQSettings(bass: 6, mid: 0, treble: 1)),
        ("Vocal", "Vokal", EQSettings(bass: -2, mid: 4, treble: 2)),
        ("Bright", "Parlak", EQSettings(bass: 0, mid: 1, treble: 5)),
        ("Loudness", "Loudness", EQSettings(bass: 5, mid: -1, treble: 4)),
    ]

    static func load() -> EQSettings {
        guard let d = UserDefaults.standard.data(forKey: "eq"), let e = try? JSONDecoder().decode(EQSettings.self, from: d) else { return EQSettings() }
        return e.clamped()
    }

    func save() {
        if let d = try? JSONEncoder().encode(self) { UserDefaults.standard.set(d, forKey: "eq") }
    }
}
