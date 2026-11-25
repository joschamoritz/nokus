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
                case .holidays: HolidaysStep(model: model) { step = .timetable }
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
                    TextField("Bezeichnung", text: $label)
                    DatePicker("Erster Schultag", selection: $start, displayedComponents: .date)
                    DatePicker("Letzter Schultag", selection: $end, displayedComponents: .date)
                } footer: {
                    Text("Bundesland: Nordrhein-Westfalen. Die Regeln in NoKuS gelten für NRW.")
                }
                Section {
                    DatePicker("Beginn 2. Halbjahr", selection: $secondHalf, displayedComponents: .date)
                } footer: {
                    Text("Die Halbjahresgrenze legst du jedes Schuljahr neu fest. Sie bestimmt, welche Leistungen in welches Halbjahr zählen.")
                }
                Section {
                    Button("Schuljahr anlegen") {
                        let ok = model.perform {
                            try $0.createSchoolYear(
                                label: label, start: ISODay.string(start), end: ISODay.string(end),
                                secondHalfStart: ISODay.string(secondHalf), land: "NRW")
                        }
                        if ok != nil {
                            model.reload()
                            next()
                        }
                    }
                    .bold()
                }
            }
        }
    }
}

// MARK: - Schritt 2: Ferien

private struct HolidaysStep: View {
    @Bindable var model: AppModel
    let next: () -> Void

    @State private var importing = false
    @State private var imported: UInt32?
    @State private var freeDay = ISODay.date("2027-02-08") ?? .now
    @State private var freeLabel = "Rosenmontag"
    @State private var pedagogical = false
    @State private var addedDays: [String] = []

    var body: some View {
        Form {
            Section {
                Button("Ferien-Datei (.ics) wählen") { importing = true }
                if let n = imported {
                    Label("\(n) Ferienabschnitte übernommen", systemImage: "checkmark.circle")
                }
            } header: {
                Text("Ferien NRW")
            } footer: {
                Text("Die Ferien gibt es als ics-Datei beim Schulministerium NRW. Lade sie in die Dateien-App und wähle sie hier aus.")
            }
            Section {
                DatePicker("Tag", selection: $freeDay, displayedComponents: .date)
                TextField("Bezeichnung", text: $freeLabel)
                Toggle("Pädagogischer Tag", isOn: $pedagogical)
                Button("Hinzufügen") {
                    guard let y = model.schoolYear else { return }
                    let day = ISODay.string(freeDay)
                    if model.perform({ try $0.addFreeDay(schoolYearId: y.id, day: day, label: freeLabel, pedagogical: pedagogical) }) != nil {
                        addedDays.append("\(ISODay.short(day)) – \(freeLabel)")
                    }
                }
                ForEach(addedDays, id: \.self) { Text($0) }
            } header: {
                Text("Bewegliche Ferientage und pädagogische Tage")
            } footer: {
                Text("Diese Tage legt deine Schule selbst fest. An ihnen entstehen keine Stunden.")
            }
            Section {
                Button("Weiter", action: next).bold()
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [UTType(filenameExtension: "ics") ?? .data]) { result in
            guard let y = model.schoolYear, case .success(let url) = result else { return }
            imported = model.perform { store in
                try store.importHolidays(schoolYearId: y.id, icsText: try readPickedText(url))
            }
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
                ForEach(model.courses, id: \.id) { course in
                    Button {
                        selected = course
                    } label: {
                        LabeledContent(course.label, value: "\(model.members(of: course).count) Personen")
                    }
                }
            } footer: {
                Text("Füge je Lerngruppe die Namensliste ein (z. B. aus WebUntis oder Excel). Der Import aus Noten42 folgt.")
            }
            Section {
                Button("Einrichtung abschließen", action: done).bold()
            }
        }
        .sheet(item: $selected) { course in
            NamesImportView(model: model, course: course)
        }
    }
}

extension CourseInfo: Identifiable {}
