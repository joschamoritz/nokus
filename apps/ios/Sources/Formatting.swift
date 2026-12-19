import Foundation
import SwiftUI
import UIKit

/// Notenfelder zeigen echte Minuszeichen (DESIGN.md), der Kern bekommt weiter den Bindestrich.
extension Binding where Value == String {
    var gradeGlyphs: Binding<String> {
        Binding(get: { wrappedValue.replacingOccurrences(of: "-", with: "\u{2212}") },
                set: { wrappedValue = $0.replacingOccurrences(of: "\u{2212}", with: "-") })
    }
}

/// Kernfehler lesbar anzeigen (C-Punkt, zweite Runde): Die erzeugte Bindung (uniffi 0.28,
/// ErrorTemplate.swift) setzt `errorDescription = String(reflecting: self)`, das zeigte
/// „NokusError.InvalidInput(message: …)“. `String(reflecting:)` nimmt diese Beschreibung, also
/// erscheint überall nur die Meldung.
extension NokusError: CustomDebugStringConvertible {
    public var debugDescription: String {
        switch self {
        case .InvalidKey(let message), .WrongKeyOrCorrupt(let message), .SchemaTooNew(let message),
             .InvalidInput(let message), .Storage(let message), .SeparateSetup(let message):
            return message
        }
    }
}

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

/// Farben nach DESIGN.md (Sprache C). Hell/Dunkel über dynamische UIColor.
enum Theme {
    private static func dyn(_ light: UInt32, _ dark: UInt32) -> Color {
        func c(_ hex: UInt32) -> UIColor {
            UIColor(red: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
                    blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
        }
        return Color(UIColor { $0.userInterfaceStyle == .dark ? c(dark) : c(light) })
    }

    /// Einstellung „Farben aus“ (DESIGN.md, Color Palettes): Grün, Rostrot und Ocker fallen auf
    /// neutrale Töne zurück. Gilt auch, wenn das System „Ohne Farbe unterscheiden“ verlangt.
    static let colorsOffKey = "colorsOff"

    static var colorsOff: Bool {
        UserDefaults.standard.bool(forKey: colorsOffKey) || UIAccessibility.shouldDifferentiateWithoutColor
    }

    /// Signalfarbe mit neutralem Ersatz bei „Farben aus“: Text → `text`, Fläche → `bg-hover`,
    /// Rand → `line-strong`. Information geht dabei nicht verloren (Glyphe, Position, Wort).
    private enum Role { case main, soft, line }

    private static func signal(_ light: UInt32, _ dark: UInt32, _ role: Role) -> Color {
        func c(_ hex: UInt32) -> UIColor {
            UIColor(red: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
                    blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
        }
        let neutral: (UInt32, UInt32) = switch role {
        case .main: (0x18181B, 0xECECEE)
        case .soft: (0xEDEDF0, 0x212126)
        case .line: (0xD1D1D6, 0x34343B)
        }
        return Color(UIColor { t in
            let isDark = t.userInterfaceStyle == .dark
            if colorsOff { return c(isDark ? neutral.1 : neutral.0) }
            return c(isDark ? dark : light)
        })
    }

    static let accent = dyn(0x3A4FB0, 0x93A6F2)
    static let accentSoft = dyn(0xEDF0FA, 0x1D2240)
    /// Text auf `accent`: hell weiß, dunkel fast schwarz (weiß auf #93A6F2 hätte nur 2,3:1)
    static let onAccent = dyn(0xFFFFFF, 0x121214)
    static let pos = signal(0x2D6A4F, 0x82C7A2, .main)
    static let posSoft = signal(0xE8F2EC, 0x16271E, .soft)
    static let posLine = signal(0xA9CDB8, 0x2F5A43, .line)
    static let neg = signal(0x9A4420, 0xE6A47F, .main)
    static let negSoft = signal(0xF7ECE5, 0x2C1C14, .soft)
    static let negLine = signal(0xDDB8A3, 0x5E3A27, .line)
    static let late = signal(0x7A5A00, 0xE0C068, .main)
    static let lateSoft = signal(0xF6EFD9, 0x2E2610, .soft)
    static let line = dyn(0xE4E4E7, 0x26262B)
    static let lineStrong = dyn(0xD1D1D6, 0x34343B)
    static let sunk = dyn(0xF1F1F3, 0x18181B)
    static let hover = dyn(0xEDEDF0, 0x212126)
    static let text2 = dyn(0x52525B, 0xA8A8B0)
    static let text3 = dyn(0x6B6B74, 0x8C8C95)
    /// Rückgängig-Hinweis, dunkel invertiert (DESIGN.md `toast-bg`/`toast-text`)
    static let toastBg = dyn(0x27272A, 0xECECEE)
    static let toastText = dyn(0xF4F4F5, 0x18181B)
    /// Ränder und Striche, die Information tragen (Anwesend-Ring, leere Stunde in der Punktreihe,
    /// leere Notenzelle): ≥ 3:1 wie Guardrail 4 für Symbole. `line-strong` (1,5:1) nur für Zierränder.
    /// Hell 3,7:1 auf weiß, 3,2:1 auf `accent-soft`; dunkel 4,5:1 auf schwarz, 3,4:1 auf `accent-soft`.
    static let lineInfo = dyn(0x85858D, 0x74747E)

    /// Wert für VoiceOver und Sprachsteuerung: „plus plus“ statt „Bindestrich Bindestrich“.
    /// Noten mit Tendenz („2-“, „1+“) werden zu „2 minus“, „1 plus“. Nur Anzeige, keine Rechnung.
    static func spoken(_ value: String) -> String {
        let v = value.replacingOccurrences(of: "\u{2212}", with: "-").trimmingCharacters(in: .whitespaces)
        switch v {
        case "++": return "plus plus"
        case "+": return "plus"
        case "o": return "neutral"
        case "-": return "minus"
        case "--": return "minus minus"
        default:
            return v.replacingOccurrences(of: "+", with: " plus")
                .replacingOccurrences(of: "-", with: " minus")
                .replacingOccurrences(of: "≈", with: "ungefähr ")
        }
    }

    /// Anzeige der Eindrücke mit echtem Minuszeichen.
    static func glyph(_ value: String) -> String {
        value.replacingOccurrences(of: "-", with: "\u{2212}")
    }

    /// Höhe in der Punktreihe: ++ = 2 … −− = −2
    static func level(_ value: String) -> Int {
        switch value {
        case "++": return 2
        case "+": return 1
        case "-": return -1
        case "--": return -2
        default: return 0
        }
    }
}

/// Liest eine vom Nutzer gewählte Datei (Dateien-App) als Text.
func readPickedText(_ url: URL) throws -> String {
    let scoped = url.startAccessingSecurityScopedResource()
    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
    let data = try Data(contentsOf: url)
    if let s = String(data: data, encoding: .utf8) { return s }
    // Ältere Windows-Exporte (C-Punkt, zweite Runde): Windows-1252 statt Latin-1, sonst werden
    // „ “ – € falsch gelesen
    if let s = String(data: data, encoding: .windowsCP1252) { return s }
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
