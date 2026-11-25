import SwiftUI
import UniformTypeIdentifiers

/// Stundenplan aus WebUntis übernehmen: Link oder Datei → Vorschau → Lerngruppen zuordnen → übernehmen.
struct TimetableImportView: View {
    @Bindable var model: AppModel
    let next: () -> Void

    struct Row: Identifiable {
        let id = UUID()
        let proposal: SlotProposal
        var include = true
        var courseLabel: String
    }

    @State private var link = ""
    @State private var validFrom = ISODay.date("2026-11-02") ?? .now
    @State private var importing = false
    @State private var loading = false
    @State private var rows: [Row] = []
    @State private var summary: ScheduleSummary?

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
                Text("Den Link findest du in WebUntis unter Profil → Freigaben bzw. „Kalender veröffentlichen“. Er enthält nur deinen Plan, keine Schülernamen.")
            }

            if !rows.isEmpty {
                Section {
                    ForEach($rows) { $row in
                        VStack(alignment: .leading, spacing: 6) {
                            Toggle(isOn: $row.include) {
                                HStack {
                                    Text("\(Labels.weekday(row.proposal.weekday)) \(Labels.periods(row.proposal.periods))")
                                        .monospacedDigit().bold()
                                    Text("\(row.proposal.start)–\(row.proposal.end) · \(Labels.pattern(row.proposal.pattern)) · \(row.proposal.room)")
                                        .foregroundStyle(.secondary)
                                }
                            }
                            TextField("Lerngruppe", text: $row.courseLabel)
                                .textFieldStyle(.roundedBorder)
                            Text("WebUntis: „\(row.proposal.summary)“ · \(row.proposal.occurrences) Termine")
                                .font(.caption).foregroundStyle(.secondary)
                            ForEach(row.proposal.notes, id: \.self) { note in
                                Label(note, systemImage: "exclamationmark.triangle")
                                    .font(.caption).foregroundStyle(Theme.neg)
                            }
                        }
                        .padding(.vertical, 4)
                    }
                } header: {
                    Text("Erkannte Stunden")
                } footer: {
                    Text("Gib jeder Stunde den Namen ihrer Lerngruppe, z. B. „9b Deutsch“. Gleiche Namen ergeben eine Lerngruppe.")
                }
                Section {
                    Button("Stundenplan übernehmen", action: apply).bold()
                    if let s = summary {
                        Label("\(s.added) Stunden angelegt, \(s.kept) unverändert, \(s.removed) entfernt", systemImage: "checkmark.circle")
                        if s.toReview > 0 {
                            Label("\(s.toReview) Stunden mit Einträgen bleiben zur Prüfung erhalten", systemImage: "exclamationmark.triangle")
                                .foregroundStyle(Theme.neg)
                        }
                        Button("Weiter", action: next).bold()
                    }
                }
            } else if model.schoolYear != nil, !model.courses.isEmpty {
                Section { Button("Überspringen – Stundenplan ist schon da", action: next) }
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [UTType(filenameExtension: "ics") ?? .data]) { result in
            guard case .success(let url) = result else { return }
            if let text = model.perform({ _ in try readPickedText(url) }) {
                preview(text)
            }
        }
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
            rows = proposals.map { Row(proposal: $0, courseLabel: $0.summary) }
            summary = nil
        }
    }

    private func apply() {
        guard let y = model.schoolYear else { return }
        let assignments = rows.filter(\.include).map { r in
            SlotAssignment(
                courseLabel: r.courseLabel, weekday: r.proposal.weekday, start: r.proposal.start,
                end: r.proposal.end, periods: r.proposal.periods, pattern: r.proposal.pattern,
                room: r.proposal.room)
        }
        summary = model.perform {
            try $0.applyTimetable(schoolYearId: y.id, validFrom: ISODay.string(validFrom), assignments: assignments)
        }
        model.reload()
    }
}
