import SwiftUI

/// Einstellungen: jeder Bereich der Einrichtung einzeln erreichbar, ohne den Assistenten.
struct SettingsView: View {
    @Bindable var model: AppModel
    @State private var confirmDelete = false
    @State private var deleteWord = ""

    var body: some View {
        Form {
            Section("Schuljahr") {
                if let y = model.schoolYear {
                    LabeledContent("Schuljahr", value: y.label)
                    LabeledContent("Zeitraum", value: "\(ISODay.short(y.start)) – \(ISODay.short(y.end))")
                }
                NavigationLink("Ferien und freie Tage") {
                    CalendarView(model: model)
                        .navigationTitle("Ferien und freie Tage")
                }
                NavigationLink("Stundenplan") {
                    TimetableSettingsView(model: model)
                }
                NavigationLink("Lerngruppen und Namenslisten") {
                    CoursesSettingsView(model: model)
                }
            }
            Section("Datenbank") {
                LabeledContent("Kern", value: model.coreVersion)
                if let s = model.status {
                    LabeledContent("Verschlüsselung", value: "SQLCipher \(s.cipherVersion)")
                    LabeledContent("Schema-Version", value: "\(s.schemaVersion)")
                    LabeledContent("Änderungen im Protokoll", value: "\(s.opCount)")
                }
            }
            Section {
                Button("Alles löschen …", role: .destructive) {
                    deleteWord = ""
                    confirmDelete = true
                }
            } footer: {
                Text("Löscht Schuljahr, Stundenplan, Lerngruppen, Namen und alle Einträge auf diesem iPad und den Schlüssel dazu. Das lässt sich nicht rückgängig machen. Danach startet die Einrichtung neu.")
            }
            Section {
                Text("Die Regeln in NoKuS gelten für Schulen in Nordrhein-Westfalen.")
                    .foregroundStyle(.secondary)
            }
        }
        .navigationTitle("Einstellungen")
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
            Text("Alle Daten auf diesem iPad werden entfernt. Tippe zur Bestätigung LÖSCHEN ein.")
        }
    }
}

/// Aktueller Stundenplan im Raster, frühere Pläne und Neueinlesen ab einem Datum.
struct TimetableSettingsView: View {
    @Bindable var model: AppModel
    @State private var plans: [TimetableInfo] = []
    @State private var importing = false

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
                Button("Neuen Plan einlesen …") { importing = true }.bold()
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
        .sheet(isPresented: $importing, onDismiss: refresh) {
            NavigationStack {
                TimetableImportView(model: model, next: { importing = false }, nextTitle: "Fertig")
                    .navigationTitle("Neuen Plan einlesen")
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) { Button("Schließen") { importing = false } }
                    }
            }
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
                Text("Neue Lerngruppen entstehen beim Einlesen des Stundenplans.")
            }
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
            } header: {
                Text("Fächerfarben")
            } footer: {
                Text("Die Farbe erscheint in der Kursliste, unter „Heute“ und im Wochenraster. Das Fach ergibt sich aus dem Namen der Lerngruppe („9b Deutsch“ → Deutsch).")
            }
        }
        .navigationTitle("Lerngruppen")
        .sheet(item: $selected) { course in
            NamesImportView(model: model, course: course)
        }
    }
}
