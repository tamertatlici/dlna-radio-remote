import Foundation

/// One radio station. `id` is stable; stations found through search use "rb-<uuid>".
struct Station: Codable, Identifiable, Hashable {
    var id: String
    var name: String
    var url: String
    var logo: String?
    var country: String?
    /// Other links for the same station, tried when the main one fails.
    var alts: [String]? = nil

    var streamURL: URL? { URL(string: url) }
    var logoURL: URL? { logo.flatMap(URL.init(string:)) }

    /// Two letters for stations without a logo ("KISS 92.5" -> "K925").
    var monogram: String {
        let words = name.split(whereSeparator: { !$0.isLetter && !$0.isNumber && $0 != "." }).map(String.init)
        if words.count > 1, let d = words[1].first, d.isNumber {
            return (String(words[0].prefix(1)) + words[1].filter(\.isNumber).prefix(3)).uppercased()
        }
        return words.prefix(2).compactMap { $0.first.map(String.init) }.joined().uppercased()
    }
}

struct Collection: Codable, Identifiable {
    var id: String
    var en: String
    var tr: String
    var ids: [String]
    var title: String { L(en, tr) }
}

/// The built-in station list shipped with the app (Stations.json).
struct Catalogue: Codable {
    var stations: [Station]
    var favorites: [String]
    var collections: [Collection]

    static let shared: Catalogue = {
        guard let url = Bundle.main.url(forResource: "Stations", withExtension: "json"),
              let data = try? Data(contentsOf: url),
              let c = try? JSONDecoder().decode(Catalogue.self, from: data)
        else { return Catalogue(stations: [], favorites: [], collections: []) }
        return c
    }()
}

/// English or Turkish, following the phone's language.
func L(_ en: String, _ tr: String) -> String {
    let code = Locale.preferredLanguages.first?.prefix(2) ?? "en"
    return code == "tr" ? tr : en
}
