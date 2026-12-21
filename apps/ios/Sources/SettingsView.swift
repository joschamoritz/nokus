import SwiftUI
import UniformTypeIdentifiers

/// Einstellungen, geordnet nach Häufigkeit im Schulalltag: Abgleich, im Schuljahr, einmal
/// einrichten (eine Zeile, Details dahinter), Datenschutz, Gerät (selten).
struct SettingsView: View {
    @Bindable var model: AppModel
    static let appVersion = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "–"
    @State private var confirmDelete = false
    @State private var deleteWord = ""
    @AppStorage(AppLock.minutesKey) private var lockMinutes = 5
    @AppStorage(SyncMode.key) private var syncModeRaw = SyncMode.off.rawValue
    @State private var exportSheet: PasswordExport?
    @State private var pickingBackup = false
    @State private var restoreFile: URL?
    @AppStorage(StartView.key) private var startView = StartView.lesson.rawValue
    @AppStorage(CloudKitSync.enabledKey) private var cloudKitRaw = false
    @AppStorage(Theme.colorsOffKey) private var colorsOff = false
    @State private var showPolicy = false

    /// Kurzstatus des Abgleichs, z. B. „iCloud + WLAN · zuletzt 18:42 · 2 offen“
    private var syncStatus: String {
        let mode = SyncMode(rawValue: syncModeRaw) ?? .off
        let cloudKit = CloudKitSync.available && cloudKitRaw
        guard mode != .off || cloudKit else { return "aus" }
        var ways: [String] = []
        if cloudKit { ways.append("iCloud") }
        if mode != .off { ways.append(mode == .wlan ? "WLAN" : "Cloud-Ordner") }
        var parts = [ways.joined(separator: " + ")]
        if let t = model.pcSyncLast { parts.append("zuletzt \(t.formatted(.dateTime.hour().minute()))") }
        if !model.pcConflicts.isEmpty { parts.append("\(model.pcConflicts.count) offen") }
        return parts.joined(separator: " · ")
    }

    var body: some View {
        Form {
            if model.isDemo {
                Section {
                    Button("Beispiel beenden") { model.endDemo() }.bold()
                } header: {
                    Text("Beispiel")
                } footer: {
                    Text("Im Beispiel sind Abgleich, Sicherung und Löschen gesperrt. Deine echten Daten bleiben unberührt; „Beispiel beenden“ führt zu ihnen zurück.")
                }
            }

            // 1. Am häufigsten
            Section {
                NavigationLink { SyncSettingsView(model: model) } label: {
                    LabeledContent("Abgleich mit anderen Geräten", value: model.isDemo ? "im Beispiel gesperrt" : syncStatus)
                }
                .disabled(model.isDemo)
            } footer: {
                Text("iPad und iPhone gleichen über iCloud ab, der PC über einen Cloud-Ordner oder das WLAN.")
            }

            // 2. Gelegentlich im Schuljahr
            Section {
                NavigationLink("Lerngruppen und Namen") { CoursesSettingsView(model: model) }
                NavigationLink("Stundenplan ändern") { TimetableSettingsView(model: model) }
                Button { exportSheet = .backup } label: {
                    LabeledContent("Sicherung erstellen …",
                                   value: model.lastBackup.map { "zuletzt \(ISODay.short($0))" } ?? "noch keine")
                }
                .disabled(model.isDemo)
                Button("Als Dateien exportieren …") { exportSheet = .archive }
                    .disabled(model.isDemo)
            } header: {
                Text("Im Schuljahr")
            } footer: {
                Text("Die Datenbank ist absichtlich nicht im iCloud-Backup. Erstelle regelmäßig eine Sicherung (mit Passwort verschlüsselt) und lege sie auf einem Dienstspeicher oder USB-Stick ab. „Als Dateien exportieren“ legt alles als Tabellen und Text in eine verschlüsselte ZIP-Datei – lesbar mit jedem Packprogramm, auch ohne NoKuS.")
            }

            // Unterricht und Ansicht: was die App beim Öffnen zeigt, Themen aus Obsidian
            Section {
                Picker("Startansicht", selection: $startView) {
                    ForEach(StartView.allCases, id: \.rawValue) { Text($0.label).tag($0.rawValue) }
                }
                // DESIGN.md, Color Palettes: Grün, Rostrot und Ocker fallen auf neutrale Töne zurück
                Toggle("Farben aus", isOn: $colorsOff)
                NavigationLink { ObsidianSettingsView(app: model) } label: {
                    LabeledContent("Thema und Kursbuch", value: "Obsidian-Ordner")
                }
                NavigationLink("Schnellzugriffe in der Seitenleiste") { ShortcutsSettingsView(model: model) }
                NavigationLink("Textbausteine für Kommentare") { SnippetsView(app: model) }
                NavigationLink("Papierkorb") { TrashView(app: model) }
            } header: {
                Text("Unterricht und Ansicht")
            } footer: {
                Text("\((StartView(rawValue: startView) ?? .lesson).detail) „Farben aus“ zeigt Werte und Anwesenheit ohne Grün, Rostrot und Ocker; sie bleiben an Zeichen, Position und Wort erkennbar. Unter „Thema und Kursbuch“ wählst du den Ordner mit deinen Stundenentwürfen (Obsidian); NoKuS übernimmt daraus das Thema jeder Stunde.")
            }

            // 3. Einmal am Anfang: eine Zeile, Details dahinter
            Section {
                NavigationLink { SchoolSetupSettingsView(model: model) } label: {
                    LabeledContent("Schuljahr einrichten", value: model.schoolYear?.label ?? "")
                }
            } footer: {
                Text("Zeitraum, Bundesland, Ferien und freie Tage, Halbjahre und Quartale, Stundenplan einlesen, Fächerfarben – braucht man meist nur zu Beginn des Schuljahres.")
            }

            // 4. Datenschutz und Recht
            Section {
                NavigationLink {
                    RetentionView(model: model)
                } label: {
                    LabeledContent("Löschfristen", value: model.retentionDue > 0 ? "\(model.retentionDue) fällig" : "")
                }
                Picker("App-Sperre nach", selection: $lockMinutes) {
                    ForEach(AppLock.choices, id: \.self) { m in
                        Text(m == 0 ? "sofort" : "\(m) Min.").tag(m)
                    }
                }
                NavigationLink("Selbstdokumentation für die Genehmigung") { SelfDocView(model: model) }
                NavigationLink("Rechtsgrundlagen") { LegalView(land: model.schoolYear?.land ?? "NW") }
                PseudonymToggle(model: model)
                // Pflicht für den App Store (Guideline 5.1.1(i) und 1.5): Datenschutzerklärung und Kontakt in der App
                // Eine Zeile: in der App lesen oder online öffnen
                HStack {
                    Label("Datenschutzerklärung", systemImage: "hand.raised")
                    Spacer()
                    Button("Lesen") { showPolicy = true }
                        .buttonStyle(.bordered)
                    Link(destination: AppLinks.privacy) {
                        Label("Online", systemImage: "safari")
                    }
                    .buttonStyle(.bordered)
                }
                Link(destination: AppLinks.support) {
                    Label("Hilfe und Kontakt", systemImage: "questionmark.circle")
                }
                FeedbackRow()
            } header: {
                Text("Datenschutz und Recht")
            } footer: {
                Text("Pseudonyme für Korrekturen: Dauerkürzel (K01, K02 …) je Lerngruppe, um Scans und Korrekturhilfen außerhalb von NoKuS ohne Namen zu führen; die Liste steht im Kurs unter „Mehr“. Die App-Sperre fragt nach Face ID oder Gerätecode, höchstens nach 15 Minuten im Hintergrund. Für private Geräte braucht es je nach Land eine Genehmigung der Schulleitung oder eine Anzeige an die Schule; NoKuS erstellt die Anlage dazu. Fristen und Rechtsgrundlagen richten sich nach dem Land des Schuljahres und gelten für das Gymnasium.")
            }

            // 5. Selten
            Section {
                if !model.isDemo {
                    Button("Beispiel ansehen") { Task { await model.startDemo() } }
                }
                Button("Sicherung wiederherstellen …") { pickingBackup = true }
                    .disabled(model.isDemo)
                DisclosureGroup("Angaben zur Datenbank") {
                    LabeledContent("Kern", value: model.coreVersion)
                    if let s = model.status {
                        LabeledContent("Verschlüsselung", value: "SQLCipher \(s.cipherVersion)")
                        LabeledContent("Schema-Version", value: "\(s.schemaVersion)")
                    }
                }
                Button("Alles löschen …", role: .destructive) {
                    deleteWord = ""
                    confirmDelete = true
                }
                .disabled(model.isDemo)
            } header: {
                Text("Gerät")
            } footer: {
                Text("„Beispiel ansehen“ öffnet ein erfundenes Schuljahr zum Ausprobieren oder Vorführen, getrennt von deinen Daten. „Alles löschen“ entfernt Schuljahr, Stundenplan, Lerngruppen, Namen und alle Einträge auf diesem \(Device.name) und den Schlüssel dazu. Das lässt sich nicht rückgängig machen; danach startet die Einrichtung neu.")
            }

            // Über NoKuS: Marke, Name, Version (ohne Daten)
            Section {
                HStack(spacing: 10) {
                    AboutMark()
                    VStack(alignment: .leading, spacing: 2) {
                        NoKuSWordmark(size: 17)
                        Text(NoKuSWordmark.tagline).font(.subheadline).foregroundStyle(Theme.text2)
                        Text("Version \(Self.appVersion) · Kern \(model.coreVersion)")
                            .font(.footnote.monospacedDigit()).foregroundStyle(Theme.text2)
                    }
                }
                .accessibilityElement(children: .combine)
                .padding(.vertical, 4)
                if UIApplication.shared.supportsAlternateIcons {
                    AppIconPicker().padding(.vertical, 4)
                }
                // Lizenzpflichten der mitgelieferten Bausteine (Prüfung Abhängigkeiten 20.12.2026)
                NavigationLink("Lizenzen und Hinweise") { LicensesView() }
            } header: {
                Text("Über NoKuS")
            } footer: {
                Text("Das App-Symbol gilt nur auf diesem \(Device.name).")
            }
        }
        .navigationTitle("Einstellungen")
        .navigationDestination(isPresented: $showPolicy) { PrivacyPolicyView() }
        .alert("Wirklich alles löschen?", isPresented: $confirmDelete) {
            TextField("LÖSCHEN", text: $deleteWord)
                .textInputAutocapitalization(.characters)
            Button("Abbrechen", role: .cancel) {}
            Button("Endgültig löschen", role: .destructive) {
                if deleteWord.trimmingCharacters(in: .whitespaces).uppercased() == "LÖSCHEN" {
                    model.resetAll()
                }
            }
        } message: {
            Text("Alle Daten auf diesem \(Device.name) werden entfernt. Tippe zur Bestätigung LÖSCHEN ein.")
        }
        .sheet(item: $exportSheet) { kind in PasswordExportSheet(model: model, kind: kind) }
        .fileImporter(isPresented: $pickingBackup, allowedContentTypes: [.data]) { result in
            if case .success(let url) = result { restoreFile = url }
        }
        .sheet(item: Binding(get: { restoreFile.map(PickedFile.init) }, set: { restoreFile = $0?.url })) { f in
            BackupRestoreSheet(model: model, file: f.url)
        }
    }
}

struct PickedFile: Identifiable {
    let url: URL
    var id: String { url.absoluteString }
}

/// Was mit Passwort exportiert wird: Sicherung (Datenbank) oder Dateien (ZIP mit CSV/Markdown).
enum PasswordExport: String, Identifiable {
    case backup, archive
    var id: String { rawValue }

    var title: String { self == .backup ? "Sicherung" : "Als Dateien exportieren" }
    var action: String { self == .backup ? "Sicherung erstellen" : "Exportieren" }
    var done: String { self == .backup ? "Sicherung erstellt" : "Export erstellt" }
    var hint: String {
        switch self {
        case .backup:
            return "Ohne dieses Passwort lässt sich die Sicherung nicht wiederherstellen – auch nicht von dir."
        case .archive:
            return "Je Lerngruppe Kursbuch, Notenbücher, Fehlzeiten und Eindrücke, dazu alle Rohdaten – als Tabellen (CSV) und Text (Markdown) in einer ZIP-Datei, verschlüsselt mit diesem Passwort. Öffnen lässt sie sich mit jedem Packprogramm, z. B. 7-Zip, auch ohne NoKuS. Die ZIP-Verschlüsselung schützt das Passwort schwächer als die Sicherung: Wähle einen Satz aus vier, fünf Wörtern. Zum Aufbewahren nimm die Sicherung; die ZIP-Datei ist für die Weitergabe und zum Lesen ohne NoKuS gedacht."
        }
    }
    var afterwards: String {
        switch self {
        case .backup:
            return "Wähle „In Dateien sichern“ und einen Dienstspeicher oder USB-Stick. Bewahre das Passwort getrennt von der Datei auf."
        case .archive:
            return "Wähle „In Dateien sichern“ und einen Dienstspeicher oder USB-Stick. Entpackt enthält die Datei Schülerdaten im Klartext: nur auf einem verschlüsselten Datenträger entpacken und nach der Löschfrist löschen."
        }
    }
}

/// Sicherung oder Export erstellen: Passwort zweimal, dann Teilen-Blatt (Dateien, USB, AirDrop).
struct PasswordExportSheet: View {
    let model: AppModel
    let kind: PasswordExport
    @State private var password = ""
    @State private var repeated = ""
    @State private var file: URL?
    @Environment(\.dismiss) private var dismiss

    /// Mindestlänge wie im Kern: Sicherung und Export 12 Zeichen und mindestens 6 verschiedene
    /// (backup.rs MIN_PASSWORD_*, archive.rs MIN_EXPORT_PASSWORD_*; Sicherung seit 14.12.2026).
    /// Gezählt wie in Rust nach Unicode-Zeichen; die verbindliche Prüfung bleibt im Kern.
    private var minLength: Int { 12 }
    private var minDistinct: Int { 6 }
    private var tooShort: Bool { password.unicodeScalars.count < minLength }
    private var tooUniform: Bool { Set(password.unicodeScalars).count < minDistinct }
    private var valid: Bool { !tooShort && !tooUniform && password == repeated }

    var body: some View {
        NavigationStack {
            Form {
                if let file {
                    Section {
                        Label(kind.done, systemImage: "checkmark.circle").foregroundStyle(Theme.pos)
                        // Eigenes Teilen-Blatt statt ShareLink: Die zusätzliche Tipp-Erkennung am
                        // ShareLink verschluckte im Formular das Antippen (Gerätetest 14.12.2026).
                        // Für „letzte Sicherung am …“ zählt erst das erfolgreiche Ablegen.
                        Button {
                            SharePresentations.present(file) { completed in
                                if completed && kind == .backup { model.backupSaved() }
                            }
                        } label: {
                            Label("Sichern unter …", systemImage: "square.and.arrow.up")
                        }
                    } footer: {
                        Text(kind.afterwards)
                    }
                } else {
                    Section {
                        SecureField("Passwort (mind. \(minLength) Zeichen)", text: $password)
                        SecureField("Passwort wiederholen", text: $repeated)
                    } footer: {
                        Text(password.isEmpty || valid ? kind.hint :
                             tooShort ? "Mindestens \(minLength) Zeichen." :
                             tooUniform ? "Mindestens \(minDistinct) verschiedene Zeichen, keine Wiederholung wie „aaaa…“." :
                             "Die Passwörter stimmen nicht überein.")
                    }
                    Section {
                        Button(kind.action) {
                            file = kind == .backup
                                ? model.exportBackup(password: password)
                                : model.exportArchive(password: password)
                        }
                        .bold().disabled(!valid)
                        if let m = model.message { Text(m).foregroundStyle(Theme.neg) }
                    }
                }
            }
            .navigationTitle(kind.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
        }
        .onDisappear {
            // Die Kopie im temporären Ordner nicht liegen lassen
            if let file { try? FileManager.default.removeItem(at: file) }
        }
    }
}

/// Sicherung wiederherstellen: Passwort, Bestätigung, ersetzt alle Daten.
struct BackupRestoreSheet: View {
    let model: AppModel
    let file: URL
    @State private var password = ""
    @State private var confirm = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent("Datei", value: file.lastPathComponent)
                    SecureField("Passwort der Sicherung", text: $password)
                } footer: {
                    Text("Die Wiederherstellung ersetzt alle Daten auf diesem \(Device.name) durch den Stand der Sicherung.")
                }
                Section {
                    Button("Wiederherstellen …", role: .destructive) { confirm = true }
                        .disabled(password.isEmpty)
                    if let m = model.message { Text(m).foregroundStyle(Theme.neg) }
                }
            }
            .navigationTitle("Wiederherstellen")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } } }
            .confirmationDialog("Alle Daten auf diesem \(Device.name) durch die Sicherung ersetzen?", isPresented: $confirm, titleVisibility: .visible) {
                Button("Ersetzen", role: .destructive) {
                    if model.restoreBackup(from: file, password: password) { dismiss() }
                }
            }
        }
    }
}

/// Aktueller Stundenplan im Raster, frühere Pläne und Neueinlesen ab einem Datum.
struct TimetableSettingsView: View {
    @Bindable var model: AppModel
    @State private var plans: [TimetableInfo] = []
    @State private var opening: Opening?

    /// Womit die Einrichtung geöffnet wird: Auswahl der Wege oder gleich der Plan im Raster
    private enum Opening: String, Identifiable {
        case new, change
        var id: String { rawValue }
    }

    var body: some View {
        Form {
            if let current = plans.last {
                Section {
                    TimetableGridView(entries: current.slots.enumerated().map { i, s in
                        GridEntry(id: "\(i)", weekday: s.weekday, start: s.start, end: s.end,
                                  title: s.courseLabel, subtitle: "", room: s.room, pattern: s.pattern,
                                  excluded: false, warning: false,
                                  color: model.color(forCourse: s.courseLabel))
                    })
                    .padding(.vertical, 6)
                } header: {
                    Text("Gültig ab \(ISODay.short(current.validFrom))")
                }
            } else {
                Section { Text("Noch kein Stundenplan gespeichert.").foregroundStyle(.secondary) }
            }
            Section {
                if !plans.isEmpty {
                    Button("Plan im Raster ändern …") { opening = .change }.bold()
                }
                Button("Neuen Plan einlesen …") { opening = .new }.bold()
            } footer: {
                Text("Bei einem Planwechsel: ab dem Gültigkeitsdatum werden die Stunden neu erzeugt. Stunden mit Eindrücken oder Anwesenheit bleiben erhalten und werden zur Prüfung angezeigt.")
            }
            if plans.count > 1 {
                Section("Frühere Pläne") {
                    ForEach(plans.dropLast().reversed(), id: \.validFrom) { p in
                        LabeledContent("ab \(ISODay.short(p.validFrom))", value: "\(p.slots.count) Termine")
                    }
                }
            }
        }
        .navigationTitle("Stundenplan")
        .onAppear(perform: refresh)
        // Ganzer Bildschirm wie in der Ersteinrichtung: Im Blatt war das Raster zu klein (iPad-Test 21.12.2026)
        .fullScreenCover(item: $opening, onDismiss: refresh) { what in
            NavigationStack {
                TimetableImportView(model: model, next: { opening = nil }, nextTitle: "Fertig",
                                    startWith: what == .change ? .manual : nil)
                    .navigationTitle(what == .change ? "Stundenplan ändern" : "Neuen Plan einlesen")
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) { Button("Schließen") { opening = nil } }
                    }
            }
            .tint(Theme.accent)
        }
    }

    private func refresh() {
        guard let y = model.schoolYear else { return }
        plans = model.perform { try $0.timetables(schoolYearId: y.id) } ?? []
    }
}

/// Lerngruppen mit Personenzahl; Namen einfügen oder aus Noten42 lesen.
struct CoursesSettingsView: View {
    @Bindable var model: AppModel
    @State private var selected: CourseInfo?

    var body: some View {
        Form {
            Section {
                ForEach(model.sortedCourses, id: \.id) { course in
                    Button {
                        selected = course
                    } label: {
                        LabeledContent(course.label, value: "\(model.members(of: course).count) Personen")
                    }
                }
            } footer: {
                Text("Neue Lerngruppen entstehen beim Einlesen des Stundenplans oder durch Fortführen aus dem Vorjahr.")
            }
            ContinuationSection(model: model)
        }
        .navigationTitle("Lerngruppen und Namen")
        .sheet(item: $selected) { course in
            NamesImportView(model: model, course: course)
        }
    }
}

/// Einmal zu Beginn des Schuljahres: alles, was das Jahr festlegt, auf einer Seite.
struct SchoolSetupSettingsView: View {
    @Bindable var model: AppModel

    var body: some View {
        Form {
            if let y = model.schoolYear {
                Section("Schuljahr") {
                    LabeledContent("Schuljahr", value: y.label)
                    LabeledContent("Zeitraum", value: "\(ISODay.short(y.start)) – \(ISODay.short(y.end))")
                    if !model.isDemo {
                        NavigationLink("Name, Zeitraum und Halbjahre korrigieren") {
                            EditSchoolYearView(model: model, year: y)
                        }
                    }
                    SchoolYearLandRow(model: model)
                }
            }
            Section {
                NavigationLink("Ferien und freie Tage") {
                    CalendarView(model: model).navigationTitle("Ferien und freie Tage")
                }
                NavigationLink("Halbjahre und Quartale") { SchoolPeriodsView(app: model) }
                NavigationLink("Stundenplan (WebUntis, PDF oder Bild, selbst eintragen)") { TimetableSettingsView(model: model) }
            } header: {
                Text("Kalender und Stundenplan")
            }
            Section {
                NavigationLink("Notenschlüssel für Prozente") { GradingKeyView(model: model) }
            } header: {
                Text("Noten")
            } footer: {
                Text("Eine eigene Löschfrist stellst du unter „Löschfristen“ ein.")
            }
            Section {
                NavigationLink("Fächerfarben") { SubjectColorsView(model: model) }
            } header: {
                Text("Darstellung")
            }
        }
        .navigationTitle("Schuljahr einrichten")
    }
}

/// Schuljahr korrigieren (z. B. falscher erster Schultag beim Anlegen). Die Stunden werden
/// danach abgeglichen; Stunden mit Einträgen bleiben in jedem Fall erhalten.
struct EditSchoolYearView: View {
    @Bindable var model: AppModel
    let year: SchoolYearInfo
    @State private var label = ""
    @State private var start = Date.now
    @State private var end = Date.now
    @State private var secondHalf = Date.now
    @State private var loaded = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Form {
            Section {
                TextField("Bezeichnung", text: $label)
                DatePicker("Erster Schultag", selection: $start, displayedComponents: .date)
                DatePicker("Letzter Schultag", selection: $end, displayedComponents: .date)
                DatePicker("Beginn 2. Halbjahr", selection: $secondHalf, displayedComponents: .date)
            } footer: {
                Text("Ändert sich der Zeitraum, lade danach unter „Ferien und freie Tage“ die Ferien neu. Stunden mit Einträgen bleiben erhalten.")
            }
            Section {
                Button("Speichern", action: save)
                    .disabled(label.trimmingCharacters(in: .whitespaces).isEmpty)
                if let m = model.message { Text(m).foregroundStyle(Theme.neg) }
            }
        }
        .navigationTitle("Schuljahr korrigieren")
        .onAppear {
            guard !loaded else { return }
            loaded = true
            label = year.label
            start = ISODay.date(year.start) ?? start
            end = ISODay.date(year.end) ?? end
            let h = model.perform { try $0.secondHalfStart(schoolYearId: year.id) } ?? nil
            secondHalf = h.flatMap { ISODay.date($0) } ?? secondHalf
        }
    }

    private func save() {
        let ok = model.perform {
            try $0.updateSchoolYear(schoolYearId: year.id, label: label, start: ISODay.string(start),
                                    end: ISODay.string(end), secondHalfStart: ISODay.string(secondHalf))
        } != nil
        if ok {
            model.reload()
            dismiss()
        }
    }
}

/// Farbe je Fach (mit dem PC abgeglichen).
struct SubjectColorsView: View {
    @Bindable var model: AppModel

    var body: some View {
        Form {
            Section {
                ForEach(model.subjects, id: \.self) { subject in
                    HStack {
                        SubjectDot(color: model.subjectColors[subject].map(SubjectPalette.color))
                        Text(subject)
                        Spacer()
                        Menu {
                            Button("Keine Farbe") { model.setColor(nil, forSubject: subject) }
                            ForEach(SubjectPalette.colors.indices, id: \.self) { i in
                                Button {
                                    model.setColor(i, forSubject: subject)
                                } label: {
                                    Label(SubjectPalette.colors[i].name, systemImage: "circle.fill")
                                }
                            }
                        } label: {
                            Text(model.subjectColors[subject].map { SubjectPalette.colors[$0].name } ?? "Farbe wählen")
                        }
                    }
                }
            } footer: {
                Text("Die Farbe erscheint in der Kursliste, unter „Heute“ und im Wochenraster – auf allen Geräten gleich. Das Fach ergibt sich aus dem Namen der Lerngruppe („9b Deutsch“ → Deutsch).")
            }
        }
        .navigationTitle("Fächerfarben")
    }
}
