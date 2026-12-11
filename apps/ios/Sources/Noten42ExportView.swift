import SwiftUI
import UniformTypeIdentifiers

/// Teilnote setzen (Oberstufe, für Noten42): SoMi (So1, So2, SoG) oder Klausurnote (KG).
struct PartGradeSheet: View {
    let model: GradebookModel
    let personId: String
    let key: String
    @State private var value = ""
    @Environment(\.dismiss) private var dismiss

    private var row: GradeRowInfo? { model.book?.rows.first { $0.personId == personId } }
    private var isKg: Bool { key == GradebookModel.kgKey }
    private var title: String { model.partLabel(for: key) }

    var body: some View { content.privacyGuarded(model.app, "Die Teilnoten") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                if let r = row {
                    Section {
                        if let p = model.partProposal(r, key: key) {
                            HStack {
                                Text(isKg ? "Vorschlag aus Klausuren" : "Vorschlag aus Sonstige Mitarbeit").foregroundStyle(.secondary)
                                Spacer()
                                Button("\(p) P") { value = p }.buttonStyle(.bordered)
                            }
                        }
                        TextField("Punkte 0–15", text: $value)
                            .keyboardType(.numberPad)
                            .font(.title3.monospacedDigit())
                        HStack {
                            Button("Setzen") {
                                if model.setPartGrade(person: personId, value: value, key: key) { dismiss() }
                            }
                            .buttonStyle(.borderedProminent)
                            .disabled(value.trimmingCharacters(in: .whitespaces).isEmpty)
                            if model.partGrade(r, key: key) != nil {
                                Button("Entfernen", role: .destructive) {
                                    if model.setPartGrade(person: personId, value: nil, key: key) { dismiss() }
                                }
                            }
                        }
                        if let m = model.app.message { Text(m).foregroundStyle(Theme.neg) }
                    } footer: {
                        Text(isKg
                             ? "Diese Note setzt du für die Klausuren des Halbjahres (KG). K1 und K2 übernimmt NoKuS aus den eingetragenen Klausuren. In die Noten42-Datei kommt nur die gesetzte Note, nie der Vorschlag."
                             : "Diese Note setzt du für die sonstige Mitarbeit im Zeitraum „\(model.partTitle)“. NoKuS schreibt sie in die Noten42-Datei, nie den Vorschlag.")
                    }
                }
            }
            .navigationTitle(row.map { "\($0.firstName) \($0.lastName) · \(title)" } ?? "")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } } }
            .onAppear { value = row.flatMap { model.partGrade($0, key: key) } ?? "" }
        }
        .presentationDetents([.medium])
    }
}

/// Noten42-Datei füllen: Datei wählen → Kurs → Vorschau → gefüllte Kopie teilen.
/// Das Original bleibt unverändert. Bis zum bestandenen Schreibtest als „Probe“ gekennzeichnet.
struct Noten42ExportSheet: View {
    let model: GradebookModel
    @State private var picking = false
    @State private var fileName = ""
    @State private var fileData: Data?
    @State private var courses: [String] = []
    @State private var course = ""
    @State private var result: Noten42ExportInfo?
    @State private var output: URL?
    @Environment(\.dismiss) private var dismiss

    var body: some View { content.privacyGuarded(model.app, "Der Noten42-Export") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                Section {
                    Label("Probe: Öffne die gefüllte Datei vor dem Weitergeben in Noten42 und prüfe die Werte. Geschrieben werden So1, So2, SoG, K1, K2, KG, Fehl1 und Fehl. K1 und K2 sind die Punkte der ersten beiden Klausuren, KG setzt du im Notenbuch. Die Kursnote trägst du in Noten42 selbst ein.",
                          systemImage: "exclamationmark.triangle")
                        .font(.footnote).foregroundStyle(Theme.late)
                }
                Section {
                    Button(fileData == nil ? "Noten42-Datei wählen" : "Andere Datei wählen") { picking = true }
                    if fileData != nil {
                        LabeledContent("Datei", value: fileName)
                        Picker("Kurs in der Datei", selection: $course) {
                            ForEach(courses, id: \.self) { Text($0).tag($0) }
                        }
                        Button("Vorschau erstellen") { preview() }
                            .disabled(course.isEmpty)
                    }
                } header: {
                    Text("\(model.course.label) · \(model.half). Halbjahr")
                } footer: {
                    Text("Nimm die aktuelle Datei vom Stufenteam. Das Original bleibt unverändert, NoKuS erzeugt eine Kopie.")
                }
                if let r = result {
                    if !r.notes.isEmpty {
                        Section("Hinweise") {
                            ForEach(r.notes, id: \.self) { Text($0).font(.footnote) }
                        }
                    }
                    Section("Was geschrieben wird") {
                        ForEach(r.rows.filter { $0.internalId != nil }, id: \.internalId) { row in
                            VStack(alignment: .leading, spacing: 2) {
                                Text("\(row.lastName), \(row.firstName)")
                                Text(row.fields.isEmpty ? "nichts" : row.fields.joined(separator: " · "))
                                    .font(.footnote.monospacedDigit()).foregroundStyle(.secondary)
                            }
                        }
                    }
                    if !r.withoutId.isEmpty || !r.notInFile.isEmpty {
                        Section {
                            ForEach(r.withoutId, id: \.self) { Text($0) }
                            if !r.notInFile.isEmpty {
                                Text("\(r.notInFile.count) Personen aus NoKuS fehlen in dieser Datei.")
                            }
                        } header: {
                            Text("Nicht zugeordnet")
                        } footer: {
                            Text("Ohne Noten42-Kennung (von Hand oder per Liste aufgenommen) kann NoKuS die Person nicht zuordnen. Lies die Namen dafür einmal aus Noten42 ein.")
                        }
                    }
                    Section {
                        if let output {
                            ShareLink(item: output, preview: Export.preview(output)) { Label("Gefüllte Kopie teilen", systemImage: "square.and.arrow.up") }
                        } else {
                            Button("Gefüllte Kopie erstellen") { write(r) }.bold()
                        }
                    } footer: {
                        Text("Die Kopie enthält wie das Original Namen, Geburtsdaten und Noten des Kurses. Schicke sie nur auf dem dienstlich vorgesehenen Weg weiter.")
                    }
                }
                if let m = model.app.message { Text(m).foregroundStyle(Theme.neg) }
            }
            .navigationTitle("Noten42-Datei füllen")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
            .fileImporter(isPresented: $picking, allowedContentTypes: [UTType(filenameExtension: "not") ?? .data, .data]) { res in
                guard case .success(let url) = res else { return }
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                guard let data = try? Data(contentsOf: url) else { return }
                fileName = url.lastPathComponent
                fileData = data
                result = nil
                output = nil
                if let p = model.app.perform({ _ in try previewNoten42(data: data) }) {
                    courses = p.commonCourses
                    course = p.ownCourse ?? p.commonCourses.first ?? ""
                }
            }
        }
        .onDisappear { if let output { try? FileManager.default.removeItem(at: output) } }
    }

    private func preview() {
        guard let data = fileData else { return }
        output = nil
        result = model.app.perform {
            try $0.noten42Export(courseId: model.course.id, half: model.half, data: data, fileCourse: course)
        }
    }

    private func write(_ r: Noten42ExportInfo) {
        let base = (fileName as NSString).deletingPathExtension
        let ext = (fileName as NSString).pathExtension.isEmpty ? "not" : (fileName as NSString).pathExtension
        let url = Export.tempURL("\(base) (NoKuS).\(ext)")
        do {
            try r.data.write(to: url, options: .completeFileProtection)
            output = url
            // Für die Abschluss-Prüfliste: Noten danach geändert → „Noten42 neu füllen“
            // (im Beispiel lehnt der Kern ab; das ist kein Fehler für die Anzeige)
            try? model.app.store?.markNoten42Filled(courseId: model.course.id, half: model.half)
            model.app.refreshOpen()
        } catch {
            model.app.message = error.localizedDescription
        }
    }
}
