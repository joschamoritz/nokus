import SwiftUI
import UniformTypeIdentifiers

/// Teilnote setzen: Oberstufe SoMi (So1, So2, SoG) oder Klausurnote (KG) für Noten42, Sek I die
/// Quartalsnote als Gesamtnote.
struct PartGradeSheet: View {
    let model: GradebookModel
    let personId: String
    let key: String
    @Environment(\.dismiss) private var dismiss

    private var row: GradeRowInfo? { model.book?.rows.first { $0.personId == personId } }
    private var isKg: Bool { key == GradebookModel.kgKey }
    private var title: String { model.partLabel(for: key) }
    private var isTotal: Bool { key.hasPrefix("note_q") }
    private var points: Bool { model.book?.scale == "points" }

    private var hint: String {
        if isTotal {
            return "Tippen setzt die Quartalsnote als Gesamtnote. Sie steht in der Halbjahresansicht zur Übersicht und ändert den Vorschlag für das Halbjahr nicht."
        }
        if isKg {
            return "Tippen setzt die Note. Diese Note setzt du für die Klausuren des Halbjahres (KG). K1 und K2 übernimmt NoKuS aus den eingetragenen Klausuren. In die Noten42-Datei kommt nur die gesetzte Note, nie der Vorschlag."
        }
        return "Tippen setzt die Note für die sonstige Mitarbeit, Zeitraum „\(title)“. NoKuS schreibt sie in die Noten42-Datei, nie den Vorschlag."
    }

    var body: some View { content.privacyGuarded(model.app, "Die Teilnoten") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                if let r = row {
                    Section {
                        if let p = model.partProposal(r, key: key) {
                            HStack {
                                Text(isTotal ? "Vorschlag" : isKg ? "Vorschlag aus Klausuren" : "Vorschlag Sonstige Mitarbeit").foregroundStyle(.secondary)
                                Spacer()
                                Text(points ? "≈ \(p) P" : "≈ \(Theme.glyph(p))").monospacedDigit().foregroundStyle(Theme.text2)
                            }
                        }
                        if key == "somi", let q = quarterText(r) {
                            LabeledContent("Quartalsnoten", value: q)
                        }
                        // Ein Tipp setzt die Teilnote und schließt das Blatt
                        GradeKeypad(points: points, selected: model.partGrade(r, key: key) ?? "") { v in
                            if model.setPartGrade(person: personId, value: v, key: key) { dismiss() }
                        }
                        .padding(.vertical, 4)
                        if model.partGrade(r, key: key) != nil {
                            Button("Entfernen", role: .destructive) {
                                if model.setPartGrade(person: personId, value: nil, key: key) { dismiss() }
                            }
                        }
                        if let m = model.app.message { Text(m).foregroundStyle(Theme.neg) }
                    } footer: {
                        Text(hint)
                    }
                }
            }
            .navigationTitle(row.map { "\($0.firstName) \($0.lastName) · \(title)" } ?? "")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
    }

    /// Gesetzte Quartalsnoten beim Setzen der Halbjahresnote; das Mittel steckt schon im Vorschlag des Kerns
    private func quarterText(_ r: GradeRowInfo) -> String? {
        let set = ["somi_q1", "somi_q2"].compactMap { k in
            model.partGrade(r, key: k).map { "\(model.partLabel(for: k)): \($0)" }
        }
        return set.isEmpty ? nil : set.joined(separator: " · ")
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
                    Label("Probe: Öffne die gefüllte Datei vor dem Weitergeben in Noten42 und prüfe die Werte. K1 und K2 sind die Punkte der ersten beiden Klausuren, KG setzt du im Notenbuch. Die Kursnote trägst du in Noten42 selbst ein.",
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
                        Noten42Table(rows: r.rows.filter { $0.internalId != nil })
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
                guard case .success(let url) = res else {
                    model.app.message = "Die Datei konnte nicht geöffnet werden."
                    return
                }
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                guard let data = try? Data(contentsOf: url) else {
                    model.app.message = "Die Datei konnte nicht gelesen werden."
                    return
                }
                fileName = url.lastPathComponent
                fileData = data
                result = nil
                discardOutput()
                if let p = model.app.perform({ _ in try previewNoten42(data: data) }) {
                    courses = p.commonCourses
                    course = p.ownCourse ?? p.commonCourses.first ?? ""
                }
            }
        }
        .onDisappear { discardOutput() }
    }

    /// Gefüllte Kopie (Klartext: Namen, Geburtsdaten, Noten) aus dem temporären Ordner entfernen,
    /// sobald sie nicht mehr gebraucht wird – nicht nur die zuletzt erzeugte (Sicherheitsprüfung
    /// 14.12.2026, F-5eda4004cd). Reste nach einem Absturz räumt `Export.purgeTemp` beim Start.
    private func discardOutput() {
        if let output { try? FileManager.default.removeItem(at: output) }
        output = nil
    }

    private func preview() {
        guard let data = fileData else { return }
        discardOutput()
        result = model.app.perform {
            try $0.noten42Export(courseId: model.course.id, half: model.half, data: data, fileCourse: course)
        }
    }

    /// Vorschau als Tabelle: Kopf mit den Spalten der Datei (in der Reihenfolge des ersten
    /// Auftretens), je Person eine Zeile mit den Werten; leere Zelle „–“. Breit → seitlich scrollen.
    private struct Noten42Table: View {
        let rows: [Noten42RowInfo]

        private var keys: [String] {
            var out: [String] = []
            for r in rows { for c in r.cells where !out.contains(c.key) { out.append(c.key) } }
            return out
        }

        var body: some View {
            let keys = keys
            ScrollView(.horizontal) {
                Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
                    GridRow {
                        Text("Name")
                        ForEach(keys, id: \.self) { k in
                            Text(k).gridColumnAlignment(.trailing)
                        }
                    }
                    .font(.caption.weight(.medium))
                    .foregroundStyle(Theme.text3)
                    Divider().gridCellUnsizedAxes(.horizontal)
                    ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                        GridRow {
                            Text("\(row.lastName), \(row.firstName)")
                                .lineLimit(1)
                                .foregroundStyle(row.cells.isEmpty ? Theme.text3 : Color.primary)
                            if row.cells.isEmpty {
                                Text("nichts")
                                    .foregroundStyle(Theme.text3)
                                    .gridCellColumns(max(keys.count, 1))
                            } else {
                                ForEach(keys, id: \.self) { k in
                                    if let v = row.cells.first(where: { $0.key == k })?.value {
                                        Text(v).font(.subheadline.monospacedDigit())
                                    } else {
                                        Text("–").foregroundStyle(Theme.text3)
                                    }
                                }
                            }
                        }
                        .font(.subheadline)
                    }
                }
                .padding(.vertical, 4)
            }
        }
    }

    private func write(_ r: Noten42ExportInfo) {
        let base = (fileName as NSString).deletingPathExtension
        let ext = (fileName as NSString).pathExtension.isEmpty ? "not" : (fileName as NSString).pathExtension
        discardOutput()
        // Eigener Unterordner: beim Start wird er ganz geleert, gleich welche Endung die Datei hat
        guard let url = Export.noten42URL("\(base) (NoKuS).\(ext)") else {
            model.app.message = "Die gefüllte Kopie ließ sich nicht anlegen."
            return
        }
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
