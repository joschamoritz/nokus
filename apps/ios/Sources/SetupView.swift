import SwiftUI
import UniformTypeIdentifiers

/// Geführte Einrichtung (UX-Konzept, Abschnitt 8): Schuljahr → Ferien → Stundenplan → Namen.
struct SetupView: View {
    @Bindable var model: AppModel

    enum Step: Int, CaseIterable {
        case schoolYear, holidays, timetable, names
        var title: String {
            switch self {
            case .schoolYear: "Schuljahr"
            case .holidays: "Ferien"
            case .timetable: "Stundenplan"
            case .names: "Schülerlisten"
            }
        }
    }

    @State private var step: Step = .schoolYear

    var body: some View {
        NavigationStack {
            Group {
                switch step {
                case .schoolYear: SchoolYearStep(model: model) { step = .holidays }
                case .holidays: CalendarView(model: model) { step = .timetable }
                case .timetable:
                    TimetableImportView(model: model, next: { step = .names },
                                        later: { model.finishSetup() })
                case .names: NamesStep(model: model) { model.finishSetup() }
                }
            }
            .navigationTitle("Einrichtung · \(step.title)")
            // Kleiner Titel in der Leiste: Die große Überschrift lag sonst unter der Schrittanzeige
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    if step != .schoolYear {
                        Button("Zurück") { step = Step(rawValue: step.rawValue - 1) ?? .schoolYear }
                    }
                }
            }
            // Schrittanzeige unter der Titelzeile: In der Toolbar wurde sie auf dem iPhone abgeschnitten
            .safeAreaInset(edge: .top, spacing: 0) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Schritt \(step.rawValue + 1) von \(Step.allCases.count)")
                        .font(.footnote.weight(.medium).monospacedDigit())
                        .foregroundStyle(Theme.text2)
                    ProgressView(value: Double(step.rawValue + 1), total: Double(Step.allCases.count))
                        .tint(Theme.accent)
                }
                .padding(.horizontal, 20).padding(.vertical, 8)
                .background(.bar)
                .accessibilityElement(children: .combine)
            }
            .safeAreaInset(edge: .bottom) {
                if let m = model.message {
                    Text(m)
                        .font(.callout)
                        .foregroundStyle(Theme.neg)
                        .padding()
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(.bar)
                }
            }
        }
        .tint(Theme.accent)
        // Fehlermeldung unten auch ansagen
        .onChange(of: model.message) {
            if let m = model.message { AccessibilityNotification.Announcement(m).post() }
        }
        .onAppear {
            if model.schoolYear != nil { step = .timetable }
        }
    }
}

// MARK: - Schritt 1: Schuljahr

private struct SchoolYearStep: View {
    @Bindable var model: AppModel
    let next: () -> Void

    // Vorbelegung aus dem heutigen Datum und den Sommerferien des gewählten Landes (siehe `suggest`)
    @State private var label = ""
    @State private var options: [SchoolYearOption] = []
    @State private var start = Date.now
    @State private var end = Date.now
    @State private var secondHalf = Date.now
    /// Bewusst ohne Vorauswahl: Das Land bestimmt Ferien, Feiertage, Fristen und Gewichtungen
    @State private var land = ""
    @State private var joining = false

    var body: some View {
        Form {
            if let y = model.schoolYear {
                Section {
                    LabeledContent("Schuljahr", value: y.label)
                    LabeledContent("Bundesland", value: LandNames.name(y.land, app: model))
                    LabeledContent("Zeitraum", value: "\(ISODay.short(y.start)) – \(ISODay.short(y.end))")
                    Button("Weiter", action: next)
                }
                // Auch wenn hier schon ein Schuljahr angelegt ist (Einrichtung abgebrochen): Ein
                // gleich benanntes Schuljahr fließt beim Abgleich zusammen, ein anders benanntes
                // meldet „Getrennt eingerichtet“ (Entscheidung 10.12.2026)
                joinSection
            } else {
                // Begrüßung, nur in Schritt 1
                Section {
                    HStack(spacing: 14) {
                        NoKuSMark().frame(width: 44).foregroundStyle(Theme.accent)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Willkommen bei NoKuS").font(.title3.weight(.semibold))
                            Text("In vier Schritten zu deinem Schuljahr.")
                                .font(.subheadline).foregroundStyle(Theme.text2)
                        }
                    }
                    .accessibilityElement(children: .combine)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 4, leading: 4, bottom: 4, trailing: 4))
                }
                // Gleich unter der Begrüßung, ohne Scrollen sichtbar (auch für die App-Prüfung,
                // Prüfung 19.12.2026, S1); vorher stand es unter „Schuljahr anlegen“
                Section {
                    Button {
                        Task { await model.startDemo() }
                    } label: {
                        Label("Beispiel ansehen", systemImage: "sparkles")
                    }
                } header: {
                    Text("Erst ausprobieren?")
                } footer: {
                    Text("Ein erfundenes Schuljahr mit fünf Lerngruppen, Stundenplan, Eindrücken, Fehlzeiten und Noten – passend zum heutigen Datum. Deine eigenen Daten richtest du danach ein; das Beispiel bleibt davon getrennt.")
                }
                joinSection
                Section {
                    LandPicker(laender: model.laender, selection: $land, placeholder: true)
                } header: {
                    Text("Bundesland")
                } footer: {
                    if let l = model.laender.first(where: { $0.code == land }) {
                        Text(LandNames.note(l))
                    } else {
                        Text("Das Land bestimmt Ferien, Feiertage, Fristen und Rechtsgrundlagen. Du kannst es später unter „Schuljahr einrichten“ ändern.")
                    }
                }
                Section {
                    SchoolYearPicker(options: options, label: $label)
                    DatePicker("Erster Schultag", selection: $start, displayedComponents: .date)
                    DatePicker("Letzter Schultag", selection: $end, displayedComponents: .date)
                } header: {
                    Text("Schuljahr")
                } footer: {
                    if !land.isEmpty { Text(SchoolYearPicker.note(options, label)) }
                }
                Section {
                    DatePicker("Beginn 2. Halbjahr", selection: $secondHalf, displayedComponents: .date)
                } footer: {
                    Text("Die Halbjahresgrenze legst du jedes Schuljahr neu fest. Sie bestimmt, welche Leistungen in welches Halbjahr zählen.")
                }
                Section {
                    Button("Schuljahr anlegen", action: create).bold()
                        .disabled(land.isEmpty)
                }
            }
        }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                if model.schoolYear != nil {
                    Button("Weiter", action: next).bold()
                } else {
                    Button("Anlegen", action: create).bold().disabled(land.isEmpty)
                }
            }
        }
        .sheet(isPresented: $joining, onDismiss: { if model.schoolYear == nil { model.joiningDevice = false } }) {
            NavigationStack {
                SyncSettingsView(model: model)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Schließen") { joining = false }
                        }
                    }
            }
        }
        // Schultage passend zum Land: Tag nach den Sommerferien bis Tag davor
        .onChange(of: land) { suggest() }
        .onChange(of: label) { applyOption() }
        // Nach „Daten vom anderen Gerät übernehmen“ gleich das Koppeln öffnen
        .onAppear {
            if label.isEmpty { suggest() }
            guard model.startJoining else { return }
            model.startJoining = false
            joining = true
        }
        // Sind die Daten des anderen Geräts angekommen, ist die Einrichtung erledigt
        .onChange(of: model.syncGeneration) {
            guard model.joiningDevice, model.schoolYear != nil else { return }
            joining = false
            model.joiningDevice = false
            model.finishSetup()
        }
    }

    /// „NoKuS schon auf einem anderen Gerät?“ – Koppeln statt neu einrichten. Ohne Koppeln geht
    /// es nicht: Der Schlüssel für die Ende-zu-Ende-Verschlüsselung entsteht beim QR-Code;
    /// iCloud trägt danach nur die verschlüsselten Pakete.
    private var joinSection: some View {
        Section {
            Button {
                model.joiningDevice = true
                joining = true
            } label: {
                Label("Daten von iPad, iPhone oder PC übernehmen", systemImage: "arrow.triangle.2.circlepath")
            }
            .bold()
        } header: {
            Text("NoKuS schon auf einem anderen Gerät?")
        } footer: {
            Text("Dann richtest du hier nichts neu ein: Koppel dieses \(Device.name) einmal per QR-Code mit dem anderen Gerät\(CloudKitSync.available ? " und schalte auf beiden „iCloud zwischen iPad und iPhone“ ein" : ""). Schuljahr, Stundenplan, Lerngruppen und Einträge kommen beim ersten Abgleich herüber.")
        }
    }

    /// Laufendes (ab Juli kommendes) und die nächsten Schuljahre; Schultage aus den Ferien des
    /// Landes, sonst 1.8.–31.7. Eine schon getroffene Wahl bleibt beim Wechsel des Landes.
    private func suggest() {
        let code = land.isEmpty ? "XX" : land
        guard let list = model.perform({ try $0.schoolYearOptions(land: code, today: ISODay.string(.now)) })
        else { return }
        options = list
        if !list.contains(where: { $0.label == label }) { label = list.first?.label ?? "" }
        applyOption()
    }

    private func applyOption() {
        guard let s = options.first(where: { $0.label == label }) else { return }
        start = ISODay.date(s.start) ?? start
        end = ISODay.date(s.end) ?? end
        secondHalf = ISODay.date(s.secondHalfStart) ?? secondHalf
    }

    private func create() {
        guard !land.isEmpty else { return }
        let ok = model.perform {
            try $0.createSchoolYear(
                label: label, start: ISODay.string(start), end: ISODay.string(end),
                secondHalfStart: ISODay.string(secondHalf), land: land)
        }
        if ok != nil {
            model.reload()
            next()
        }
    }
}

// MARK: - Schritt 4: Namen je Lerngruppe

private struct NamesStep: View {
    @Bindable var model: AppModel
    let done: () -> Void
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
                Text("Füge je Lerngruppe die Namensliste ein (z. B. aus WebUntis oder Excel) oder lies sie aus einer Noten42-Datei.")
            }
            Section {
                Button("Einrichtung abschließen", action: done).bold()
            }
        }
        .sheet(item: $selected) { course in
            NamesImportView(model: model, course: course)
        }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button("Abschließen", action: done).bold()
            }
        }
    }
}

extension CourseInfo: Identifiable {}
