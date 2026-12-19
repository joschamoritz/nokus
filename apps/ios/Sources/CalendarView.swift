import SwiftUI
import UniformTypeIdentifiers

/// Ferien, Feiertage und freie Tage. In der Einrichtung mit „Weiter“, in den Einstellungen ohne.
struct CalendarView: View {
    @Bindable var model: AppModel
    var next: (() -> Void)?

    @State private var entries: [CalendarEntryInfo] = []
    @State private var suggestions: [FreeDayProposal] = []
    @State private var summary: CalendarSummary?
    @State private var importing = false
    @State private var freeDay = Date.now
    @State private var freeLabel = ""
    @State private var pedagogical = true
    @State private var blocking = false
    @State private var rangeStart = Date.now
    @State private var rangeEnd = Date.now
    @State private var rangeLabel = ""
    @State private var rangeIsPublic = false

    /// Schuljahr ohne Bundesland: nichts ist hinterlegt, alles kommt von Hand.
    private var noLand: Bool { LandNames.code(model.schoolYear?.land ?? "NW") == LandNames.none }

    private var holidays: [CalendarEntryInfo] { entries.filter { $0.kind == "holiday" } }
    private var publicHolidays: [CalendarEntryInfo] { entries.filter { $0.kind == "public_holiday" } }
    private var events: [CalendarEntryInfo] { entries.filter { $0.kind == "event" } }
    private var ownDays: [CalendarEntryInfo] {
        entries.filter { $0.kind == "movable_day" || $0.kind == "pedagogical_day" }
    }

    var body: some View {
        Form {
            Section {
                if noLand && holidays.isEmpty {
                    Label("Ohne Bundesland trägst du Ferien und Feiertage selbst ein (unten) oder liest eine .ics-Datei ein.", systemImage: "square.and.pencil")
                    Button("Ferien-Datei (.ics) wählen") { importing = true }
                } else if summary?.holidaysAvailable == false && holidays.isEmpty {
                    Label("Für dieses Schuljahr ist die Ferienordnung noch nicht in NoKuS hinterlegt.", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(Theme.late)
                    Button("Ferien-Datei (.ics) wählen") { importing = true }
                }
                DisclosureGroup("\(holidays.count) Ferienabschnitte") {
                    ForEach(holidays, id: \.id) { row($0) }
                        .onDelete { idx in for i in idx { remove(holidays[i]) } }
                        .deleteDisabled(!noLand)
                }
                DisclosureGroup("\(publicHolidays.count) \(noLand ? "Feiertage" : "gesetzliche Feiertage")") {
                    ForEach(publicHolidays, id: \.id) { row($0) }
                        .onDelete { idx in for i in idx { remove(publicHolidays[i]) } }
                        .deleteDisabled(!noLand)
                }
            } header: {
                Text("Ferien und Feiertage · \(LandNames.name(model.schoolYear?.land ?? "NW", app: model))")
            } footer: {
                Text(noLand
                     ? "Ohne Bundesland ist nichts hinterlegt. An eingetragenen Ferien und Feiertagen entstehen keine Stunden."
                     : "Ferien laut amtlicher Ferienregelung des Landes, Feiertage nach dem Feiertagsgesetz des Landes. Beides ist in NoKuS hinterlegt, es wird nichts aus dem Netz geladen. An diesen Tagen entstehen keine Stunden.")
            }

            Section {
                DatePicker("Von", selection: $rangeStart, displayedComponents: .date)
                DatePicker("Bis", selection: $rangeEnd, in: rangeStart..., displayedComponents: .date)
                TextField(rangeIsPublic ? "Bezeichnung, z. B. Neujahr" : "Bezeichnung, z. B. Herbstferien", text: $rangeLabel)
                Toggle("Feiertag", isOn: $rangeIsPublic)
                Button("Eintragen") { addRange() }
            } header: {
                Text("Ferien und Feiertage von Hand")
            } footer: {
                Text(noLand
                     ? "Eingetragenes steht oben bei Ferien und Feiertagen; zum Löschen dort nach links wischen."
                     : "Für Ferien, die NoKuS nicht kennt. Lädst du die Termine des Landes neu, werden von Hand eingetragene Ferien ersetzt. Zum Löschen nach links wischen.")
            }

            if !suggestions.isEmpty {
                Section {
                    ForEach(suggestions, id: \.day) { s in
                        HStack {
                            VStack(alignment: .leading) {
                                Text(s.label)
                                Text(ISODay.short(s.day)).font(.subheadline).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Button("Übernehmen") { add(day: s.day, label: s.label, pedagogical: false) }
                                .buttonStyle(.bordered)
                                .accessibilityLabel("Übernehmen, \(s.label), \(ISODay.short(s.day))")
                        }
                    }
                    if suggestions.count > 1 {
                        Button("Alle übernehmen") {
                            for s in suggestions { add(day: s.day, label: s.label, pedagogical: false, refresh: false) }
                            refresh()
                        }
                    }
                } header: {
                    Text("Bewegliche Ferientage – Vorschläge")
                } footer: {
                    Text("Diese Tage gelten an fast allen Schulen in NRW. Übernimm nur, was deine Schule beschlossen hat.")
                }
            }

            Section {
                ForEach(ownDays, id: \.id) { row($0) }
                    .onDelete { idx in
                        for i in idx { remove(ownDays[i]) }
                    }
                DatePicker("Tag", selection: $freeDay, displayedComponents: .date)
                TextField(pedagogical ? "Bezeichnung, z. B. Pädagogischer Tag" : "Bezeichnung", text: $freeLabel)
                Toggle("Pädagogischer Tag", isOn: $pedagogical)
                Button("Hinzufügen") {
                    let label = freeLabel.trimmingCharacters(in: .whitespaces)
                    add(day: ISODay.string(freeDay),
                        label: label.isEmpty ? (pedagogical ? "Pädagogischer Tag" : "Beweglicher Ferientag") : label,
                        pedagogical: pedagogical)
                    freeLabel = ""
                }
            } header: {
                Text("Freie Tage der Schule")
            } footer: {
                Text("Pädagogische Tage kannst du jederzeit nachtragen. Vorhandene Stunden an diesem Tag ohne Einträge werden entfernt. Zum Löschen nach links wischen.")
            }

            if next == nil {
                Section {
                    ForEach(events, id: \.id) { row($0) }
                        .onDelete { idx in for i in idx { remove(events[i]) } }
                    Button("Zeitraum sperren …") { blocking = true }
                } header: {
                    Text("Fahrten, Praktika, Exkursionen")
                } footer: {
                    Text("Für ausgewählte Lerngruppen entfallen die Stunden in diesem Zeitraum. Zum Aufheben nach links wischen.")
                }
            }

            if let next {
                Section { Button("Weiter", action: next).bold() }
            }
        }
        .toolbar {
            if let next {
                ToolbarItem(placement: .primaryAction) {
                    Button("Weiter", action: next).bold()
                }
            }
        }
        .onAppear(perform: initialLoad)
        .sheet(isPresented: $blocking) { CourseEventSheet(app: model) { refresh() } }
        .fileImporter(isPresented: $importing, allowedContentTypes: [UTType(filenameExtension: "ics") ?? .data]) { result in
            guard let y = model.schoolYear, case .success(let url) = result else { return }
            model.perform { store in
                try store.importHolidays(schoolYearId: y.id, icsText: try readPickedText(url))
            }
            refresh()
        }
    }

    private func row(_ e: CalendarEntryInfo) -> some View {
        LabeledContent(e.label, value: e.start == e.end
            ? ISODay.short(e.start)
            : "\(ISODay.short(e.start)) – \(ISODay.short(e.end))")
    }

    /// Beim ersten Öffnen Ferien und Feiertage automatisch laden.
    private func initialLoad() {
        guard let y = model.schoolYear else { return }
        refresh()
        if publicHolidays.isEmpty {
            summary = model.perform { try $0.loadOfficialCalendar(schoolYearId: y.id) }
            refresh()
        }
    }

    private func refresh() {
        guard let y = model.schoolYear else { return }
        entries = model.perform { try $0.calendarEntries(schoolYearId: y.id) } ?? []
        suggestions = model.perform { try $0.movableDaySuggestions(schoolYearId: y.id) } ?? []
        if summary == nil, !entries.isEmpty {
            summary = CalendarSummary(holidays: UInt32(holidays.count), publicHolidays: UInt32(publicHolidays.count),
                                      holidaysAvailable: !holidays.isEmpty,
                                      landName: LandNames.name(y.land, app: model))
        }
    }

    private func add(day: String, label: String, pedagogical: Bool, refresh again: Bool = true) {
        guard let y = model.schoolYear else { return }
        model.perform { try $0.addFreeDay(schoolYearId: y.id, day: day, label: label, pedagogical: pedagogical) }
        if again { refresh() }
    }

    private func addRange() {
        guard let y = model.schoolYear else { return }
        let end = rangeEnd < rangeStart ? rangeStart : rangeEnd
        model.perform {
            try $0.addHolidayRange(schoolYearId: y.id, start: ISODay.string(rangeStart), end: ISODay.string(end),
                                   label: rangeLabel, publicHoliday: rangeIsPublic)
        }
        rangeLabel = ""
        refresh()
    }

    private func remove(_ e: CalendarEntryInfo) {
        guard let y = model.schoolYear else { return }
        model.perform { try $0.removeCalendarEntry(schoolYearId: y.id, entryId: e.id) }
        refresh()
    }
}
