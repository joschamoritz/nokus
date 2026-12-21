import SwiftUI

// Schuljahreswechsel: Umschalter in der Seitenleiste und geführter Ablauf „Neues Schuljahr“.
// Alte Schuljahre bleiben bis zu ihrer Löschfrist vollständig erhalten und lassen sich öffnen.

/// Kopf des Abschnitts „Kurse“: zeigt das geöffnete Schuljahr, tippen öffnet die Auswahl.
struct SchoolYearMenu: View {
    @Bindable var model: AppModel
    let onNew: () -> Void

    var body: some View {
        Menu {
            Section("Schuljahr") {
                ForEach(model.schoolYears.reversed(), id: \.id) { y in
                    Button {
                        model.selectSchoolYear(y.id)
                    } label: {
                        if y.id == model.schoolYear?.id {
                            Label(title(y), systemImage: "checkmark")
                        } else {
                            Text(title(y))
                        }
                    }
                }
            }
            if !model.isDemo {
                Button(action: onNew) {
                    Label("Neues Schuljahr …", systemImage: "plus")
                }
            }
        } label: {
            HStack(spacing: 4) {
                Text("Kurse · \(model.schoolYear?.label ?? "")")
                Image(systemName: "chevron.down")
                    .font(.caption2.weight(.semibold))
            }
            .foregroundStyle(model.viewingOtherYear ? Theme.accent : Theme.text2)
        }
        .accessibilityLabel("Schuljahr \(model.schoolYear?.label ?? ""), wechseln")
        .accessibilityIdentifier("sidebar.schoolYear")
    }

    private func title(_ y: SchoolYearInfo) -> String {
        if y.id == model.runningSchoolYearId { return "\(y.label) · laufend" }
        return model.isPast(y) ? "\(y.label) · abgeschlossen" : "\(y.label) · kommend"
    }
}

/// Auswahl des Schuljahres beim Einrichten (Kern: `schoolYearOptions`) statt freier Eingabe.
struct SchoolYearPicker: View {
    let options: [SchoolYearOption]
    @Binding var label: String

    var body: some View {
        Picker("Schuljahr", selection: $label) {
            ForEach(options, id: \.label) { Text($0.label).tag($0.label) }
        }
    }

    static func note(_ options: [SchoolYearOption], _ label: String) -> String {
        options.first { $0.label == label }?.holidaysKnown == true
            ? "Erster und letzter Schultag kommen aus dem Ferienplan des Landes. Ferien und Feiertage trägt NoKuS im nächsten Schritt ein."
            : "Für dieses Schuljahr sind keine Ferien hinterlegt. Prüf den ersten und letzten Schultag; die Ferien trägst du im nächsten Schritt ein."
    }
}

/// Geführter Schuljahreswechsel: Schuljahr anlegen → Ferien → Lerngruppen fortführen →
/// Stundenplan → Überblick. Das alte Schuljahr bleibt unverändert.
struct NewSchoolYearView: View {
    @Bindable var model: AppModel
    @Environment(\.dismiss) private var dismiss

    enum Step: Int, CaseIterable {
        case year, holidays, courses, timetable, done
        var title: String {
            switch self {
            case .year: "Schuljahr"
            case .holidays: "Ferien"
            case .courses: "Lerngruppen"
            case .timetable: "Stundenplan"
            case .done: "Fertig"
            }
        }
    }

    @State private var step: Step = .year
    @State private var previous: SchoolYearInfo?
    @State private var label = ""
    @State private var options: [SchoolYearOption] = []
    @State private var start = Date.now
    @State private var end = Date.now
    @State private var secondHalf = Date.now
    @State private var land = ""
    /// Moment „Schuljahr … eingerichtet“ schon gezeigt
    @State private var celebrated = false

    var body: some View {
        NavigationStack {
            Group {
                switch step {
                case .year: yearForm
                case .holidays: CalendarView(model: model) { step = .courses }
                case .courses: coursesStep
                case .timetable:
                    TimetableImportView(model: model, next: { step = .done }, later: { step = .done })
                case .done: doneStep
                }
            }
            .navigationTitle("Neues Schuljahr · \(step.title)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    // Vor dem Anlegen ändert „Abbrechen“ nichts; danach ist das Jahr schon da
                    Button(step == .year ? "Abbrechen" : "Schließen") { dismiss() }
                }
            }
            .safeAreaInset(edge: .top, spacing: 0) {
                let count = Step.allCases.count - 1
                VStack(alignment: .leading, spacing: 6) {
                    Text(step == .done ? "Fertig" : "Schritt \(step.rawValue + 1) von \(count)")
                        .font(.footnote.weight(.medium).monospacedDigit())
                        .foregroundStyle(Theme.text2)
                    ProgressView(value: Double(min(step.rawValue + 1, count)), total: Double(count))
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
        // Einmal je Schuljahreswechsel: derselbe Moment wie nach der Ersteinrichtung (DESIGN.md, Bewegung)
        .overlay {
            if step == .done && !celebrated {
                SetupFinishedMoment(title: "Schuljahr \(model.schoolYear?.label ?? label) eingerichtet") {
                    withAnimation(.easeOut(duration: 0.3)) { celebrated = true }
                }
                .transition(.opacity)
            }
        }
        .interactiveDismissDisabled(step != .year && step != .done)
        .onAppear(perform: suggest)
        // Nur vor dem Anlegen; danach gehören die Tage dem angelegten Schuljahr
        .onChange(of: land) { if step == .year { loadOptions() } }
        .onChange(of: label) { if step == .year { applyOption() } }
    }

    // MARK: Schritt 1

    private var overlaps: Bool {
        guard let p = previous, let e = ISODay.date(p.end) else { return false }
        return Calendar.current.startOfDay(for: start) <= e
    }

    private var yearForm: some View {
        Form {
            Section {
                Text("Das alte Schuljahr \(previous?.label ?? "") bleibt mit allen Einträgen erhalten und lässt sich jederzeit über „Kurse · Schuljahr“ in der Seitenleiste öffnen, bis seine Löschfrist erreicht ist.")
                    .font(.subheadline)
                    .foregroundStyle(Theme.text2)
            }
            Section {
                LandPicker(laender: model.laender, selection: $land)
            } header: {
                Text("Bundesland")
            }
            Section {
                SchoolYearPicker(options: options, label: $label)
                DatePicker("Erster Schultag", selection: $start, displayedComponents: .date)
                DatePicker("Letzter Schultag", selection: $end, displayedComponents: .date)
                DatePicker("Beginn 2. Halbjahr", selection: $secondHalf, displayedComponents: .date)
            } header: {
                Text("Schuljahr")
            } footer: {
                if overlaps {
                    Text("Das neue Schuljahr muss nach dem letzten Tag von \(previous?.label ?? "") beginnen.")
                        .foregroundStyle(Theme.neg)
                } else {
                    Text(SchoolYearPicker.note(options, label) + " Die Halbjahresgrenze legst du jedes Jahr neu fest.")
                }
            }
            Section {
                Button("Schuljahr anlegen", action: create).bold()
                    .disabled(land.isEmpty || label.trimmingCharacters(in: .whitespaces).isEmpty || overlaps)
            }
        }
    }

    private func suggest() {
        guard previous == nil, let p = model.schoolYears.last else { return }
        previous = p
        land = p.land
        loadOptions()
    }

    /// Die nächsten Schuljahre nach dem letzten vorhandenen
    private func loadOptions() {
        guard let list = model.perform({ try $0.schoolYearOptions(land: land, today: ISODay.string(.now)) })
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
        guard !overlaps else { return }
        let made = model.perform {
            try $0.createSchoolYear(
                label: label.trimmingCharacters(in: .whitespaces), start: ISODay.string(start),
                end: ISODay.string(end), secondHalfStart: ISODay.string(secondHalf), land: land)
        }
        guard let made else { return }
        // Die folgenden Schritte arbeiten im neuen Jahr
        model.selectSchoolYear(made.id)
        step = .holidays
    }

    // MARK: Schritt 3 und Abschluss

    private var coursesStep: some View {
        Form {
            ContinuationSection(model: model)
            Section {
                Button("Weiter") { step = .timetable }.bold()
            } footer: {
                Text("Fortführen ist freiwillig. Lerngruppen, die neu beginnen, entstehen im nächsten Schritt aus dem Stundenplan.")
            }
        }
    }

    private var doneStep: some View {
        Form {
            Section {
                ForEach(model.sortedCourses, id: \.id) { c in
                    LabeledContent(c.label, value: "\(model.members(of: c).count) Personen")
                }
            } header: {
                Text("Lerngruppen in \(model.schoolYear?.label ?? "")")
            } footer: {
                Text("Namen für neue Lerngruppen ergänzt du unter Einstellungen › Lerngruppen und Namen. Fällige Löschfristen des alten Schuljahres zeigt Einstellungen › Löschfristen.")
            }
            Section {
                Button("Fertig") { dismiss() }.bold()
            }
        }
    }
}
