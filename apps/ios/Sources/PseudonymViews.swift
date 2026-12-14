import SwiftUI

// Dauerkürzel für Korrekturen (Modul „Pseudonyme für Korrekturen“, 20 Konzept/Datenmodell.md 3a):
// Standard aus, Einschalten erst nach der Erklärung. Am iPad: Liste ansehen, Kürzel vergeben,
// Präfix ändern, Kürzel im Personenprofil. Vorhandene Liste übernehmen und Drucken am PC.

enum PseudonymText {
    static let parts: [(String, String)] = [
        ("Wofür ist diese Liste?", "Du kannst Arbeiten unter einem Kürzel statt unter dem Namen bearbeiten – etwa Scans, Transkripte oder Korrekturhilfen, die nicht in NoKuS liegen. Die Liste in NoKuS ordnet jedem Kürzel den Namen zu. Sie ist der Schlüssel zu deinen Pseudonymen."),
        ("Was das bedeutet:", "Pseudonymisierte Daten bleiben personenbezogen (Art. 4 Nr. 5 DSGVO), solange es diese Liste gibt. Sie schützen aber, wenn ein Scan oder ein Dokument in falsche Hände gerät."),
        ("Regeln:", "Die Liste bleibt nur in NoKuS (verschlüsselt). Lege keine Kopie in Cloud-Ordnern ab. Ein Kürzel wird nie neu vergeben. Mit der Löschfrist der Person verschwindet auch ihr Kürzel – lösche dann auch die Dateien, die du unter dem Kürzel angelegt hast."),
        ("Grundlage:", "Leistungsbewertung nach Anlage 3 Nr. 10 VO-DV I. Für die Nutzung privater Geräte brauchst du die Genehmigung deiner Schulleitung."),
    ]
}

/// Schalter für die Einstellungen; Einschalten zeigt zuerst die Erklärung.
struct PseudonymToggle: View {
    let model: AppModel
    @State private var explaining = false

    var body: some View {
        Toggle("Pseudonyme für Korrekturen", isOn: Binding(
            get: { model.pseudonymsOn },
            set: { on in
                if on { explaining = true } else { model.setPseudonyms(false) }
            }))
            .onAppear { model.refreshOpen() }
            .sheet(isPresented: $explaining) {
                NavigationStack {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 14) {
                            ForEach(PseudonymText.parts, id: \.0) { h, t in
                                (Text(h).bold() + Text(" ") + Text(t)).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .padding()
                    }
                    .navigationTitle("Pseudonyme für Korrekturen")
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { explaining = false } }
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Einschalten") {
                                model.setPseudonyms(true)
                                explaining = false
                            }
                        }
                    }
                }
                .presentationDetents([.medium, .large])
            }
    }
}

/// Kürzelliste einer Lerngruppe (aus dem Kursmenü).
struct CourseCodesSheet: View {
    let app: AppModel
    let course: CourseInfo
    @State private var list: CodeListInfo?
    @State private var prefix = ""
    /// App-weiter Bildschirmwächter (M3)
    private var monitor: PrivacyMonitor { app.privacy }
    @Environment(\.dismiss) private var dismiss

    private var missing: Int { list?.entries.filter { $0.code.isEmpty }.count ?? 0 }

    var body: some View {
        NavigationStack {
            Group {
                if app.privacyManual || monitor.screenShared {
                    ContentUnavailableView("Sichtschutz an", systemImage: "eye.slash",
                                           description: Text("Die Kürzelliste ist verborgen."))
                } else if let l = list {
                    content(l)
                } else {
                    ProgressView()
                }
            }
            .navigationTitle("Dauerkürzel · \(course.label)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } }
                if missing > 0 {
                    ToolbarItem(placement: .primaryAction) {
                        Button("Vergeben (\(missing))") {
                            app.perform { try $0.assignCodes(courseId: course.id, today: ISODay.string(.now)) }
                            load()
                        }
                    }
                }
            }
            .onAppear(perform: load)
        }
    }

    private func load() {
        list = app.perform { try $0.courseCodes(courseId: course.id, today: ISODay.string(.now)) }
        prefix = list?.prefix ?? ""
    }

    private func savePrefix() {
        let p = prefix.trimmingCharacters(in: .whitespaces)
        guard p != list?.prefix else { return }
        if app.perform({ (s: NokusStore) throws -> Void in try s.setCodePrefix(courseId: course.id, prefix: p) }) != nil {
            load()
        } else {
            prefix = list?.prefix ?? ""
        }
    }

    @ViewBuilder
    private func content(_ l: CodeListInfo) -> some View {
        List {
            Section {
                LabeledContent("Präfix") {
                    TextField("z. B. 9b", text: $prefix)
                        .multilineTextAlignment(.trailing)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .onSubmit(savePrefix)
                }
            } footer: {
                Text("Das Präfix bildet die Langform (\(l.prefix)_K07) und bleibt beim Schuljahreswechsel, z. B. „9b“ auch in der 10.")
            }
            Section {
                if l.entries.isEmpty { Text("Keine Personen.").foregroundStyle(.secondary) }
                ForEach(l.entries, id: \.membershipId) { e in
                    HStack {
                        VStack(alignment: .leading) {
                            Text("\(e.lastName), \(e.firstName)")
                            if !e.active {
                                Text("nicht mehr in der Gruppe").font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        Spacer()
                        Text(e.long.isEmpty ? "–" : e.long).font(.body.monospaced().bold())
                    }
                }
            } footer: {
                if missing > 0 {
                    Text("\(missing) ohne Kürzel. „Vergeben“ gibt ihnen alphabetisch nach Nachname die nächsten freien Nummern. Eine vorhandene Liste übernimmst du am PC.")
                } else {
                    Text("Höchste vergebene Nummer: K\(String(format: "%02d", Int(l.high))). Kürzel werden nie neu vergeben. Drucken und eine vorhandene Liste übernehmen geht am PC.")
                }
            }
        }
    }
}
