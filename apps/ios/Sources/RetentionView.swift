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
                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text(g.schoolYear.isEmpty ? "Ohne Lerngruppe" : "Schuljahr \(g.schoolYear)").font(.headline)
                            Spacer()
                            Text(g.due ? "fällig" : g.soon ? "bald fällig" : "Frist \(ISODay.short(g.deadline))")
                                .font(.caption.weight(.semibold))
                                .padding(.horizontal, 8).padding(.vertical, 2)
                                .background(g.due ? Theme.negSoft : g.soon ? Theme.lateSoft : Theme.sunk, in: Capsule())
                                .foregroundStyle(g.due ? Theme.neg : g.soon ? Theme.late : Theme.text2)
                        }
                        Text("\(g.persons) Personen · löschen spätestens am \(ISODay.short(g.deadline))")
                            .font(.subheadline)
                        if !g.courses.isEmpty {
                            Text(g.courses.joined(separator: ", ")).font(.caption).foregroundStyle(Theme.text3)
                        }
                    }
                    .padding(.vertical, 2)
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
                                        Text("Datum erreicht").font(.caption.weight(.semibold))
                                            .padding(.horizontal, 8).padding(.vertical, 2)
                                            .background(Theme.negSoft, in: Capsule())
                                            .foregroundStyle(Theme.neg)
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
                Text(noLand
                     ? "Ohne Bundesland gilt deine eigene Frist; ohne sie erinnert NoKuS vorläufig wie in NRW. Stimme die Frist mit deiner Schulleitung ab."
                     : "Du kannst früher löschen, als das Land verlangt, aber nicht später: Es gilt die frühere der beiden Fristen.")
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
                Section { Label(result, systemImage: "checkmark.circle") }
            }
            if !log.isEmpty {
                Section("Löschprotokoll") {
                    ForEach(Array(log.enumerated()), id: \.offset) { _, e in
                        LabeledContent(ISODay.short(e.doneOn),
                                       value: "\(e.persons) Personen, \(e.courses) Lerngruppen, \(e.schoolYears) Schuljahre")
                    }
                }
            }
        }
        .navigationTitle("Löschfristen")
        .onAppear(perform: refresh)
        .confirmationDialog("\(dueCount) Personen endgültig löschen?", isPresented: $confirm, titleVisibility: .visible) {
            Button("Endgültig löschen", role: .destructive, action: delete)
        } message: {
            Text("Das lässt sich nicht rückgängig machen.")
        }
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
        // Die Kopie „Stand vor dem letzten Abgleich“ enthielte die gelöschten Daten noch
        if let snap = try? SyncPaths.snapshot() { try? FileManager.default.removeItem(at: snap) }
        result = "Gelöscht: \(r.persons) Personen, \(r.courses) Lerngruppen, \(r.schoolYears) Schuljahre."
        model.reload()
        refresh()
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

    var body: some View {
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
