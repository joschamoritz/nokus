import Foundation
import SwiftUI

/// Datum als `JJJJ-MM-TT` – so erwartet es der Kern.
enum ISODay {
    private static let formatter: DateFormatter = {
        let f = DateFormatter()
        f.calendar = Calendar(identifier: .gregorian)
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = TimeZone(identifier: "Europe/Berlin")
        f.dateFormat = "yyyy-MM-dd"
        return f
    }()

    static func string(_ date: Date) -> String { formatter.string(from: date) }
    static func date(_ string: String) -> Date? { formatter.date(from: string) }

    /// Anzeige wie „Fr 27.11.“
    static func short(_ string: String) -> String {
        guard let d = date(string) else { return string }
        return d.formatted(.dateTime.weekday(.abbreviated).day().month(.twoDigits).locale(Locale(identifier: "de_DE")))
    }
}

enum Labels {
    static let weekdays = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"]

    static func weekday(_ n: UInt8) -> String {
        Int(n) < weekdays.count ? weekdays[Int(n)] : "?"
    }

    static func pattern(_ p: String) -> String {
        switch p {
        case "odd": return "uW"
        case "even": return "gW"
        default: return "jede Woche"
        }
    }

    static func periods(_ p: [UInt32]) -> String {
        p.isEmpty ? "–" : p.map { String($0) }.joined(separator: "./") + "."
    }

    static func status(_ s: String) -> String {
        switch s {
        case "cancelled": return "entfällt"
        case "moved": return "verlegt"
        case "special": return "Sonderform"
        case "held": return "gehalten"
        default: return ""
        }
    }
}

/// Farben nach DESIGN.md (Sprache C) – Auszug für M1.
enum Theme {
    static let accent = Color(red: 0x3A / 255, green: 0x4F / 255, blue: 0xB0 / 255)
    static let neg = Color(red: 0x9A / 255, green: 0x44 / 255, blue: 0x20 / 255)
}

/// Liest eine vom Nutzer gewählte Datei (Dateien-App) als Text.
func readPickedText(_ url: URL) throws -> String {
    let scoped = url.startAccessingSecurityScopedResource()
    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
    let data = try Data(contentsOf: url)
    if let s = String(data: data, encoding: .utf8) { return s }
    if let s = String(data: data, encoding: .isoLatin1) { return s }
    throw CocoaError(.fileReadInapplicableStringEncoding)
}

/// Lädt einen WebUntis-Kalenderlink (webcal:// wird zu https://).
func fetchCalendar(_ link: String) async throws -> String {
    var text = link.trimmingCharacters(in: .whitespacesAndNewlines)
    if text.lowercased().hasPrefix("webcal://") {
        text = "https://" + String(text.dropFirst("webcal://".count))
    }
    guard let url = URL(string: text), url.scheme == "https" else {
        throw URLError(.badURL)
    }
    let (data, _) = try await URLSession.shared.data(from: url)
    guard let s = String(data: data, encoding: .utf8) else {
        throw CocoaError(.fileReadInapplicableStringEncoding)
    }
    return s
}
