import SwiftUI

/// „Was ist noch offen?“ (Knopf unter „Offen“): Prüfliste aller Lerngruppen für ein Quartal, ein
/// Halbjahr oder das Schuljahresende, jederzeit. Gerechnet wird im Kern (`closingFor`).
struct ClosingPeriodSheet: View {
    let app: AppModel
    /// Punkt öffnen; wird nach dem Schließen des Blatts gerufen
    let onOpen: (ClosingCourseInfo, ClosingItemInfo) -> Void

    enum Period: String, CaseIterable, Identifiable {
        case q1, half1, q3, half2
        var id: String { rawValue }
        var title: String {
            switch self {
            case .q1: "Ende 1. Quartal"
            case .half1: "Ende 1. Halbjahr"
            case .q3: "Ende 3. Quartal"
            case .half2: "Ende Schuljahr"
            }
        }
        var half: UInt8 { self == .q1 || self == .half1 ? 1 : 2 }
        /// 0 = Halbjahr, 1 = erstes Quartal darin
        var part: UInt8 { self == .q1 || self == .q3 ? 1 : 0 }
    }

    @State private var period: Period = .half1
    @State private var courses: [ClosingCourseInfo] = []
    @State private var loaded = false
    /// Meldung des Kerns, z. B. fehlende Quartalsgrenzen
    @State private var failure: String?
    @Environment(\.dismiss) private var dismiss

    private var done: [ClosingCourseInfo] { courses.filter { $0.items.isEmpty } }

    var body: some View { content.privacyGuarded(app, "Die Prüfliste") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            List {
                Section {
                    Picker("Zeitraum", selection: $period) {
                        ForEach(Period.allCases) { Text($0.title).tag($0) }
                    }
                } footer: {
                    Text(period.part == 0
                         ? "Geprüft werden Noten, Teilnoten, fehlende Werte, Nachschreiben, Fehlstunden und Zeugnisvermerke\(period == .half2 ? ", dazu die Jahresnote" : ""). NoKuS setzt nichts selbst."
                         : "Geprüft werden Quartalsnoten der Oberstufe, fehlende Werte, Nachschreiben, Fehlstunden und wenige Eindrücke in diesem Quartal. NoKuS setzt nichts selbst.")
                }
                if let failure {
                    Section { Label(failure, systemImage: "calendar.badge.exclamationmark") }
                }
                ForEach(courses.filter { !$0.items.isEmpty }, id: \.courseId) { c in
                    ClosingSections(app: app, course: c, showTitle: true,
                                    onOpen: { i in
                                        dismiss()
                                        onOpen(c, i)
                                    },
                                    changed: load)
                }
                if !done.isEmpty {
                    Section("Nichts offen") {
                        ForEach(done, id: \.courseId) { c in
                            Label(c.courseLabel, systemImage: "checkmark.circle")
                        }
                    }
                }
            }
            .navigationTitle("Was ist noch offen?")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
            .onAppear {
                guard !loaded else { return }
                loaded = true
                period = current()
                load()
            }
            .onChange(of: period) { load() }
        }
    }

    /// Der Abschluss, der als nächster ansteht
    private func current() -> Period {
        guard let y = app.schoolYear,
              let p = app.perform({ try $0.schoolPeriods(schoolYearId: y.id) }) else { return .half1 }
        // Bis zwei Wochen nach dem Quartalsende bleibt das Quartal die Vorgabe
        let today = ISODay.string(Calendar.current.date(byAdding: .day, value: -14, to: .now) ?? .now)
        if let q = p.q1End, today <= q { return .q1 }
        if ISODay.string(.now) <= p.half1End { return .half1 }
        if let q = p.q3End, today <= q { return .q3 }
        return .half2
    }

    private func load() {
        guard let y = app.schoolYear else { return }
        let before = app.message
        app.message = nil
        let list = app.perform {
            try $0.closingFor(schoolYearId: y.id, half: period.half, part: period.part, today: ISODay.string(.now))
        }
        // Die Meldung steht hier im Blatt, nicht zusätzlich darunter
        failure = list == nil ? app.message : nil
        app.message = before
        courses = list ?? []
        app.refreshOpen()
    }
}
