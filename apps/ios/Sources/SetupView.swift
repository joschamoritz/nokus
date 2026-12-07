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
                case .timetable: TimetableImportView(model: model) { step = .names }
                case .names: NamesStep(model: model) { model.finishSetup() }
                }
            }
            .navigationTitle("Einrichtung · \(step.title)")
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    if step != .schoolYear {
                        Button("Zurück") { step = Step(rawValue: step.rawValue - 1) ?? .schoolYear }
                    }
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Text("\(step.rawValue + 1) von \(Step.allCases.count)")
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                }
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
        .onAppear {
            if model.schoolYear != nil { step = .timetable }
        }
    }
}

// MARK: - Schritt 1: Schuljahr

private struct SchoolYearStep: View {
    @Bindable var model: AppModel
    let next: () -> Void

    @State private var label = "2026/27"
    @State private var start = ISODay.date("2026-09-02") ?? .now
    @State private var end = ISODay.date("2027-07-16") ?? .now
    @State private var secondHalf = ISODay.date("2027-02-01") ?? .now
    @State private var land = "NW"

    var body: some View {
        Form {
            if let y = model.schoolYear {
                Section {
                    LabeledContent("Schuljahr", value: y.label)
                    LabeledContent("Zeitraum", value: "\(ISODay.short(y.start)) – \(ISODay.short(y.end))")
                    Button("Weiter", action: next)
                }
            } else {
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
                Section {
                    LandPicker(laender: model.laender, selection: $land)
                    TextField("Bezeichnung", text: $label)
                    DatePicker("Erster Schultag", selection: $start, displayedComponents: .date)
                    DatePicker("Letzter Schultag", selection: $end, displayedComponents: .date)
                } footer: {
                    if let l = model.laender.first(where: { $0.code == land }) {
                        Text(LandNames.note(l))
                    }
                }
                Section {
                    DatePicker("Beginn 2. Halbjahr", selection: $secondHalf, displayedComponents: .date)
                } footer: {
                    Text("Die Halbjahresgrenze legst du jedes Schuljahr neu fest. Sie bestimmt, welche Leistungen in welches Halbjahr zählen.")
                }
                Section {
                    Button("Schuljahr anlegen", action: create).bold()
                }
            }
        }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                if model.schoolYear != nil {
                    Button("Weiter", action: next).bold()
                } else {
                    Button("Anlegen", action: create).bold()
                }
            }
        }
    }

    private func create() {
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
