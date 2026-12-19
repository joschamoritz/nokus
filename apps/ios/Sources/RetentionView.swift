import SwiftUI

/// Löschfristen nach dem Recht des Landes (NRW: § 9 Abs. 2 VO-DV I): Überblick, Löschen auf
/// Knopfdruck, Protokoll.
/// Als „zuletzt unterrichtet“ gilt das Ende des Schuljahres (einheitlich für alle).
struct RetentionView: View {
    let model: AppModel
    @State private var groups: [RetentionGroupInfo] = []
    @State private var log: [DeletionLogInfo] = []
    @State private var holds: [RetentionHoldInfo] = []
    @State private var confirm = false
    @State private var result: String?
    /// Die Kopie vor dem Abgleich ließ sich nach dem Löschen nicht entfernen
    @State private var failed = false
    @State private var ownOn = false
    @State private var ownMonths = 12
    @State private var loaded = false

    private var noLand: Bool { LandNames.code(model.schoolYear?.land ?? "NW") == LandNames.none }

    private var dueCount: UInt32 { groups.filter(\.due).reduce(0) { $0 + $1.persons } }

    var body: some View { content.privacyGuarded(model, "Die Löschfristen") }

    @ViewBuilder private var content: some View {
        List {
            Section {
                if groups.isEmpty {
                    Text("Keine Personen gespeichert.").foregroundStyle(.secondary)
                }
                ForEach(groups, id: \.deadline) { g in
                    RetentionGroupRow(group: g)
                }
            } header: {
                Text("Fristen")
            } footer: {
                // Regel nach dem Land des Schuljahres (Text aus dem Kern, wie am PC)
                Text(retentionRule(land: model.schoolYear?.land ?? "NRW").text)
            }
            if !holds.isEmpty {
                Section {
                    ForEach(holds, id: \.personId) { h in
                        NavigationLink {
                            RetentionHoldEditor(app: model, personId: h.personId, name: "\(h.firstName) \(h.lastName)")
                        } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                HStack {
                                    Text("\(h.lastName), \(h.firstName)").font(.headline)
                                    if h.expired {
                                        Spacer()
                                        StatusPill(text: "Datum erreicht", kind: .neg)
                                    }
                                }
                                Text("bis \(ISODay.short(h.until)) · \(h.reason)")
                                    .font(.subheadline).foregroundStyle(Theme.text2)
                            }
                        }
                    }
                } header: {
                    Text("Zurückgestellt")
                } footer: {
                    Text("Zurückstellen geht im Notenbuch: Vorschlag antippen, dann „Löschung zurückstellen …“.")
                }
            }
            Section {
                Toggle("Eigene Frist", isOn: $ownOn)
                    .onChange(of: ownOn) { saveOwn() }
                if ownOn {
                    Stepper("\(ownMonths) Monate nach Schuljahresende", value: $ownMonths, in: 0...120)
                        .onChange(of: ownMonths) { saveOwn() }
                }
            } header: {
                Text("Eigene Löschfrist")
            } footer: {
                VStack(alignment: .leading, spacing: 6) {
                    // Ergebnis für das jüngste Schuljahr: die vom Kern gerechnete Frist (nach saveOwn neu)
                    if ownOn, let latest = latestGroup {
                        Text("Für das Schuljahr \(latest.schoolYear) heißt das: löschen bis \(RetentionDate.short(latest.deadline)).")
                            .monospacedDigit()
                    }
                    Text(noLand
                         ? "Ohne Bundesland gilt deine eigene Frist; ohne sie erinnert NoKuS vorläufig wie in NRW. Stimme die Frist mit deiner Schulleitung ab."
                         : "Du kannst früher löschen, als das Land verlangt, aber nicht später: Es gilt die frühere der beiden Fristen.")
                }
            }
            if dueCount > 0 {
                Section {
                    Button("Jetzt löschen: \(dueCount) Personen", role: .destructive) { confirm = true }
                        .bold()
                } footer: {
                    Text("Gelöscht werden Namen, Noten, Leistungswerte, Eindrücke, Fehlzeiten, Vermerke und Sitzplätze dieser Personen, dazu Lerngruppen und Schuljahre, die dadurch leer sind. Über den Abgleich auch auf dem gekoppelten PC. Selbst erstellte Sicherungsdateien löschst du selbst.\(model.pseudonymsOn ? " Mit der Person verschwindet auch ihr Dauerkürzel: Prüfe das Korrektur-Profil im Archiv-Vault und andere Dateien unter dem Kürzel und lösche sie ebenfalls." : "")")
                }
            }
            if let result {
                Section {
                    Label(result, systemImage: failed ? "exclamationmark.triangle" : "checkmark.circle")
                    if failed {
                        Button("Kopie noch einmal entfernen") {
                            if let problem = removeSnapshot() {
                                self.result = "Die Kopie „Stand vor dem letzten Abgleich“ ließ sich wieder nicht entfernen (\(problem)). Sie enthält gelöschte Daten. Bitte NoKuS beenden, neu öffnen und es noch einmal versuchen."
                            } else {
                                failed = false
                                self.result = "Die Kopie „Stand vor dem letzten Abgleich“ ist entfernt."
                            }
                        }
                    }
                }
            }
            if !log.isEmpty {
                Section("Löschprotokoll") {
                    ForEach(Array(log.enumerated()), id: \.offset) { _, e in
                        HStack(alignment: .firstTextBaseline, spacing: 12) {
                            Text(RetentionDate.short(e.doneOn))
                                .font(.subheadline.monospacedDigit())
                                .foregroundStyle(Theme.text2)
                            Text(logSummary(e))
                                .font(.subheadline.monospacedDigit())
                            Spacer(minLength: 0)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            }
        }
        // Ergebnis der Löschung auch ansagen (Zahlen und Hinweise, keine Namen)
        .onChange(of: result) {
            if let result { AccessibilityNotification.Announcement(result).post() }
        }
        .navigationTitle("Löschfristen")
        .onAppear(perform: refresh)
        .confirmationDialog("\(dueCount) Personen endgültig löschen?", isPresented: $confirm, titleVisibility: .visible) {
            Button("Endgültig löschen", role: .destructive, action: delete)
        } message: {
            Text("Das lässt sich nicht rückgängig machen.")
        }
    }

    /// Jüngstes Schuljahr mit Lerngruppe (für den Hinweis unter der eigenen Frist)
    private var latestGroup: RetentionGroupInfo? {
        groups.filter { !$0.schoolYear.isEmpty }
            .max { ($0.schoolYearEnd ?? $0.deadline) < ($1.schoolYearEnd ?? $1.deadline) }
    }

    /// „23 Personen, 2 Lerngruppen“ (Schuljahre nur, wenn welche gelöscht wurden)
    private func logSummary(_ e: DeletionLogInfo) -> String {
        var s = "\(e.persons) \(e.persons == 1 ? "Person" : "Personen"), \(e.courses) \(e.courses == 1 ? "Lerngruppe" : "Lerngruppen")"
        if e.schoolYears > 0 { s += ", \(e.schoolYears) \(e.schoolYears == 1 ? "Schuljahr" : "Schuljahre")" }
        return s
    }

    private func refresh() {
        let today = ISODay.string(.now)
        groups = model.perform { try $0.retentionOverview(today: today) } ?? []
        log = model.perform { try $0.deletionLog() } ?? []
        holds = model.perform { try $0.retentionHolds(today: today) } ?? []
        if !loaded {
            if let m = model.perform({ try $0.retentionMonths() }) ?? nil {
                ownMonths = Int(m)
                ownOn = true
            }
            loaded = true
        }
    }

    /// Speichert die eigene Frist und rechnet die Übersicht neu.
    private func saveOwn() {
        guard loaded else { return }
        let months: UInt32? = ownOn ? UInt32(ownMonths) : nil
        model.perform { try $0.setRetentionMonths(months: months) }
        let today = ISODay.string(.now)
        groups = model.perform { try $0.retentionOverview(today: today) } ?? []
    }

    private func delete() {
        guard let r = model.perform({ try $0.deleteDueData(today: ISODay.string(.now)) }) else { return }
        // Die Kopie „Stand vor dem letzten Abgleich“ enthielte die gelöschten Daten noch. Lässt
        // sie sich nicht entfernen, nicht „gelöscht“ melden (Sicherheitsprüfung 14.12.2026,
        // F-96025c51c3).
        if let problem = removeSnapshot() {
            failed = true
            result = "Die fälligen Daten sind gelöscht, aber die Kopie „Stand vor dem letzten Abgleich“ ließ sich nicht entfernen (\(problem)). Sie enthält die gelöschten Daten noch."
        } else {
            failed = false
            result = "Gelöscht: \(r.persons) Personen, \(r.courses) Lerngruppen, \(r.schoolYears) Schuljahre."
        }
        model.reload()
        refresh()
    }

    private func removeSnapshot() -> String? { SyncPaths.removeSnapshot() }
}

/// Anzeige „dd.mm.yy“ für Fristen und Protokoll
private enum RetentionDate {
    private static let formatter: DateFormatter = {
        let f = DateFormatter()
        f.calendar = Calendar(identifier: .gregorian)
        f.locale = Locale(identifier: "de_DE")
        f.timeZone = TimeZone(identifier: "Europe/Berlin")
        f.dateFormat = "dd.MM.yy"
        return f
    }()

    static func short(_ iso: String) -> String {
        guard let d = ISODay.date(iso) else { return iso }
        return formatter.string(from: d)
    }
}

/// Eine Frist (DESIGN.md „Übersichtlichkeit“): Schuljahr mit Status-Pill, darunter eine dünne
/// Zeitleiste vom Schuljahresende bis zur Löschfrist (verstrichener Teil getönt), dann
/// Anzahl der Personen und Lerngruppen.
private struct RetentionGroupRow: View {
    let group: RetentionGroupInfo

    private var start: Date? { group.schoolYearEnd.flatMap(ISODay.date) }
    private var end: Date? { ISODay.date(group.deadline) }

    /// Tage bis zur Frist (negativ: überschritten)
    private var daysLeft: Int? {
        guard let end else { return nil }
        let cal = Calendar(identifier: .gregorian)
        return cal.dateComponents([.day], from: cal.startOfDay(for: .now), to: cal.startOfDay(for: end)).day
    }

    private var pill: (String, StatusPill.Kind) {
        if group.due { return ("fällig", .neg) }
        if group.soon { return ("bald fällig", .late) }
        guard let days = daysLeft, let end else { return ("Frist \(RetentionDate.short(group.deadline))", .neutral) }
        if days < 60 { return ("noch \(days) \(days == 1 ? "Tag" : "Tage")", .neutral) }
        let months = Calendar(identifier: .gregorian).dateComponents([.month], from: .now, to: end).month ?? 0
        return ("noch \(months) \(months == 1 ? "Monat" : "Monate")", .neutral)
    }

    private var elapsedColor: Color {
        group.due ? Theme.neg : group.soon ? Theme.late : Theme.accent.opacity(0.42)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text(group.schoolYear.isEmpty ? "Ohne Lerngruppe" : "Schuljahr \(group.schoolYear)")
                    .font(.headline)
                Spacer()
                StatusPill(text: pill.0, kind: pill.1)
            }
            if let start, let end, end > start {
                let total = end.timeIntervalSince(start)
                let elapsed = min(max(Date.now.timeIntervalSince(start), 0), total)
                VStack(spacing: 4) {
                    SegmentBar(parts: [.init(value: elapsed, color: elapsedColor),
                                       .init(value: total - elapsed, color: Theme.lineStrong)],
                               height: 4)
                    HStack {
                        Text("Schuljahresende \(RetentionDate.short(group.schoolYearEnd ?? ""))")
                        Spacer()
                        Text("löschen bis \(RetentionDate.short(group.deadline))")
                    }
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(Theme.text3)
                }
            } else {
                Text("löschen bis \(RetentionDate.short(group.deadline))")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(Theme.text3)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text("\(group.persons) \(group.persons == 1 ? "Person" : "Personen")")
                    .font(.subheadline.monospacedDigit())
                if !group.courses.isEmpty {
                    Text(group.courses.joined(separator: ", "))
                        .font(.footnote)
                        .foregroundStyle(Theme.text2)
                }
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }
}

/// Löschung einer Person zurückstellen (z. B. Widerspruch gegen eine Note): Datum und Grund
/// sind Pflicht. Danach gilt die Frist wieder.
struct RetentionHoldEditor: View {
    let app: AppModel
    let personId: String
    let name: String
    @State private var until = Calendar.current.date(byAdding: .month, value: 6, to: .now) ?? .now
    @State private var reason = ""
    @State private var existing = false
    @State private var loaded = false
    @Environment(\.dismiss) private var dismiss

    // Geschoben aus „Löschfristen“ und dem Rechenweg, außerhalb von deren Schutz: eigener Schutz
    // für Name und Grund (Audit F-12825f2941)
    var body: some View { content.privacyGuarded(app, "Die Zurückstellung") }

    @ViewBuilder private var content: some View {
        Form {
            Section {
                DatePicker("Bis", selection: $until, in: Date.now..., displayedComponents: .date)
                TextField("Grund, z. B. Widerspruch gegen die Zeugnisnote", text: $reason)
            } footer: {
                Text("Solange ein Verfahren läuft, bleiben die Daten von \(name) über die Löschfrist hinaus erhalten. Danach gilt die Frist wieder, und die Person erscheint unter „Löschfristen“. Beim Grund keine Gesundheitsdaten.")
            }
            Section {
                Button("Zurückstellen") {
                    let ok = app.perform {
                        try $0.setRetentionHold(personId: personId, until: ISODay.string(until),
                                                reason: reason, today: ISODay.string(.now))
                    } != nil
                    if ok { dismiss() }
                }
                .disabled(reason.trimmingCharacters(in: .whitespaces).isEmpty)
                if existing {
                    Button("Zurückstellung aufheben", role: .destructive) {
                        let ok = app.perform {
                            try $0.setRetentionHold(personId: personId, until: nil, reason: "", today: ISODay.string(.now))
                        } != nil
                        if ok { dismiss() }
                    }
                }
            }
        }
        .navigationTitle("Löschung zurückstellen")
        .onAppear {
            guard !loaded else { return }
            loaded = true
            let holds = app.perform { try $0.retentionHolds(today: ISODay.string(.now)) } ?? []
            if let h = holds.first(where: { $0.personId == personId }) {
                existing = true
                reason = h.reason
                if let d = ISODay.date(h.until) { until = d }
            }
        }
    }
}
