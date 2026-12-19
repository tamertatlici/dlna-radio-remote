import Foundation

/// Favorites, stations the user added, and search in the free Radio Browser directory.
@MainActor
final class Library: ObservableObject {
    @Published private(set) var favorites: [String]
    @Published private(set) var custom: [Station]
    @Published var results: [Station] = []
    @Published var searching = false
    @Published var searchError: String?

    private let catalogue = Catalogue.shared
    private var found: [String: Station] = [:]
    private var backupCache: [String: [String]] = [:]
    private let defaults = UserDefaults.standard

    init() {
        favorites = defaults.stringArray(forKey: "favorites") ?? Catalogue.shared.favorites
        if let d = defaults.data(forKey: "custom"), let c = try? JSONDecoder().decode([Station].self, from: d) {
            custom = c
        } else {
            custom = []
        }
    }

    var collections: [Collection] { catalogue.collections }

    func station(_ id: String) -> Station? {
        catalogue.stations.first { $0.id == id } ?? custom.first { $0.id == id } ?? found[id]
    }

    var favoriteStations: [Station] { favorites.compactMap(station) }

    var allStations: [Station] { catalogue.stations + custom }

    func isFavorite(_ s: Station) -> Bool { favorites.contains(s.id) }

    func toggleFavorite(_ s: Station) {
        if let i = favorites.firstIndex(of: s.id) {
            favorites.remove(at: i)
        } else {
            keep(s)
            favorites.append(s.id)
        }
        save()
    }

    func moveFavorites(from: IndexSet, to: Int) {
        favorites.move(fromOffsets: from, toOffset: to)
        save()
    }

    func add(name: String, url: String) -> Station? {
        let n = name.trimmingCharacters(in: .whitespaces)
        let u = url.trimmingCharacters(in: .whitespaces)
        guard !n.isEmpty, let parsed = URL(string: u), ["http", "https"].contains(parsed.scheme?.lowercased() ?? "") else { return nil }
        let s = Station(id: "c-\(Int(Date().timeIntervalSince1970))", name: n, url: u, logo: nil, country: nil)
        custom.append(s)
        favorites.append(s.id)
        save()
        return s
    }

    private func keep(_ s: Station) {
        if catalogue.stations.contains(where: { $0.id == s.id }) || custom.contains(where: { $0.id == s.id }) { return }
        custom.append(s)
    }

    private func save() {
        defaults.set(favorites, forKey: "favorites")
        if let d = try? JSONEncoder().encode(custom) { defaults.set(d, forKey: "custom") }
    }

    // MARK: Radio Browser search

    private struct RBStation: Decodable {
        let stationuuid: String
        let name: String
        let url: String
        let url_resolved: String?
        let favicon: String?
        let countrycode: String?
    }

    private static let hosts = ["de1.api.radio-browser.info", "fi1.api.radio-browser.info", "de2.api.radio-browser.info"]

    /// Other links for the same station in the Radio Browser directory, best first.
    func backups(for s: Station) async -> [String] {
        if let cached = backupCache[s.id] { return cached }
        var c = URLComponents()
        c.scheme = "https"
        c.path = "/json/stations/search"
        c.queryItems = [URLQueryItem(name: "name", value: s.name), URLQueryItem(name: "nameExact", value: "true"),
                        URLQueryItem(name: "hidebroken", value: "true"), URLQueryItem(name: "order", value: "votes"),
                        URLQueryItem(name: "reverse", value: "true"), URLQueryItem(name: "limit", value: "10")]
        for host in Self.hosts {
            c.host = host
            guard let url = c.url else { continue }
            var req = URLRequest(url: url, timeoutInterval: 6)
            req.setValue("Radio/1.0 (iOS)", forHTTPHeaderField: "User-Agent")
            guard let (data, resp) = try? await URLSession.shared.data(for: req),
                  (resp as? HTTPURLResponse)?.statusCode == 200,
                  let rows = try? JSONDecoder().decode([RBStation].self, from: data) else { continue }
            var links: [String] = []
            for r in rows where s.country == nil || r.countrycode == nil || r.countrycode == s.country {
                for u in [r.url_resolved ?? "", r.url] where u.hasPrefix("http") && u != s.url && !links.contains(u) {
                    links.append(u)
                }
            }
            backupCache[s.id] = links
            return links
        }
        return []
    }

    func search(_ text: String, country: String) async {
        let q = text.trimmingCharacters(in: .whitespaces)
        guard !q.isEmpty || !country.isEmpty else { results = []; return }
        searching = true
        searchError = nil
        defer { searching = false }
        var items = [URLQueryItem(name: "hidebroken", value: "true"), URLQueryItem(name: "order", value: "clickcount"),
                     URLQueryItem(name: "reverse", value: "true"), URLQueryItem(name: "limit", value: "60")]
        if !q.isEmpty { items.append(URLQueryItem(name: "name", value: q)) }
        if !country.isEmpty { items.append(URLQueryItem(name: "countrycode", value: country)) }
        for host in Self.hosts {
            var c = URLComponents()
            c.scheme = "https"
            c.host = host
            c.path = "/json/stations/search"
            c.queryItems = items
            guard let url = c.url else { continue }
            var req = URLRequest(url: url, timeoutInterval: 8)
            req.setValue("Radio/1.0 (iOS)", forHTTPHeaderField: "User-Agent")
            do {
                let (data, resp) = try await URLSession.shared.data(for: req)
                guard (resp as? HTTPURLResponse)?.statusCode == 200 else { continue }
                let rows = try JSONDecoder().decode([RBStation].self, from: data)
                let list = rows.compactMap { r -> Station? in
                    let u = (r.url_resolved?.isEmpty == false ? r.url_resolved! : r.url)
                    guard u.hasPrefix("http") else { return nil }
                    let logo = (r.favicon ?? "").hasPrefix("https://") ? r.favicon : nil
                    let name = r.name.trimmingCharacters(in: .whitespacesAndNewlines)
                    return Station(id: "rb-\(r.stationuuid)", name: name.isEmpty ? "Radio" : name, url: u, logo: logo, country: r.countrycode)
                }
                for s in list { found[s.id] = s }
                results = list
                return
            } catch {
                continue
            }
        }
        searchError = L("Search is unavailable. Check your connection and try again.",
                        "Arama yapılamıyor. Bağlantınızı kontrol edip tekrar deneyin.")
    }
}
