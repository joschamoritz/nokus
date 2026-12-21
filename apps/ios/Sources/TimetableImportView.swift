import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Woher der Stundenplan kommt. Jeder Weg endet im selben Wochenraster.
enum TimetableSource: String, CaseIterable, Identifiable {
    case webUntis, file, manual

    var id: String { rawValue }

    var title: String {
        switch self {
        case .webUntis: "Aus WebUntis"
        case .file: "Aus PDF oder Bild"
        case .manual: "Selbst eintragen"
        }
    }

    var detail: String {
        switch self {
        case .webUntis: "Mit dem Kalenderlink bleibt der Plan dauerhaft abgeglichen: Entfall, Raumänderungen und Zusatztermine erkennt NoKuS automatisch."
        case .file: "Untis-Ausdruck, Bildschirmfoto oder Foto der Wochenansicht. Gelesen wird nur auf diesem Gerät."
        case .manual: "Direkt ins Wochenraster tippen und die Lerngruppe wählen."
        }
    }

    var symbol: String {
        switch self {
        case .webUntis: "arrow.triangle.2.circlepath"
        case .file: "doc.viewfinder"
        case .manual: "square.grid.3x3"
        }
    }
}

/// Stundenplan übernehmen: erst der Weg (WebUntis, PDF oder Bild, selbst eintragen), dann nur
/// dessen Felder, dann das Wochenraster zum Prüfen und Ergänzen → übernehmen. Dient der
/// Einrichtung, dem Neueinlesen bei Planwechseln und dem Ändern des vorhandenen Plans.
/// PDF und Bild werden am Gerät gelesen (PDFKit, Vision), nicht gespeichert.
struct TimetableImportView: View {
    @Bindable var model: AppModel
    /// Einrichtung: weiter zum nächsten Schritt. Einstellungen: zurück.
    let next: () -> Void
    var nextTitle = "Weiter"
    /// Einrichtung: Stundenplan überspringen (z. B. ohne WebUntis-Link zur Hand)
    var later: (() -> Void)? = nil
    /// Direkt mit diesem Weg beginnen (z. B. „Plan im Raster ändern“)
    var startWith: TimetableSource? = nil

    /// Eine Stunde im Raster: erkannt, aus dem vorhandenen Plan oder von Hand
    struct Row: Identifiable {
        let id = UUID().uuidString
        var weekday: UInt8
        var start: String
        var end: String
        var periods: [UInt32]
        var pattern: String
        var courseLabel: String
        var room: String
        var include = true
        /// Text der Quelle, Grund fürs Weglassen und Hinweise (leer bei eigenen Stunden)
        var summary = ""
        var skipReason: String?
        var notes: [String] = []
        var occurrences: UInt32 = 0

        init(_ p: SlotProposal) {
            weekday = p.weekday
            start = p.start
            end = p.end
            periods = p.periods
            pattern = p.pattern
            courseLabel = p.courseLabel
            room = p.room
            include = p.skipReason == nil
            summary = p.summary
            skipReason = p.skipReason
            notes = p.notes
            occurrences = p.occurrences
        }

        init(_ s: SlotAssignment) {
            weekday = s.weekday
            start = s.start
            end = s.end
            periods = s.periods
            pattern = s.pattern
            courseLabel = s.courseLabel
            room = s.room
        }

        init(_ c: FreeCellInfo, label: String, pattern: String, room: String) {
            weekday = c.weekday
            start = c.start
            end = c.end
            periods = c.periods
            self.pattern = c.pattern == "all" ? pattern : c.pattern
            courseLabel = label
            self.room = room
        }

        var assignment: SlotAssignment {
            SlotAssignment(courseLabel: courseLabel.trimmingCharacters(in: .whitespaces), weekday: weekday,
                           start: start, end: end, periods: periods, pattern: pattern, room: room)
        }
    }

    /// Tippen ins Raster: jedes Feld einzeln oder eine gewählte Lerngruppe mehrfach setzen
    enum EntryMode { case field, stamp }

    @State private var source: TimetableSource?
    @State private var link = ""
    @State private var validFrom = Date.now
    @State private var pickingCalendar = false
    @State private var pickingFile = false
    @State private var loading = false
    @State private var errorText: String?
    @State private var rows: [Row] = []
    @State private var editing: Row?
    /// Freies Feld, das gerade gefüllt wird
    @State private var adding: AddTarget?
    @State private var summary: ScheduleSummary?
    @State private var photo: PhotosPickerItem?

    /// Zuletzt gelesener Kalender und seine Wochen
    @State private var icsText = ""
    @State private var weeks: [CalendarWeekInfo] = []
    @State private var chosenWeeks: Set<String> = []
    /// Kalender kam über den Link (dann läuft der Abgleich weiter), nicht aus einer Datei
    @State private var linked = false

    /// Textstücke des zuletzt gelesenen Bildes oder PDF
    @State private var shotBoxes: [TextBoxInput] = []
    @State private var fillDown = false

    @State private var bell: [BellPeriodInfo] = []
    @State private var editingBell = false
    @State private var doubleLessons = true
    @State private var mode: EntryMode = .field
    @State private var stampLabel = ""
    @State private var stampPattern = "all"
    @State private var stampRoom = ""

    /// Vorhandener Plan, wie er ins Raster geladen wurde (zum Erkennen eigener Änderungen)
    @State private var loadedPlan: [SlotAssignment] = []
    @State private var confirmingBack = false

    struct AddTarget: Identifiable {
        let id = UUID().uuidString
        let cell: FreeCellInfo
    }

    private var included: [Row] { rows.filter(\.include) }
    private var labels: [String] { Array(Set(included.map(\.courseLabel))).sorted() }
    private var showsGrid: Bool { source == .manual || !rows.isEmpty }
    private var yearStart: String { model.schoolYear?.start ?? ISODay.string(validFrom) }

    var body: some View {
        Form {
            if let source {
                backSection
                sourceSection(source)
            } else {
                chooserSection
            }
            if let errorText {
                Section {
                    Label(errorText, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.neg)
                }
            }
            if source == .webUntis, !weeks.isEmpty { weeksSection }
            if showsGrid {
                gridSection
                if !labels.isEmpty { coursesSection }
                applySection
            } else {
                skipSection
            }
        }
        .fileImporter(isPresented: $pickingCalendar,
                      allowedContentTypes: [UTType(filenameExtension: "ics") ?? .data]) { result in
            guard let url = picked(result) else { return }
            attempt {
                let text = try readPickedText(url)
                linked = false
                try readCalendar(text)
            }
        }
        // Zweiter Dateidialog an eigener Ansicht: zwei gleiche Modifikatoren hintereinander
        // überschreiben sich in SwiftUI
        .background {
            Color.clear.fileImporter(isPresented: $pickingFile, allowedContentTypes: [.pdf, .image]) { result in
                guard let url = picked(result) else { return }
                Task { await readFile(url) }
            }
        }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                if summary != nil {
                    Button(nextTitle, action: next).bold()
                } else if showsGrid {
                    Button("Übernehmen", action: apply).bold().disabled(included.isEmpty)
                } else if model.schoolYear != nil, !model.courses.isEmpty, nextTitle == "Weiter" {
                    Button("Überspringen", action: next)
                } else if let later {
                    Button("Später", action: later)
                }
            }
        }
        .sheet(item: $editing) { row in
            SlotEditor(row: row, knownLabels: knownLabels, bell: bell) { updated in
                if let i = rows.firstIndex(where: { $0.id == updated.id }) { rows[i] = updated }
                summary = nil
            } remove: {
                rows.removeAll { $0.id == row.id }
                summary = nil
            }
        }
        .sheet(item: $adding) { target in
            NewSlotSheet(cell: target.cell, knownLabels: knownLabels) { row in
                rows.append(row)
                summary = nil
            }
        }
        .sheet(isPresented: $editingBell) {
            BellScheduleSheet(model: model, periods: bell) { bell = $0 }
        }
        .onAppear(perform: prepare)
        .onChange(of: photo) { _, item in
            guard let item else { return }
            Task { await readPhoto(item) }
        }
        .onChange(of: errorText) { _, text in
            if let text { AccessibilityNotification.Announcement(text).post() }
        }
    }

    // MARK: Schritt 1 – Weg wählen

    private var chooserSection: some View {
        Section {
            ForEach(TimetableSource.allCases) { s in
                Button { choose(s) } label: {
                    HStack(alignment: .top, spacing: 14) {
                        Image(systemName: s.symbol)
                            .font(.title2)
                            .foregroundStyle(Theme.accent)
                            .frame(width: 32)
                            .accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(s.title).font(.headline).foregroundStyle(Color.primary)
                            Text(s.detail).font(.subheadline).foregroundStyle(Theme.text2)
                                .multilineTextAlignment(.leading)
                        }
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(Theme.text3)
                            .accessibilityHidden(true)
                    }
                    .padding(.vertical, 6)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        } header: {
            Text("Woher kommt dein Stundenplan?")
        } footer: {
            Text("Alle drei Wege führen in dasselbe Wochenraster. Dort prüfst und ergänzt du den Plan, bevor du ihn übernimmst.")
        }
    }

    private func choose(_ s: TimetableSource) {
        source = s
        errorText = nil
        if s == .manual, rows.isEmpty { loadCurrentPlan() }
    }

    private func reset() {
        source = nil
        errorText = nil
        rows = []
        loadedPlan = []
        weeks = []
        icsText = ""
        shotBoxes = []
        summary = nil
        linked = false
    }

    // MARK: Schritt 2 – Felder des Weges

    @ViewBuilder
    private func sourceSection(_ s: TimetableSource) -> some View {
        switch s {
        case .webUntis:
            Section {
                TextField("Kalenderlink (webcal:// oder https://)", text: $link)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                Button("Plan mit diesem Link laden") { Task { await loadLink() } }
                    .bold()
                    .disabled(link.trimmingCharacters(in: .whitespaces).isEmpty || loading)
                if loading { ProgressView() }
                Label {
                    VStack(alignment: .leading, spacing: 3) {
                        Text("Dauerhafter Abgleich mit WebUntis").font(.subheadline.weight(.semibold))
                        Text("Mit dem Link schaut NoKuS bei der Benutzung regelmäßig nach. Entfall, Raumänderungen und Zusatztermine erkennt es automatisch und zeigt sie dir als Vorschlag. Geändert wird erst, wenn du bestätigst.")
                            .font(.subheadline).foregroundStyle(Theme.text2)
                    }
                } icon: {
                    Image(systemName: "arrow.triangle.2.circlepath").foregroundStyle(Theme.accent)
                }
            } header: {
                Text("Aus WebUntis")
            } footer: {
                Text("In WebUntis: „Mein Stundenplan“ → ⋮ → „iCal-Abo verwalten“. Der Link enthält nur deinen Plan, keine Schülernamen. Er wird verschlüsselt gespeichert und mit dem PC abgeglichen.")
            }
            Section {
                Button("Kalenderdatei (.ics) wählen …") { pickingCalendar = true }
            } footer: {
                Text("Eine Datei ist nur eine Momentaufnahme. Den Abgleich gibt es nur mit dem Link.")
            }
        case .file:
            Section {
                Button("PDF oder Bilddatei wählen …") { pickingFile = true }
                PhotosPicker("Bild aus den Fotos wählen …", selection: $photo, matching: .images)
                if loading { ProgressView() }
            } header: {
                Text("Aus PDF oder Bild")
            } footer: {
                Text("Am besten klappt das PDF aus Untis oder WebUntis. Bei Bildern: die ganze Woche mit den Wochentagen oben, möglichst groß. Die Datei wird nur auf diesem Gerät gelesen und nicht gespeichert.")
            }
        case .manual:
            Section("Selbst eintragen") {
                Text("Tippe unten auf ein freies Feld und wähle die Lerngruppe. Weichen die Zeiten deiner Schule ab, stelle zuerst die Stundenzeiten ein.")
                    .foregroundStyle(Theme.text2)
            }
        }
    }

    /// Immer oben: zurück zu den drei Wegen. Fragt nach, wenn dabei Einträge verloren gehen.
    private var backSection: some View {
        Section {
            Button {
                let untouched = rows.map(\.assignment) == loadedPlan
                if rows.isEmpty || untouched || summary != nil { reset() } else { confirmingBack = true }
            } label: {
                Label("Zurück zur Auswahl", systemImage: "chevron.backward")
            }
            .confirmationDialog("Zurück zur Auswahl?", isPresented: $confirmingBack, titleVisibility: .visible) {
                Button("Raster verwerfen", role: .destructive, action: reset)
                Button("Hier bleiben", role: .cancel) {}
            } message: {
                Text("Die Stunden im Raster sind noch nicht übernommen und gehen verloren.")
            }
        }
    }

    /// Gewählte Datei; einen Fehler des Dateidialogs zeigen statt still nichts zu tun
    private func picked(_ result: Result<URL, any Error>) -> URL? {
        switch result {
        case .success(let url):
            return url
        case .failure(let error):
            errorText = "Die Datei konnte nicht geöffnet werden: \(error.localizedDescription)"
            return nil
        }
    }

    private var weeksSection: some View {
        Section {
            DisclosureGroup {
                ForEach(weeks, id: \.monday) { w in
                    Toggle(isOn: Binding(
                        get: { chosenWeeks.contains(w.monday) },
                        set: { on in
                            if on { chosenWeeks.insert(w.monday) } else { chosenWeeks.remove(w.monday) }
                            previewCalendar()
                        }
                    )) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("KW \(w.week) (\(w.odd ? "uW" : "gW")) · ab \(ISODay.short(w.monday))")
                            Text(weekDetail(w)).font(.caption).foregroundStyle(Theme.text2)
                        }
                    }
                }
            } label: {
                LabeledContent("Gelesen aus", value: weeksText)
            }
        } header: {
            Text("Wochen")
        } footer: {
            Text("NoKuS nimmt von selbst volle Wochen ohne Ferien und großen Ausfall. Willst du andere, wähle sie hier; nimm am besten eine ungerade und eine gerade (uW und gW). Eine andere Auswahl liest den Plan neu ein.")
        }
    }

    private func weekDetail(_ w: CalendarWeekInfo) -> String {
        let count = "\(w.lessons) \(w.lessons == 1 ? "Termin" : "Termine") an \(w.days) \(w.days == 1 ? "Tag" : "Tagen")"
        return w.full ? count : count + " · Ferien oder Ausfall"
    }

    private var weeksText: String {
        let chosen = weeks.filter { chosenWeeks.contains($0.monday) }
        if chosen.isEmpty { return "noch keine gewählt" }
        return chosen.map { "KW \($0.week)" }.joined(separator: ", ")
    }

    // MARK: Schritt 3 – Raster

    private var gridSection: some View {
        Section {
            Picker("Eintragen", selection: $mode) {
                Text("Einzelne Stunden").tag(EntryMode.field)
                Text("Ganze Lerngruppe").tag(EntryMode.stamp)
            }
            .pickerStyle(.segmented)
            if mode == .stamp { stampFields }
            TimetableGridView(entries: gridEntries) { tapped($0) }
                .padding(.vertical, 6)
            if !shotBoxes.isEmpty {
                Toggle("Doppelstunden: Text steht nur in der ersten Stunde", isOn: $fillDown)
                    .onChange(of: fillDown) { _, _ in previewShot() }
            }
            Toggle("Freie Felder als Doppelstunden", isOn: $doubleLessons)
            Button("Stundenzeiten …") { editingBell = true }
            if source == .manual, !rows.isEmpty {
                Button("Raster leeren", role: .destructive) {
                    rows = []
                    summary = nil
                }
            }
        } header: {
            Text("Stundenplan")
        } footer: {
            Text(gridHint)
        }
    }

    private var gridHint: String {
        var parts = [mode == .stamp
            ? "Schnell, wenn eine Lerngruppe mehrere Stunden hat: einmal wählen, dann alle ihre Felder antippen. Danach die nächste Lerngruppe wählen."
            : "Freies Feld (+) antippen: Stunde eintragen. Stunde antippen: Lerngruppe, Zeit, Woche oder Raum ändern."]
        if source == .webUntis {
            parts.append("Prüfe besonders uW/gW.")
        } else if source == .file {
            parts.append("Aus der Datei gelesen – prüfe jede Stunde. In einer Wochenansicht aus WebUntis steht nicht, ob eine Stunde nur in ungeraden oder geraden Wochen (uW/gW) stattfindet; im Untis-Ausdruck schon.")
        }
        if rows.contains(where: { !$0.include }) {
            parts.append("Gestrichelt mit Text: wird nicht übernommen (Aufsicht, Bereitschaft, Einzeltermin).")
        }
        return parts.joined(separator: " ")
    }

    @ViewBuilder
    private var stampFields: some View {
        let chosen = stampLabel.trimmingCharacters(in: .whitespaces)
        Label(chosen.isEmpty
              ? "Schritt 1: Wähle eine Lerngruppe oder schreibe eine neue."
              : "Schritt 2: Tippe im Raster alle Felder an, in denen „\(chosen)“ Unterricht hat. Nochmal tippen entfernt die Stunde.",
              systemImage: chosen.isEmpty ? "1.circle" : "2.circle")
            .foregroundStyle(Theme.accent)
        if !knownLabels.isEmpty {
            ScrollView(.horizontal) {
                HStack(spacing: 8) {
                    ForEach(knownLabels, id: \.self) { l in
                        let on = stampLabel == l
                        Button(l) { stampLabel = l }
                            .buttonStyle(.bordered)
                            .tint(on ? Theme.accent : Theme.text2)
                            .fontWeight(on ? .bold : .regular)
                            .accessibilityAddTraits(on ? .isSelected : [])
                    }
                }
                .padding(.vertical, 2)
            }
        }
        TextField("Lerngruppe, z. B. 9b Deutsch", text: $stampLabel)
        WeekPatternPicker(pattern: $stampPattern)
        TextField("Raum", text: $stampRoom)
    }

    /// Freie Felder rechnet der Kern aus (Stundenzeiten, uW/gW, Überschneidungen)
    private var freeCellList: [FreeCellInfo] {
        (try? freeCells(bell: bell, doubleLessons: doubleLessons, taken: rows.map(\.assignment))) ?? []
    }

    private var gridEntries: [GridEntry] {
        let free = freeCellList.map { c in
            GridEntry(id: Self.freeID(c), weekday: c.weekday, start: c.start, end: c.end, title: "", subtitle: "",
                      room: "", pattern: c.pattern, excluded: false, warning: false, free: true)
        }
        // Freie ungerade Woche links, freie gerade rechts neben der belegten
        return free.filter { $0.pattern == "odd" } + rows.map(gridEntry) + free.filter { $0.pattern != "odd" }
    }

    private static func freeID(_ c: FreeCellInfo) -> String { "frei-\(c.weekday)-\(c.start)-\(c.pattern)" }

    private func gridEntry(_ r: Row) -> GridEntry {
        let title = r.include ? r.courseLabel : (r.summary.isEmpty ? "Aufsicht" : r.summary)
        return GridEntry(id: r.id, weekday: r.weekday, start: r.start, end: r.end,
                         title: title, subtitle: r.include ? "" : (r.skipReason ?? ""), room: r.room, pattern: r.pattern,
                         excluded: !r.include, warning: r.include && !r.notes.isEmpty,
                         color: r.include ? model.color(forCourse: r.courseLabel) : nil)
    }

    private func tapped(_ e: GridEntry) {
        let stamp = stampLabel.trimmingCharacters(in: .whitespaces)
        if e.free {
            guard let cell = freeCellList.first(where: { Self.freeID($0) == e.id }) else { return }
            if mode == .stamp, !stamp.isEmpty {
                rows.append(Row(cell, label: stamp, pattern: stampPattern, room: stampRoom))
                summary = nil
            } else {
                adding = AddTarget(cell: cell)
            }
        } else if let row = rows.first(where: { $0.id == e.id }) {
            if mode == .stamp, row.include, row.courseLabel == stamp {
                rows.removeAll { $0.id == row.id }
                summary = nil
            } else {
                editing = row
            }
        }
    }

    private var coursesSection: some View {
        Section("\(labels.count) Lerngruppen") {
            ForEach(labels, id: \.self) { l in
                let n = included.filter { $0.courseLabel == l }.count
                LabeledContent(l, value: n == 1 ? "1 Termin" : "\(n) Termine")
            }
        }
    }

    // MARK: Schritt 4 – Übernehmen

    private var applySection: some View {
        Section {
            DatePicker("Plan gilt ab", selection: $validFrom, displayedComponents: .date)
            Button("Stundenplan ab \(ISODay.short(ISODay.string(validFrom))) übernehmen", action: apply)
                .bold()
                .disabled(included.isEmpty)
            if let s = summary {
                Label("\(s.added) Stunden angelegt, \(s.kept) unverändert, \(s.removed) entfernt", systemImage: "checkmark.circle")
                if s.toReview > 0 {
                    Label("\(s.toReview) Stunden mit Einträgen bleiben zur Prüfung erhalten", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(Theme.neg)
                }
                if linked {
                    Label("Der Abgleich mit WebUntis läuft ab jetzt mit.", systemImage: "arrow.triangle.2.circlepath")
                }
                Button(nextTitle, action: next).bold()
            }
        }
    }

    @ViewBuilder
    private var skipSection: some View {
        if model.schoolYear != nil, !model.courses.isEmpty, nextTitle == "Weiter" {
            Section { Button("Überspringen – Stundenplan ist schon da", action: next) }
        } else if let later {
            Section {
                Button("Später einrichten", action: later)
            } footer: {
                Text("Ohne Stundenplan gibt es noch keine Stunden und Lerngruppen. Du holst ihn jederzeit unter Einstellungen → „Stundenplan ändern“ nach.")
            }
        }
    }

    // MARK: Ablauf

    private func prepare() {
        if link.isEmpty { link = model.webUntisLink }
        if bell.isEmpty { bell = model.perform { try $0.bellSchedule() } ?? [] }
        // Hat das Schuljahr noch nicht begonnen (Einrichtung in den Ferien), gilt der Plan
        // ab Schuljahresbeginn – sonst käme der alte Plan der letzten Schulwochen mit
        if let y = model.schoolYear, let s = ISODay.date(y.start), s > validFrom {
            validFrom = s
        }
        if source == nil, let startWith { choose(startWith) }
    }

    /// Vorhandener Plan als Ausgangspunkt zum Ändern
    private func loadCurrentPlan() {
        guard let y = model.schoolYear,
              let current = model.perform({ try $0.timetables(schoolYearId: y.id) })?.last else { return }
        rows = current.slots.map { Row($0) }
        loadedPlan = rows.map(\.assignment)
    }

    private func attempt(_ action: () throws -> Void) {
        do {
            errorText = nil
            try action()
        } catch {
            errorText = error.localizedDescription
        }
    }

    private func loadLink() async {
        loading = true
        defer { loading = false }
        errorText = nil
        let text: String
        do {
            text = try await fetchCalendar(link)
        } catch {
            errorText = "Der Kalender konnte nicht geladen werden: \(error.localizedDescription)"
            return
        }
        // Der Link stimmt, auch wenn gerade Ferien sind und noch kein Plan zu erkennen ist.
        // Erst prüfen, ob überhaupt ein Kalender kam (sonst eine Anmeldeseite)
        attempt {
            _ = try timetableWeeks(icsText: text, validFrom: ISODay.string(validFrom), yearStart: yearStart)
            linked = true
            model.setWebUntisLink(link)
            try readCalendar(text)
        }
    }

    private func readCalendar(_ text: String) throws {
        icsText = text
        rows = []
        summary = nil
        weeks = try timetableWeeks(icsText: text, validFrom: ISODay.string(validFrom), yearStart: yearStart)
        chosenWeeks = Set(weeks.filter(\.automatic).map(\.monday))
        try readRows()
    }

    private func previewCalendar() {
        attempt {
            rows = []
            summary = nil
            if !chosenWeeks.isEmpty { try readRows() }
        }
    }

    private func readRows() throws {
        rows = try previewTimetable(icsText: icsText, validFrom: ISODay.string(validFrom), yearStart: yearStart,
                                    weeks: chosenWeeks.sorted(), bell: bell).map { Row($0) }
    }

    private func readPhoto(_ item: PhotosPickerItem) async {
        loading = true
        defer {
            loading = false
            photo = nil
        }
        guard let data = try? await item.loadTransferable(type: Data.self), let image = UIImage(data: data) else {
            errorText = "Das Bild konnte nicht geöffnet werden."
            return
        }
        await readBoxes { try await TextRecognition.timetableBoxes(in: image) }
    }

    private func readFile(_ url: URL) async {
        loading = true
        defer { loading = false }
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        guard let data = try? Data(contentsOf: url) else {
            errorText = "Die Datei konnte nicht geöffnet werden."
            return
        }
        if data.starts(with: Data("%PDF".utf8)) {
            await readBoxes { try await TextRecognition.timetableBoxes(inPDF: data) }
        } else if let image = UIImage(data: data) {
            await readBoxes { try await TextRecognition.timetableBoxes(in: image) }
        } else {
            errorText = "Die Datei ist weder ein PDF noch ein Bild."
        }
    }

    private func readBoxes(_ read: () async throws -> [TextBoxInput]) async {
        errorText = nil
        do {
            shotBoxes = try await read()
            previewShot()
        } catch {
            errorText = error.localizedDescription
        }
    }

    private func previewShot() {
        attempt {
            rows = try previewTimetableScreenshot(boxes: shotBoxes, knownLabels: model.courses.map(\.label),
                                                  validFrom: ISODay.string(validFrom), fillDown: fillDown,
                                                  bell: bell).map { Row($0) }
            summary = nil
        }
    }

    private var knownLabels: [String] {
        Array(Set(model.courses.map(\.label) + included.map(\.courseLabel)))
            .filter { !$0.isEmpty }.sorted()
    }

    private func apply() {
        guard let y = model.schoolYear else { return }
        errorText = nil
        summary = model.perform {
            try $0.applyTimetable(schoolYearId: y.id, validFrom: ISODay.string(validFrom),
                                  assignments: included.map(\.assignment))
        }
        if summary == nil { errorText = model.message }
        model.reload()
    }
}

/// Jede Woche, nur uW oder nur gW.
private struct WeekPatternPicker: View {
    @Binding var pattern: String

    var body: some View {
        Picker("Woche", selection: $pattern) {
            Text("jede Woche").tag("all")
            Text("nur ungerade (uW)").tag("odd")
            Text("nur gerade (gW)").tag("even")
        }
    }
}

/// Ein freies Feld füllen: Woche und Raum bei Bedarf, dann die Lerngruppe antippen – fertig.
private struct NewSlotSheet: View {
    let cell: FreeCellInfo
    let knownLabels: [String]
    let add: (TimetableImportView.Row) -> Void
    @State private var label = ""
    @State private var pattern = "all"
    @State private var room = ""
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section("Woche und Raum") {
                    if cell.pattern == "all" {
                        WeekPatternPicker(pattern: $pattern)
                    } else {
                        LabeledContent("Woche", value: cell.pattern == "odd" ? "nur ungerade (uW)" : "nur gerade (gW)")
                    }
                    TextField("Raum", text: $room)
                }
                if !knownLabels.isEmpty {
                    Section {
                        ForEach(knownLabels, id: \.self) { l in
                            Button(l) { save(l) }
                        }
                    } header: {
                        Text("Lerngruppe")
                    } footer: {
                        Text("Antippen trägt die Stunde ein.")
                    }
                }
                Section {
                    TextField("z. B. 9b Deutsch", text: $label)
                        .onSubmit { if !label.trimmingCharacters(in: .whitespaces).isEmpty { save(label) } }
                } header: {
                    Text("Neue Lerngruppe")
                } footer: {
                    Text("Klasse oder Stufe, dann Fach (z. B. „Q1 Deutsch G3“). Gleiche Namen ergeben eine Lerngruppe.")
                }
            }
            .navigationTitle("\(Labels.weekday(cell.weekday)) \(cell.start)–\(cell.end)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Eintragen") { save(label) }
                        .disabled(label.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
        }
        .presentationDetents([.medium, .large])
    }

    private func save(_ name: String) {
        add(TimetableImportView.Row(cell, label: name.trimmingCharacters(in: .whitespaces), pattern: pattern, room: room))
        dismiss()
    }
}

/// Uhrzeit „HH:mm“ als Datum für den DatePicker und zurück.
private enum ClockTime {
    static func date(_ hm: String) -> Date {
        let m = TimetableGridView.minutes(hm)
        return Calendar.current.date(bySettingHour: m / 60, minute: m % 60, second: 0, of: .now) ?? .now
    }

    static func string(_ d: Date) -> String {
        let c = Calendar.current.dateComponents([.hour, .minute], from: d)
        return String(format: "%02d:%02d", c.hour ?? 0, c.minute ?? 0)
    }

    static func binding(_ value: Binding<String>) -> Binding<Date> {
        Binding(get: { date(value.wrappedValue) }, set: { value.wrappedValue = string($0) })
    }
}

/// Eine Stunde im Raster bearbeiten.
private struct SlotEditor: View {
    @State var row: TimetableImportView.Row
    let knownLabels: [String]
    let bell: [BellPeriodInfo]
    let save: (TimetableImportView.Row) -> Void
    let remove: () -> Void
    @Environment(\.dismiss) private var dismiss

    private var valid: Bool {
        row.start < row.end && (!row.include || !row.courseLabel.trimmingCharacters(in: .whitespaces).isEmpty)
    }

    var body: some View {
        NavigationStack {
            Form {
                if let reason = row.skipReason {
                    Section {
                        Toggle("Übernehmen", isOn: $row.include)
                        Label(reason, systemImage: "info.circle").foregroundStyle(.secondary)
                    }
                }
                if row.include {
                    Section {
                        TextField("Lerngruppe", text: $row.courseLabel)
                        if !knownLabels.isEmpty {
                            Menu("Vorhandene Lerngruppe wählen") {
                                ForEach(knownLabels, id: \.self) { l in
                                    Button(l) { row.courseLabel = l }
                                }
                            }
                        }
                    } header: {
                        Text("Lerngruppe")
                    } footer: {
                        Text("Gleiche Namen ergeben eine Lerngruppe, z. B. beide Stunden der 9b in Deutsch.")
                    }
                    Section("Zeit") {
                        Picker("Tag", selection: $row.weekday) {
                            ForEach(0..<5, id: \.self) { d in Text(Labels.weekday(UInt8(d))).tag(UInt8(d)) }
                        }
                        DatePicker("Beginn", selection: ClockTime.binding($row.start), displayedComponents: .hourAndMinute)
                        DatePicker("Ende", selection: ClockTime.binding($row.end), displayedComponents: .hourAndMinute)
                    }
                    Section("Woche und Raum") {
                        WeekPatternPicker(pattern: $row.pattern)
                        TextField("Raum", text: $row.room)
                    }
                }
                if !row.summary.isEmpty || !row.notes.isEmpty {
                    Section("Eingelesen") {
                        if !row.summary.isEmpty { LabeledContent("Text", value: row.summary) }
                        if row.occurrences > 0 {
                            LabeledContent("Gefundene Termine", value: "\(row.occurrences)")
                        }
                        ForEach(row.notes, id: \.self) { note in
                            Label(note, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.late)
                        }
                    }
                }
                Section {
                    Button("Aus dem Plan entfernen", role: .destructive) {
                        remove()
                        dismiss()
                    }
                }
            }
            .navigationTitle(row.include ? row.courseLabel : "Stunde")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Fertig") {
                        // Stundennummern zur (womöglich geänderten) Zeit nennt der Kern
                        if let p = try? bellPeriods(bell: bell, start: row.start, end: row.end) { row.periods = p }
                        // Geprüft: Der Hinweis im Raster hat seinen Zweck erfüllt
                        row.notes = []
                        save(row)
                        dismiss()
                    }
                    .disabled(!valid)
                }
            }
        }
    }
}

/// Stundenzeiten der Schule: Grundlage für die freien Felder und die Stundennummern.
struct BellScheduleSheet: View {
    let model: AppModel
    @State var periods: [BellPeriodInfo]
    let saved: ([BellPeriodInfo]) -> Void
    @State private var errorText: String?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    ForEach(periods.indices, id: \.self) { i in
                        HStack {
                            Text("\(periods[i].number). Stunde")
                            Spacer()
                            DatePicker("Beginn der \(periods[i].number). Stunde", selection: time(i, \.start),
                                       displayedComponents: .hourAndMinute)
                                .labelsHidden()
                            Text("–").accessibilityHidden(true)
                            DatePicker("Ende der \(periods[i].number). Stunde", selection: time(i, \.end),
                                       displayedComponents: .hourAndMinute)
                                .labelsHidden()
                        }
                    }
                    Button("Stunde anhängen", action: append).disabled(periods.count >= 16)
                    if periods.count > 1 {
                        Button("Letzte Stunde entfernen", role: .destructive) { periods.removeLast() }
                    }
                } footer: {
                    Text("Zwei Stunden ohne Pause dazwischen bilden im Raster eine Doppelstunde. Ein schon übernommener Plan ändert sich dadurch nicht.")
                }
                if let errorText {
                    Section { Label(errorText, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.neg) }
                }
                Section {
                    Button("Vorlage wiederherstellen") { store([]) }
                }
            }
            .navigationTitle("Stundenzeiten")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button("Sichern") { store(periods) } }
            }
        }
    }

    /// Zeit der i-ten Stunde. Mit Prüfung der Grenzen: Beim Entfernen der letzten Stunde fragt
    /// SwiftUI die Bindung ihrer Zeile noch einmal ab.
    private func time(_ i: Int, _ key: WritableKeyPath<BellPeriodInfo, String>) -> Binding<Date> {
        Binding(
            get: { periods.indices.contains(i) ? ClockTime.date(periods[i][keyPath: key]) : .now },
            set: { if periods.indices.contains(i) { periods[i][keyPath: key] = ClockTime.string($0) } }
        )
    }

    /// Nächste Stunde mit derselben Länge direkt im Anschluss
    private func append() {
        guard let last = periods.last else { return }
        let end = TimetableGridView.minutes(last.end)
        let length = max(5, end - TimetableGridView.minutes(last.start))
        let to = min(23 * 60 + 55, end + length)
        periods.append(BellPeriodInfo(number: last.number + 1, start: last.end,
                                      end: String(format: "%02d:%02d", to / 60, to % 60)))
    }

    private func store(_ list: [BellPeriodInfo]) {
        guard model.perform({ try $0.setBellSchedule(periods: list) }) != nil else {
            errorText = model.message
            return
        }
        saved(model.perform { try $0.bellSchedule() } ?? list)
        dismiss()
    }
}
