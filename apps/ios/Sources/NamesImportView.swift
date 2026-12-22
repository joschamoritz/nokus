import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Namensliste einfügen oder Noten42-Datei wählen → Vorschau mit Hinweisen → übernehmen.
struct NamesImportView: View {
    @Bindable var model: AppModel
    let course: CourseInfo
    @Environment(\.dismiss) private var dismiss

    @State private var text = ""
    @State private var lastNameFirst = true
    @State private var validFrom = Date.now
    @State private var added: UInt32?
    @State private var pickingNoten42 = false
    @State private var noten42Data: Data?
    @State private var noten42: Noten42Preview?
    @State private var takeGender = false
    @State private var noten42Added: UInt32?
    @State private var noten42Error: String?
    @State private var imageError: String?
    @State private var photo: PhotosPickerItem?
    @State private var pickingImage = false
    @State private var recognizing = false
    @State private var recognized: Int?

    private var proposals: [NameProposal] {
        previewNames(text: text, lastNameFirst: lastNameFirst)
    }

    var body: some View { content.privacyGuarded(model, "Die Namensliste") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                Section {
                    // Dateidialog direkt am eigenen Knopf: Ein gemeinsamer Dialog für Noten42 und Bild
                    // öffnete sich nicht oder verwechselte beide (iPad-Test 21.12.2026)
                    Button("Noten42-Datei wählen …") { pickingNoten42 = true }
                        .fileImporter(isPresented: $pickingNoten42,
                                      allowedContentTypes: [UTType(filenameExtension: "not") ?? .data, .data]) { readNoten42($0) }
                    if let p = noten42 {
                        LabeledContent("Jahrgang", value: "\(p.level) · \(p.term)")
                        LabeledContent("Eigener Kurs", value: p.ownCourse ?? "nicht eindeutig")
                        LabeledContent("Personen", value: "\(p.people.count)")
                        Toggle("Geschlecht übernehmen", isOn: $takeGender)
                        Button("\(p.people.count) Personen übernehmen") {
                            guard let data = noten42Data else { return }
                            noten42Added = model.perform {
                                try $0.importNoten42(courseId: course.id, data: data, takeGender: takeGender, validFrom: ISODay.string(validFrom))
                            }
                            noten42Error = noten42Added == nil ? model.message : nil
                            model.reload()
                        }
                        .bold()
                        if let n = noten42Added {
                            Label(n == 0
                                  ? "Alle Personen waren schon in der Lerngruppe."
                                  : "\(n) Personen aufgenommen (bereits vorhandene übersprungen)",
                                  systemImage: "checkmark.circle")
                                .foregroundStyle(Theme.pos)
                        }
                    }
                    if let m = noten42Error {
                        Label(m, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.neg)
                    }
                } header: {
                    Text("Aus Noten42")
                } footer: {
                    Text("Die .not-Datei, die du aus Noten42 gespeichert hast. Übernommen werden nur Name, Vorname und die Noten42-Kennung, auf Wunsch das Geschlecht. Geburtsdatum, E-Mail-Adressen und Noten liest NoKuS nicht. Lösche die Datei danach aus iCloud und Downloads.")
                }
                Section {
                    // Je Knopf eine eigene Zeile: Zwei Knöpfe in einer Formularzeile lösen beide aus
                    PhotosPicker("Bild aus den Fotos wählen …", selection: $photo, matching: .images)
                    Button("Bild aus Dateien wählen …") { pickingImage = true }
                        .fileImporter(isPresented: $pickingImage, allowedContentTypes: [.image]) { readImageFile($0) }
                    if let m = imageError {
                        Label(m, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.neg)
                    }
                    if recognizing {
                        ProgressView("Text wird erkannt …")
                    } else if let n = recognized {
                        Label("\(n) Zeilen erkannt – unten prüfen und übernehmen", systemImage: "text.viewfinder")
                    }
                } header: {
                    Text("Aus Screenshot")
                } footer: {
                    Text("Z. B. ein Bildschirmfoto der Kursliste aus WebUntis, SchILD oder Noten42. Die Texterkennung läuft nur auf diesem Gerät. Das Bild wird nicht gespeichert – lösche den Screenshot danach aus den Fotos.")
                }
                .onChange(of: photo) { _, item in
                    guard let item else { return }
                    Task {
                        if let data = try? await item.loadTransferable(type: Data.self),
                           let image = UIImage(data: data) {
                            await recognize(image)
                        } else {
                            imageError = "Das Bild konnte nicht geöffnet werden."
                        }
                        photo = nil
                    }
                }
                Section {
                    TextEditor(text: $text)
                        .frame(minHeight: 160)
                        .font(.body.monospaced())
                    Picker("Reihenfolge ohne Komma", selection: $lastNameFirst) {
                        Text("Nachname Vorname").tag(true)
                        Text("Vorname Nachname").tag(false)
                    }
                    DatePicker("Mitglied ab", selection: $validFrom, displayedComponents: .date)
                } header: {
                    Text("Liste einfügen")
                } footer: {
                    Text("Eine Person pro Zeile. „Nachname, Vorname“ wird immer richtig erkannt. Nummerierung und Kopfzeilen werden übersprungen.")
                }
                if !proposals.isEmpty {
                    Section("Vorschau · \(proposals.count) Personen") {
                        ForEach(proposals, id: \.line) { p in
                            VStack(alignment: .leading) {
                                Text("\(p.lastName), \(p.firstName)")
                                ForEach(p.notes, id: \.self) { n in
                                    Text(n).font(.caption).foregroundStyle(Theme.neg)
                                }
                            }
                        }
                    }
                    Section {
                        Button("Übernehmen") {
                            added = model.perform {
                                try $0.addMembers(courseId: course.id, names: proposals, validFrom: ISODay.string(validFrom))
                            }
                            model.reload()
                        }
                        .bold()
                        if added == nil, let m = model.message {
                            Label(m, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.neg)
                        }
                        if let n = added {
                            Label("\(n) Personen aufgenommen (bereits vorhandene übersprungen)", systemImage: "checkmark.circle")
                        }
                    }
                }
                // Gleich danach das Notenbuch einrichten, solange es noch keine Leistungen hat
                // (Vergleich mit TeacherTool/iDoceo, 22.12.2026: Notensystem schon beim Import wählen)
                if (added ?? 0) > 0 || (noten42Added ?? 0) > 0 {
                    GradebookSetupSection(model: model, course: course)
                }
            }
            .navigationTitle(course.label)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } }
            }
        }
        .tint(Theme.accent)
    }

    /// Inhalt der gewählten Datei (mit Zugriffsrecht für Dateien außerhalb der App)
    private func contents(_ result: Result<URL, any Error>) throws -> Data {
        let url = try result.get()
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        return try Data(contentsOf: url)
    }

    private func readNoten42(_ result: Result<URL, any Error>) {
        noten42 = nil
        noten42Data = nil
        noten42Added = nil
        noten42Error = nil
        do {
            let data = try contents(result)
            noten42 = try previewNoten42(data: data)
            noten42Data = data
        } catch {
            noten42Error = error.localizedDescription
        }
    }

    private func readImageFile(_ result: Result<URL, any Error>) {
        guard let data = try? contents(result), let image = UIImage(data: data) else {
            imageError = "Das Bild konnte nicht geöffnet werden."
            return
        }
        Task { await recognize(image) }
    }

    /// Erkannte Zeilen in das Eingabefeld übernehmen; die Vorschau darunter prüft sie wie eine eingefügte Liste.
    private func recognize(_ image: UIImage) async {
        recognizing = true
        defer { recognizing = false }
        do {
            let lines = try await TextRecognition.lines(in: image)
            recognized = lines.count
            text = (text.isEmpty ? "" : text + "\n") + lines.joined(separator: "\n")
            imageError = nil
        } catch {
            recognized = nil
            imageError = error.localizedDescription
        }
    }
}

/// Notenbuch direkt nach dem Import einrichten: Vorlage und ganze Noten. Nur solange das Notenbuch
/// des laufenden Halbjahres noch keine Leistungen hat; danach gilt „Kennlinie und Vorlage …“.
private struct GradebookSetupSection: View {
    @Bindable var model: AppModel
    let course: CourseInfo
    @State private var half: UInt8 = 1
    @State private var book: GradeBookInfo?
    @State private var template = ""
    @State private var whole = false
    @State private var done = false

    private var pointsTemplate: Bool { template.hasPrefix("oberstufe") }

    var body: some View {
        Group {
            if let b = book, b.assessments.isEmpty {
                Section {
                    Picker("Vorlage", selection: $template) {
                        ForEach(["deutsch_sek1", "geschichte_sek1", "oberstufe_schriftlich", "oberstufe_muendlich"], id: \.self) {
                            Text(GradeLabels.template($0)).tag($0)
                        }
                    }
                    if !pointsTemplate {
                        Toggle("Ganze Noten ohne Tendenz", isOn: $whole)
                    }
                    Button("Notenbuch so einrichten") { apply(b) }
                        .disabled(template == b.template && whole == (b.scale == "grades"))
                    if done {
                        Label("Notenbuch eingerichtet", systemImage: "checkmark.circle")
                            .foregroundStyle(Theme.pos)
                    }
                } header: {
                    Text("Notenbuch · \(half). Halbjahr")
                } footer: {
                    Text("Vorgeschlagen ist die Vorlage, die zu Name und Stufe der Lerngruppe passt. Gewichte änderst du später im Notenbaum.")
                }
            }
        }
        .onAppear { load() }
    }

    private func load() {
        let today = ISODay.string(.now)
        var b = model.perform { try $0.gradebook(courseId: course.id, half: 1, part: 0, today: today) }
        half = 1
        // Nach dem Ende des 1. Halbjahres das 2. einrichten (wie das Notenbuch selbst)
        if let first = b, today > first.end {
            half = 2
            b = model.perform { try $0.gradebook(courseId: course.id, half: 2, part: 0, today: today) }
        }
        book = b
        template = b?.template ?? ""
        whole = b?.scale == "grades"
    }

    private func apply(_ b: GradeBookInfo) {
        if template != b.template {
            model.perform { try $0.applyTemplate(courseId: course.id, half: half, template: template) }
        }
        if !pointsTemplate {
            let now = model.perform { try $0.gradebook(courseId: course.id, half: half, part: 0, today: ISODay.string(.now)) }
            if let now, whole != (now.scale == "grades") {
                model.perform { try $0.setWholeGrades(courseId: course.id, half: half, whole: whole) }
            }
        }
        load()
        done = true
    }
}
