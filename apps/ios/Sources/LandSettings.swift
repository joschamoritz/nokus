import SwiftUI

// Bundesland je Schuljahr (20 Konzept/Personenprofil, Startansicht, Bundesländer.md): Feiertage
// rechnet der Kern für alle Länder, Ferien sind je Land und Schuljahr hinterlegt, Fristen und
// Rechtsgrundlagen nur für geprüfte Länder (`laender::LEGAL_CHECKED` im Kern, seit 09.12.2026 alle 16).

extension AppModel {
    /// Alle Bundesländer mit Stand der hinterlegten Daten (ändert keinen Zustand).
    var laender: [LandInfo] { (try? store?.laender()) ?? [] }
}

enum LandNames {
    static func code(_ land: String) -> String { land.uppercased() == "NRW" ? "NW" : land.uppercased() }

    @MainActor
    static func name(_ land: String, app: AppModel) -> String {
        let c = code(land)
        return app.laender.first { $0.code == c }?.name ?? c
    }

    /// Kürzel für „ohne Bundesland“ (`laender::OHNE_LAND` im Kern).
    static let none = "XX"

    /// Stand eines Landes in einem Satz: Feiertage, Ferien, Rechtsregeln.
    static func note(_ l: LandInfo) -> String {
        if l.code == none {
            return "NoKuS gibt nichts vor: keine Ferien, keine Feiertage, keine Fristen und keine Rechtstexte. Ferien und Feiertage trägst du unter „Ferien und freie Tage“ selbst ein oder liest eine .ics-Datei ein; die Gewichtungen sind frei. Welche Regeln gelten, klärst du mit deiner Schulleitung."
        }
        let ferien = l.holidayYears.isEmpty
            ? "Für dieses Land sind noch keine Ferien hinterlegt – Ferien als .ics-Datei einlesen oder von Hand eintragen."
            : "Ferien hinterlegt für \(l.holidayYears.joined(separator: ", "))."
        let recht = l.legalChecked
            ? "Fristen und Rechtsgrundlagen sind geprüft hinterlegt."
            : "Fristen (Mahnung, Zeugnisvermerk) und Rechtsgrundlagen sind für dieses Land noch nicht geprüft; NoKuS zeigt dafür keine Fristen an."
        return "Gesetzliche Feiertage rechnet NoKuS selbst. \(ferien) \(recht)"
    }
}

/// Auswahl des Bundeslandes; Länder ohne geprüfte Rechtsregeln sind gekennzeichnet.
struct LandPicker: View {
    let laender: [LandInfo]
    @Binding var selection: String

    var body: some View {
        Picker("Bundesland", selection: $selection) {
            ForEach(laender, id: \.code) { l in
                Text(l.legalChecked || l.code == LandNames.none ? l.name : "\(l.name) (Fristen noch nicht geprüft)").tag(l.code)
            }
        }
    }
}

/// Bundesland des laufenden Schuljahres ändern (Schuljahr einrichten): lädt Ferien und Feiertage neu.
struct SchoolYearLandRow: View {
    @Bindable var model: AppModel
    @State private var pending: String?
    @State private var result: CalendarSummary?

    var body: some View {
        if let y = model.schoolYear {
            let laender = model.laender
            let current = LandNames.code(y.land)
            LandPicker(laender: laender, selection: Binding(
                get: { pending ?? current },
                set: { if $0 != current { pending = $0 } }))
            .confirmationDialog("Bundesland ändern?", isPresented: Binding(get: { pending != nil }, set: { if !$0 { pending = nil } }),
                                titleVisibility: .visible) {
                Button(pending == LandNames.none ? "Ohne Bundesland weiter" : "Ändern und Ferien neu laden") {
                    if let p = pending {
                        result = model.perform { try $0.setSchoolYearLand(schoolYearId: y.id, land: p) }
                        model.reload()
                    }
                    pending = nil
                }
                Button("Abbrechen", role: .cancel) { pending = nil }
            } message: {
                Text(pending == LandNames.none
                     ? "Die geladenen Ferien und Feiertage werden entfernt; selbst eingetragene bleiben. Fristen und Rechtshinweise entfallen."
                     : "Ferien und gesetzliche Feiertage werden für das neue Land geladen; eigene freie Tage bleiben.")
            }
            if let l = laender.first(where: { $0.code == current }) {
                Text(LandNames.note(l)).font(.footnote).foregroundStyle(.secondary)
            }
            if result != nil, current == LandNames.none {
                Text("Ohne Bundesland: geladene Ferien und Feiertage entfernt. Trag sie unter „Ferien und freie Tage“ selbst ein.")
                    .font(.footnote)
            } else if let r = result {
                Text("\(r.landName): \(r.holidaysAvailable ? "\(r.holidays) Ferienabschnitte, " : "keine Ferien hinterlegt, ")\(r.publicHolidays) Feiertage geladen.")
                    .font(.footnote)
            }
        }
    }
}
