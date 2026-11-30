import SwiftUI

/// Sortierung und Fach der Lerngruppen nach ihrem Namen („9b Deutsch“, „Q1 Deutsch G3“).
enum CourseName {
    /// Klasse/Stufe am Anfang des Namens?
    static func isClass(_ token: String) -> Bool {
        let t = token.uppercased()
        if ["EF", "Q1", "Q2", "E1", "E2"].contains(t) { return true }
        return t.first?.isNumber == true
    }

    /// Natürliche Reihenfolge: 5 … 10, dann EF, Q1, Q2, dann alles andere.
    static func sortKey(_ label: String) -> (Int, Int, String) {
        let first = label.split(separator: " ").first.map(String.init) ?? label
        let t = first.uppercased()
        switch t {
        case "EF", "E1", "E2": return (1, 0, label)
        case "Q1": return (2, 0, label)
        case "Q2": return (3, 0, label)
        default:
            let digits = t.prefix { $0.isNumber }
            if let n = Int(digits) { return (0, n, label) }
            return (4, 0, label)
        }
    }

    static func sorted(_ courses: [CourseInfo]) -> [CourseInfo] {
        courses.sorted { sortKey($0.label) < sortKey($1.label) }
    }

    /// Fach aus dem Namen: das erste Wort nach der Klasse („9b Deutsch“ → „Deutsch“).
    static func subject(_ label: String) -> String {
        let tokens = label.split(separator: " ").map(String.init)
        guard let first = tokens.first else { return label }
        if isClass(first), tokens.count > 1 { return tokens[1] }
        return first
    }
}

/// Fächerfarben: frei wählbar je Fach, gespeichert in der Datenbank und mit dem PC abgeglichen
/// (keine Personendaten). Die Palette ist am PC gleich (apps/desktop/ui, PALETTE).
enum SubjectPalette {
    static let colors: [(name: String, light: UInt32, dark: UInt32)] = [
        ("Tinte", 0x3A4FB0, 0x93A6F2),
        ("Grün", 0x2D6A4F, 0x82C7A2),
        ("Rost", 0x9A4420, 0xE6A47F),
        ("Ocker", 0x8A6D00, 0xE0C068),
        ("Violett", 0x6B4FA0, 0xB9A3E6),
        ("Petrol", 0x1F6F7A, 0x7CC6CF),
        ("Rosé", 0xA0466A, 0xE59BB8),
        ("Grau", 0x5C5C66, 0xA8A8B0),
    ]

    static func color(_ index: Int) -> Color {
        let c = colors[index % colors.count]
        return Color(UIColor { trait in
            let hex = trait.userInterfaceStyle == .dark ? c.dark : c.light
            return UIColor(red: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
                           blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
        })
    }

    /// Frühere Ablage in den App-Einstellungen (nur noch zum einmaligen Übernehmen in die Datenbank).
    private static let legacyKey = "subjectColors"

    static func loadLegacy() -> [String: Int] {
        (UserDefaults.standard.dictionary(forKey: legacyKey) as? [String: Int]) ?? [:]
    }

    static func clearLegacy() {
        UserDefaults.standard.removeObject(forKey: legacyKey)
    }
}

/// Farbiger Punkt vor einer Lerngruppe (leer, wenn keine Farbe gewählt ist).
struct SubjectDot: View {
    let color: Color?
    var body: some View {
        Circle()
            .fill(color ?? Color.clear)
            .overlay(Circle().stroke(color == nil ? Theme.lineStrong : Color.clear, lineWidth: 1))
            .frame(width: 10, height: 10)
    }
}
