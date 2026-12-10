import SwiftUI

/// Selbst gewählte Schnellzugriffe in der Seitenleiste (je Gerät, Reihenfolge wie gewählt).
enum Shortcut: Hashable {
    case week
    case lesson
    case courseBook(String)

    static let key = "sidebarShortcuts"

    var token: String {
        switch self {
        case .week: "week"
        case .lesson: "lesson"
        case .courseBook(let id): "book:\(id)"
        }
    }

    init?(token: String) {
        switch token {
        case "week": self = .week
        case "lesson": self = .lesson
        default:
            guard token.hasPrefix("book:") else { return nil }
            let id = String(token.dropFirst("book:".count))
            guard !id.isEmpty else { return nil }
            self = .courseBook(id)
        }
    }

    static func parse(_ raw: String) -> [Shortcut] {
        raw.split(separator: ",").compactMap { Shortcut(token: String($0)) }
    }

    static func serialize(_ list: [Shortcut]) -> String {
        list.map(\.token).joined(separator: ",")
    }
}

/// Seitenleiste → „Schnellzugriffe anpassen“.
struct ShortcutsSettingsView: View {
    @Bindable var model: AppModel
    @AppStorage(Shortcut.key) private var raw = ""
    @Environment(\.dismiss) private var dismiss

    private var chosen: [Shortcut] { Shortcut.parse(raw) }

    private func binding(_ s: Shortcut) -> Binding<Bool> {
        Binding(
            get: { chosen.contains(s) },
            set: { on in
                var list = chosen.filter { $0 != s }
                if on { list.append(s) }
                raw = Shortcut.serialize(list)
            })
    }

    var body: some View {
        Form {
            Section {
                Toggle(isOn: binding(.week)) {
                    Label("Woche", systemImage: "calendar.day.timeline.left")
                }
                Toggle(isOn: binding(.lesson)) {
                    Label("Laufende Stunde", systemImage: "person.3.sequence")
                }
            } header: {
                Text("Ansichten")
            } footer: {
                Text("„Laufende Stunde“ öffnet die Stunde, die gerade läuft oder gleich beginnt, sonst die erste des nächsten Unterrichtstags.")
            }
            Section {
                ForEach(model.sortedCourses, id: \.id) { c in
                    Toggle(isOn: binding(.courseBook(c.id))) {
                        HStack(spacing: 8) {
                            SubjectDot(color: model.color(forCourse: c.label))
                            Text(c.label)
                        }
                    }
                }
            } header: {
                Text("Kursbuch")
            } footer: {
                Text("Öffnet das Kursbuch der Lerngruppe direkt: alle Stunden des Halbjahres mit Thema und Entfall.")
            }
        }
        .navigationTitle("Schnellzugriffe")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button("Fertig") { dismiss() }
            }
        }
    }
}
