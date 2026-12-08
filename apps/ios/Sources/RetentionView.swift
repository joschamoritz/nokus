import SwiftUI

/// Löschfristen nach § 9 Abs. 2 VO-DV I: Überblick, Löschen auf Knopfdruck, Protokoll.
/// Als „zuletzt unterrichtet“ gilt das Ende des Schuljahres (einheitlich für alle).
struct RetentionView: View {
    let model: AppModel
    @State private var groups: [RetentionGroupInfo] = []
    @State private var log: [DeletionLogInfo] = []
    @State private var confirm = false
    @State private var result: String?

    private var dueCount: UInt32 { groups.filter(\.due).reduce(0) { $0 + $1.persons } }

    var body: some View {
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
                Text("Gelöscht wird ein Jahr nach Ablauf des Kalenderjahres, in dem du die Person zuletzt unterrichtet hast (§ 9 Abs. 2 VO-DV I). Als Zeitpunkt gilt das Ende des Schuljahres. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.")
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
