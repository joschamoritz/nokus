import SwiftUI
import UniformTypeIdentifiers

/// Stundenplan aus WebUntis übernehmen: Link oder Datei → Raster wie in Untis → antippen und
/// zuordnen → übernehmen. Dient der Einrichtung und dem Neueinlesen bei Planwechseln.
struct TimetableImportView: View {
    @Bindable var model: AppModel
    /// Einrichtung: weiter zum nächsten Schritt. Einstellungen: zurück.
    let next: () -> Void
    var nextTitle = "Weiter"

    struct Row: Identifiable {
        let id = UUID().uuidString
        let proposal: SlotProposal
        var include: Bool
        var courseLabel: String
        var pattern: String
        var room: String
    }

    @AppStorage("webuntisLink") private var link = ""
    @State private var validFrom = Date.now
    @State private var importing = false
    @State private var loading = false
    @State private var rows: [Row] = []
    @State private var editing: Row?
    @State private var summary: ScheduleSummary?

    private var included: [Row] { rows.filter(\.include) }
    private var labels: [String] { Array(Set(included.map(\.courseLabel))).sorted() }

    var body: some View {
        Form {
            Section {
                TextField("WebUntis-Kalenderlink (webcal:// oder https://)", text: $link)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                HStack {
                    Button("Link laden") { Task { await load(fromLink: link) } }
                        .disabled(link.isEmpty || loading)
                    Spacer()
                    Button("Datei wählen") { importing = true }
                }
                DatePicker("Plan gilt ab", selection: $validFrom, displayedComponents: .date)
                if loading { ProgressView() }
            } header: {
                Text("Quelle")
            } footer: {
                Text("WebUntis: „Mein Stundenplan“ → ⋮ → „iCal-Abo verwalten“. Der Link enthält nur deinen Plan, keine Schülernamen. Er bleibt auf diesem Gerät gespeichert, damit du einen neuen Plan später schnell einlesen kannst.")
            }

            if !rows.isEmpty {
                Section {
                    TimetableGridView(entries: rows.map(gridEntry)) { e in
                        editing = rows.first { $0.id == e.id }
                    }
                    .padding(.vertical, 6)
                } header: {
                    Text("Erkannter Stundenplan")
                } footer: {
                    Text("Tippe eine Stunde an, um Lerngruppe, Woche oder Raum zu ändern. Gestrichelt: wird nicht übernommen (Aufsicht, Bereitschaft, Einzeltermin). Der Kalender reicht nur einige Wochen voraus – prüfe besonders uW/gW.")
                }
                Section("\(labels.count) Lerngruppen") {
                    ForEach(labels, id: \.self) { l in
                        let n = included.filter { $0.courseLabel == l }.count
                        LabeledContent(l, value: n == 1 ? "1 Termin" : "\(n) Termine")
                    }
                }
                Section {
                    Button("Stundenplan ab \(ISODay.short(ISODay.string(validFrom))) übernehmen", action: apply)
                        .bold()
                        .disabled(included.isEmpty)
                    if let s = summary {
                        Label("\(s.added) Stunden angelegt, \(s.kept) unverändert, \(s.removed) entfernt", systemImage: "checkmark.circle")
                        if s.toReview > 0 {
                            Label("\(s.toReview) Stunden mit Einträgen bleiben zur Prüfung erhalten", systemImage: "exclamationmark.triangle")
                                .foregroundStyle(Theme.neg)
                        }
                        Button(nextTitle, action: next).bold()
                    }
                }
            } else if model.schoolYear != nil, !model.courses.isEmpty, nextTitle == "Weiter" {
                Section { Button("Überspringen – Stundenplan ist schon da", action: next) }
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [UTType(filenameExtension: "ics") ?? .data]) { result in
            guard case .success(let url) = result else { return }
            if let text = model.perform({ _ in try readPickedText(url) }) {
                preview(text)
            }
        }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                if summary != nil {
                    Button(nextTitle, action: next).bold()
                } else if !rows.isEmpty {
                    Button("Übernehmen", action: apply).bold().disabled(included.isEmpty)
                } else if model.schoolYear != nil, !model.courses.isEmpty, nextTitle == "Weiter" {
                    Button("Überspringen", action: next)
                }
            }
        }
        .sheet(item: $editing) { row in
            SlotEditor(row: row, knownLabels: knownLabels) { updated in
                if let i = rows.firstIndex(where: { $0.id == updated.id }) { rows[i] = updated }
                editing = nil
            }
        }
    }

    private var knownLabels: [String] {
        Array(Set(model.courses.map(\.label) + rows.filter(\.include).map(\.courseLabel)))
            .filter { !$0.isEmpty }.sorted()
    }

    private func gridEntry(_ r: Row) -> GridEntry {
        let p = r.proposal
        let title = r.include ? r.courseLabel : (p.summary.isEmpty ? "Aufsicht" : p.summary)
        let subtitle = r.include ? "" : (p.skipReason ?? "")
        return GridEntry(id: r.id, weekday: p.weekday, start: p.start, end: p.end,
                         title: title, subtitle: subtitle, room: r.room, pattern: r.pattern,
                         excluded: !r.include, warning: r.include && !p.notes.isEmpty)
    }

    private func load(fromLink link: String) async {
        loading = true
        defer { loading = false }
        do {
            preview(try await fetchCalendar(link))
        } catch {
            model.message = "Der Kalender konnte nicht geladen werden: \(error.localizedDescription)"
        }
    }

    private func preview(_ text: String) {
        let from = ISODay.string(validFrom)
        if let proposals = model.perform({ _ in try previewTimetable(icsText: text, validFrom: from) }) {
            rows = proposals.map {
                Row(proposal: $0, include: $0.skipReason == nil, courseLabel: $0.courseLabel,
                    pattern: $0.pattern, room: $0.room)
            }
            summary = nil
        }
    }

    private func apply() {
        guard let y = model.schoolYear else { return }
        let assignments = included.map { r in
            SlotAssignment(
                courseLabel: r.courseLabel.trimmingCharacters(in: .whitespaces), weekday: r.proposal.weekday,
                start: r.proposal.start, end: r.proposal.end, periods: r.proposal.periods,
                pattern: r.pattern, room: r.room)
        }
        summary = model.perform {
            try $0.applyTimetable(schoolYearId: y.id, validFrom: ISODay.string(validFrom), assignments: assignments)
        }
        model.reload()
    }
}

/// Eine erkannte Stunde bearbeiten.
private struct SlotEditor: View {
    @State var row: TimetableImportView.Row
    let knownLabels: [String]
    let save: (TimetableImportView.Row) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Toggle("Übernehmen", isOn: $row.include)
                    if let reason = row.proposal.skipReason {
                        Label(reason, systemImage: "info.circle").foregroundStyle(.secondary)
                    }
                }
                if row.include {
                    Section {
                        TextField("Lerngruppe", text: $row.courseLabel)
                        Menu("Vorhandene Lerngruppe wählen") {
                            ForEach(knownLabels, id: \.self) { l in
                                Button(l) { row.courseLabel = l }
                            }
                        }
                    } header: {
                        Text("Lerngruppe")
                    } footer: {
                        Text("Gleiche Namen ergeben eine Lerngruppe, z. B. beide Stunden der 9b in Deutsch.")
                    }
                    Section("Woche und Raum") {
                        Picker("Woche", selection: $row.pattern) {
                            Text("jede Woche").tag("all")
                            Text("nur ungerade (uW)").tag("odd")
                            Text("nur gerade (gW)").tag("even")
                        }
                        TextField("Raum", text: $row.room)
                    }
                }
                Section("Aus WebUntis") {
                    LabeledContent("Termin", value: "\(Labels.weekday(row.proposal.weekday)) \(row.proposal.start)–\(row.proposal.end) · \(Labels.periods(row.proposal.periods))")
                    LabeledContent("Titel", value: row.proposal.summary.isEmpty ? "–" : row.proposal.summary)
                    LabeledContent("Klasse", value: row.proposal.className.isEmpty ? "–" : row.proposal.className)
                    LabeledContent("Gefundene Termine", value: "\(row.proposal.occurrences)")
                    ForEach(row.proposal.notes, id: \.self) { note in
                        Label(note, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.late)
                    }
                }
            }
            .navigationTitle(row.include ? row.courseLabel : "Stunde")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Fertig") { save(row) }
                        .disabled(row.include && row.courseLabel.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
        }
    }
}
