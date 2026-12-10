import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Stundenplan übernehmen: WebUntis-Link oder -Datei, Screenshot der Wochenansicht oder von Hand
/// → Raster wie in Untis → antippen und zuordnen → übernehmen. Dient der Einrichtung und dem
/// Neueinlesen bei Planwechseln. Der Screenshot wird am iPad gelesen (Vision), nicht gespeichert.
struct TimetableImportView: View {
    @Bindable var model: AppModel
    /// Einrichtung: weiter zum nächsten Schritt. Einstellungen: zurück.
    let next: () -> Void
    var nextTitle = "Weiter"
    /// Einrichtung: Stundenplan überspringen (z. B. ohne WebUntis-Link zur Hand)
    var later: (() -> Void)? = nil

    struct Row: Identifiable {
        let id = UUID().uuidString
        let proposal: SlotProposal
        var include: Bool
        var courseLabel: String
        var pattern: String
        var room: String
    }

    @State private var link = ""
    @State private var addingManual = false
    @State private var validFrom = Date.now
    @State private var importing = false
    @State private var loading = false
    @State private var rows: [Row] = []
    @State private var editing: Row?
    @State private var summary: ScheduleSummary?
    @State private var photo: PhotosPickerItem?
    /// Textstücke des zuletzt gelesenen Screenshots (leer = Quelle ist WebUntis oder Hand)
    @State private var shotBoxes: [TextBoxInput] = []
    @State private var fillDown = false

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
                    Spacer()
                    Button("Von Hand eintragen") { addingManual = true }
                }
                PhotosPicker("Screenshot der Wochenansicht wählen", selection: $photo, matching: .images)
                DatePicker("Plan gilt ab", selection: $validFrom, displayedComponents: .date)
                if loading { ProgressView() }
            } header: {
                Text("Quelle")
            } footer: {
                Text("WebUntis: „Mein Stundenplan“ → ⋮ → „iCal-Abo verwalten“. Der Link enthält nur deinen Plan, keine Schülernamen. Er wird verschlüsselt gespeichert und mit dem PC abgeglichen. Ohne WebUntis nimmst du einen Screenshot der Wochenansicht (Tage als Spalten, Stundennummern oder Uhrzeiten links) – er wird nur auf diesem Gerät gelesen und nicht gespeichert – oder trägst die Stunden von Hand ein.")
            }

            if !rows.isEmpty {
                Section {
                    TimetableGridView(entries: rows.map(gridEntry)) { e in
                        editing = rows.first { $0.id == e.id }
                    }
                    .padding(.vertical, 6)
                    if !shotBoxes.isEmpty {
                        Toggle("Doppelstunden: Text steht nur in der ersten Stunde", isOn: $fillDown)
                            .onChange(of: fillDown) { _, _ in previewShot() }
                    }
                    Button("Stunde hinzufügen …") { addingManual = true }
                } header: {
                    Text("Stundenplan")
                } footer: {
                    if shotBoxes.isEmpty {
                        Text("Tippe eine Stunde an, um Lerngruppe, Woche oder Raum zu ändern. Gestrichelt: wird nicht übernommen (Aufsicht, Bereitschaft, Einzeltermin). Der Kalender reicht nur einige Wochen voraus – prüfe besonders uW/gW.")
                    } else {
                        Text("Aus dem Screenshot gelesen – prüfe jede Stunde. Tippe eine Stunde an, um Lerngruppe, Woche oder Raum zu ändern; fehlende Stunden fügst du hinzu. Ob eine Stunde nur in ungeraden oder geraden Wochen stattfindet (uW/gW), zeigt ein einzelner Screenshot nicht. Gestrichelt: wird nicht übernommen.")
                    }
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
            } else if let later {
                Section {
                    Button("Später einrichten", action: later)
                } footer: {
                    Text("Ohne Stundenplan gibt es noch keine Stunden und Lerngruppen. Du holst ihn jederzeit unter Einstellungen → „Stundenplan ändern“ nach.")
                }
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
                } else if let later {
                    Button("Später", action: later)
                }
            }
        }
        .sheet(item: $editing) { row in
            SlotEditor(row: row, knownLabels: knownLabels) { updated in
                if let i = rows.firstIndex(where: { $0.id == updated.id }) { rows[i] = updated }
                editing = nil
            }
        }
        .sheet(isPresented: $addingManual) {
            ManualSlotSheet(knownLabels: knownLabels) { proposal in
                rows.append(Row(proposal: proposal, include: true, courseLabel: proposal.courseLabel,
                                pattern: proposal.pattern, room: proposal.room))
                summary = nil
            }
        }
        .onAppear {
            if link.isEmpty { link = model.webUntisLink }
            // Hat das Schuljahr noch nicht begonnen (Einrichtung in den Ferien), gilt der Plan
            // ab Schuljahresbeginn – sonst käme der alte Plan der letzten Schulwochen mit
            if let y = model.schoolYear, let s = ISODay.date(y.start), s > validFrom {
                validFrom = s
            }
        }
        .onChange(of: photo) { _, item in
            guard let item else { return }
            Task { await readShot(item) }
        }
    }

    private func readShot(_ item: PhotosPickerItem) async {
        loading = true
        defer {
            loading = false
            photo = nil
        }
        guard let data = try? await item.loadTransferable(type: Data.self), let image = UIImage(data: data) else {
            model.message = "Das Bild konnte nicht geöffnet werden."
            return
        }
        do {
            shotBoxes = try await TextRecognition.boxes(in: image)
            previewShot()
        } catch {
            model.message = error.localizedDescription
        }
    }

    private func previewShot() {
        let from = ISODay.string(validFrom)
        let known = model.courses.map(\.label)
        if let proposals = model.perform({ _ in
            try previewTimetableScreenshot(boxes: shotBoxes, knownLabels: known, validFrom: from, fillDown: fillDown)
        }) {
            rows = proposals.map {
                Row(proposal: $0, include: $0.skipReason == nil, courseLabel: $0.courseLabel,
                    pattern: $0.pattern, room: $0.room)
            }
            summary = nil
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
            model.setWebUntisLink(link)
        } catch {
            model.message = "Der Kalender konnte nicht geladen werden: \(error.localizedDescription)"
        }
    }

    private func preview(_ text: String) {
        let from = ISODay.string(validFrom)
        if let proposals = model.perform({ _ in try previewTimetable(icsText: text, validFrom: from) }) {
            shotBoxes = []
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

/// Eine Stunde von Hand eintragen (ohne WebUntis).
private struct ManualSlotSheet: View {
    let knownLabels: [String]
    let add: (SlotProposal) -> Void
    @State private var courseLabel = ""
    @State private var weekday: UInt8 = 0
    @State private var start = ManualSlotSheet.time(7, 55)
    @State private var end = ManualSlotSheet.time(9, 25)
    @State private var periods = ""
    @State private var room = ""
    @State private var pattern = "all"
    @State private var added = 0
    @Environment(\.dismiss) private var dismiss

    static func time(_ h: Int, _ m: Int) -> Date {
        Calendar.current.date(bySettingHour: h, minute: m, second: 0, of: .now) ?? .now
    }

    private static func hm(_ d: Date) -> String {
        let c = Calendar.current.dateComponents([.hour, .minute], from: d)
        return String(format: "%02d:%02d", c.hour ?? 0, c.minute ?? 0)
    }

    /// „3./4.“, „3-4“ oder „3, 4“ → [3, 4]
    private var periodNumbers: [UInt32] {
        let nums = periods.split(whereSeparator: { !$0.isNumber }).compactMap { UInt32($0) }
        if periods.contains("-"), nums.count == 2, nums[0] < nums[1] { return Array(nums[0]...nums[1]) }
        return nums
    }

    private var valid: Bool {
        !courseLabel.trimmingCharacters(in: .whitespaces).isEmpty && Self.hm(start) < Self.hm(end)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("z. B. 9b Deutsch", text: $courseLabel)
                    if !knownLabels.isEmpty {
                        Menu("Vorhandene Lerngruppe wählen") {
                            ForEach(knownLabels, id: \.self) { l in Button(l) { courseLabel = l } }
                        }
                    }
                } header: {
                    Text("Lerngruppe")
                } footer: {
                    Text("Klasse oder Stufe, dann Fach (z. B. „Q1 Deutsch G3“). Gleiche Namen ergeben eine Lerngruppe.")
                }
                Section("Wann") {
                    Picker("Tag", selection: $weekday) {
                        ForEach(0..<5, id: \.self) { d in Text(Labels.weekday(UInt8(d))).tag(UInt8(d)) }
                    }
                    DatePicker("Beginn", selection: $start, displayedComponents: .hourAndMinute)
                    DatePicker("Ende", selection: $end, displayedComponents: .hourAndMinute)
                    TextField("Stunde(n), z. B. 3./4.", text: $periods)
                        .keyboardType(.numbersAndPunctuation)
                    Picker("Woche", selection: $pattern) {
                        Text("jede Woche").tag("all")
                        Text("nur ungerade (uW)").tag("odd")
                        Text("nur gerade (gW)").tag("even")
                    }
                }
                Section("Raum") {
                    TextField("Raum", text: $room)
                }
                if added > 0 {
                    Section { Label("\(added) Stunden hinzugefügt", systemImage: "checkmark.circle") }
                }
            }
            .navigationTitle("Stunde eintragen")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Fertig") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Hinzufügen") {
                        add(SlotProposal(summary: "", className: "", subject: "",
                                         courseLabel: courseLabel.trimmingCharacters(in: .whitespaces),
                                         skipReason: nil, room: room, weekday: weekday,
                                         start: Self.hm(start), end: Self.hm(end), periods: periodNumbers,
                                         pattern: pattern, occurrences: 0, notes: []))
                        added += 1
                        // Für die nächste Stunde: gleicher Tag, Beginn = bisheriges Ende
                        let length = end.timeIntervalSince(start)
                        start = end
                        end = end.addingTimeInterval(length)
                        periods = ""
                    }
                    .disabled(!valid)
                }
            }
        }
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
                Section(row.proposal.occurrences > 0 ? "Aus WebUntis"
                        : row.proposal.summary.isEmpty ? "Von Hand eingetragen" : "Aus dem Screenshot") {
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
