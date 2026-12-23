import SwiftUI

/// Hauptansicht nach der Einrichtung: Seitenleiste mit Heute und Kursen (UX-Konzept, Abschnitt 2).
/// Eine Stunde antippen öffnet die Stundenansicht; das Notenbuch folgt mit M3.
struct MainView: View {
    @Bindable var model: AppModel

    enum Item: Hashable {
        case today
        case course(String)
        case open
        case settings
        case courseBook(String)
        case shortcutWeek
        case shortcutLesson
    }

    @State private var selection: Item? = .today
    @State private var editingShortcuts = false
    @State private var newYear = false
    /// Neu zeichnen, wenn sich die Schnellzugriffe ändern
    @AppStorage(Shortcut.key) private var shortcutsRaw = ""
    @State private var day = Date.now
    @State private var pickedStartDay = false
    /// Lerngruppe der unter „Stunden“ geöffneten Stunde: in der Seitenleiste leicht hervorgehoben
    @State private var lessonCourse: String?
    @State private var columns: NavigationSplitViewVisibility = .automatic
    /// App-weiter Bildschirmwächter (M3)
    private var monitor: PrivacyMonitor { model.privacy }
    @AppStorage(StartView.key) private var startView = StartView.lesson.rawValue
    @AppStorage("todayMode") private var todayMode = "day"

    var body: some View {
        NavigationSplitView(columnVisibility: $columns) {
            List(selection: $selection) {
                Section("Heute") {
                    Label("Stunden", systemImage: "calendar").tag(Item.today)
                        .accessibilityIdentifier("sidebar.today")
                    // Immer da; ohne offene Punkte zeigt die Seite „Nichts offen“. Im Sichtschutz ohne Anzahl
                    Label("Offen", systemImage: "checklist")
                        .badge(model.privacyManual || monitor.screenShared ? 0 : model.openCount)
                        .tag(Item.open)
                        .accessibilityIdentifier("sidebar.open")
                }
                Section {
                    ForEach(Shortcut.parse(shortcutsRaw), id: \.self) { s in
                        shortcutRow(s)
                    }
                    Button {
                        editingShortcuts = true
                    } label: {
                        Label("Schnellzugriffe anpassen …", systemImage: "plus.circle")
                            .foregroundStyle(Theme.text2)
                    }
                } header: {
                    Text("Schnellzugriff")
                }
                Section {
                    ForEach(model.sortedCourses, id: \.id) { c in
                        let inLesson = selection == .today && lessonCourse == c.id
                        HStack(spacing: 8) {
                            SubjectDot(color: model.color(forCourse: c.label))
                            Text(c.label)
                                .fontWeight(inLesson ? .semibold : nil)
                            Spacer()
                            Text("\(model.members(of: c).count)")
                                .font(.subheadline.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                        .tag(Item.course(c.id))
                        .listRowBackground(inLesson ? LessonCourseBackground() : nil)
                        .accessibilityElement(children: .combine)
                        .accessibilityValue(Text(inLesson ? "Stunde geöffnet" : ""))
                        .accessibilityIdentifier("sidebar.course.\(c.label)")
                    }
                } header: {
                    SchoolYearMenu(model: model) { newYear = true }
                } footer: {
                    if model.viewingOtherYear, let y = model.schoolYear {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(model.isPast(y) ? "Abgeschlossenes Schuljahr, zum Nachsehen geöffnet." : "Kommendes Schuljahr, zum Vorbereiten geöffnet.")
                            Button("Zum laufenden Schuljahr") { model.selectSchoolYear(nil) }
                                .font(.footnote.weight(.semibold))
                        }
                    }
                }
                Section {
                    Label("Einstellungen", systemImage: "gearshape").tag(Item.settings)
                }
            }
            .navigationTitle("NoKuS")
            .navigationBarTitleDisplayMode(.inline)
            // Sichtschutz oben links in der Seitenleiste: von jeder Seite aus erreichbar
            // (Stunden, Lerngruppe, Offen, Einstellungen), nicht nur unter „Stunden“
            .toolbar {
                // Kopf der Seitenleiste: Marke und Name. Im Sichtschutz und bei Bildschirmfreigabe
                // nur der Name (DESIGN.md: Marke nie im Sichtschutz, nie auf dem externen Bildschirm)
                ToolbarItem(placement: .principal) {
                    HStack(spacing: 8) {
                        if !(model.privacyManual || monitor.screenShared) {
                            NoKuSMark().frame(width: 32).foregroundStyle(Theme.accent)
                        }
                        NoKuSWordmark(size: 17)
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isHeader)
                }
                ToolbarItem(placement: .topBarLeading) {
                    Button {
                        model.privacyManual.toggle()
                    } label: {
                        Label(model.privacyManual ? "Sichtschutz beenden" : "Sichtschutz",
                              systemImage: model.privacyManual ? "eye.slash.fill" : "eye.slash")
                    }
                    .tint(model.privacyManual ? Theme.accent : nil)
                    .accessibilityIdentifier("sidebar.privacy")
                }
            }
        } detail: {
            switch selection {
            case .course(let id):
                if let c = model.courses.first(where: { $0.id == id }) {
                    NavigationStack {
                        GradebookView(app: model, course: c)
                    }
                    .id(c.id)
                }
            case .courseBook(let id):
                if let c = model.courses.first(where: { $0.id == id }) {
                    NavigationStack {
                        GradebookView(app: model, course: c, page: "course")
                    }
                    .id("book-\(c.id)")
                }
            case .open:
                NavigationStack {
                    OpenListView(model: model, onOpen: { c, i in
                        // Der Vermerk steht unter „Fristen“ auf derselben Seite
                        guard i.kind != "vermerk" else { return }
                        model.closingTarget = .init(course: c.courseId, half: c.half, part: c.part, kind: i.kind)
                        selection = .course(c.courseId)
                    }, onMakeup: { m in
                        model.closingTarget = .init(course: m.courseId, half: m.half, kind: "makeup_pending")
                        selection = .course(m.courseId)
                    })
                }
            case .settings:
                NavigationStack {
                    SettingsView(model: model)
                }
            default:
                NavigationStack {
                    TodayView(model: model, day: $day, columns: $columns, lessonCourse: $lessonCourse)
                }
            }
        }
        .tint(Theme.accent)
        // Haptik: Erfolg, wenn „Offen“ leer wird
        .sensoryFeedback(.success, trigger: model.openCount) { old, new in old > 0 && new == 0 }
        .onAppear {
            // Ist heute kein Unterricht mehr, gleich den nächsten Unterrichtstag zeigen.
            if !pickedStartDay {
                day = model.nextTeachingDay()
                pickedStartDay = true
                applyStartView()
                applyScreenshotMode()
            }
            monitor.refresh()
        }
        .onChange(of: selection) {
            // Noten können sich geändert haben: Zahl neben „Offen“ neu bestimmen
            model.refreshOpen()
            // Schnellzugriffe, die eine Ansicht unter „Stunden“ öffnen
            switch selection {
            case .shortcutWeek:
                todayMode = "week"
                selection = .today
            case .shortcutLesson:
                selection = .today
                if let l = model.currentLesson() ?? model.nextLesson() {
                    day = ISODay.date(l.date) ?? day
                    model.openLessonRequest = .init(lesson: l.id, date: l.date)
                }
            default:
                break
            }
        }
        .sheet(isPresented: $editingShortcuts) {
            NavigationStack { ShortcutsSettingsView(model: model) }
        }
        .modifier(SeparateSetupAlert(model: model))
        // Ganzer Bildschirm: Der Schritt „Stundenplan“ braucht die Breite fürs Wochenraster
        .fullScreenCover(isPresented: $newYear) {
            NewSchoolYearView(model: model)
        }
        // Anderes Schuljahr: zur Stundenansicht an einem Tag dieses Jahres
        .onChange(of: model.schoolYear?.id) {
            selection = .today
            day = model.nextTeachingDay()
        }
        .onChange(of: model.showOpenRequest) { selection = .open }
        // Stunde aus „Offen“: zu „Stunden“, TodayView öffnet sie
        .onChange(of: model.openLessonRequest) {
            if let t = model.openLessonRequest {
                day = ISODay.date(t.date) ?? day
                selection = .today
            }
        }
    }

    /// Eine Zeile im Abschnitt „Schnellzugriff“; unbekannte Lerngruppen (gelöscht) fallen weg.
    @ViewBuilder
    private func shortcutRow(_ s: Shortcut) -> some View {
        switch s {
        case .week:
            Label("Woche", systemImage: "calendar.day.timeline.left").tag(Item.shortcutWeek)
        case .lesson:
            Label("Laufende Stunde", systemImage: "person.3.sequence").tag(Item.shortcutLesson)
        case .courseBook(let id):
            if let c = model.courses.first(where: { $0.id == id }) {
                Label {
                    Text("Kursbuch \(c.label)")
                } icon: {
                    Image(systemName: "book.closed").foregroundStyle(model.color(forCourse: c.label) ?? Theme.accent)
                }
                .tag(Item.courseBook(id))
            }
        }
    }

    /// Nur für die Store-Bildschirmfotos im Simulator (siehe `ScreenshotMode`); auf Geräten wirkungslos.
    private func applyScreenshotMode() {
        guard ScreenshotMode.isOn else { return }
        if ScreenshotMode.fullDay {
            for back in 1..<60 {
                guard let d = Calendar.current.date(byAdding: .day, value: -back, to: .now) else { break }
                if model.lessons(on: d).filter({ $0.status != "cancelled" }).count >= 3 {
                    day = d
                    break
                }
            }
        }
        if let label = ScreenshotMode.course, let c = model.courses.first(where: { $0.label == label }) {
            selection = .course(c.id)
        }
    }

    /// Startansicht beim Öffnen der App (Einstellungen → Darstellung).
    private func applyStartView() {
        switch StartView(rawValue: startView) ?? .lesson {
        case .lesson:
            todayMode = "day"
            if let l = model.currentLesson() {
                day = .now
                model.openLessonRequest = .init(lesson: l.id, date: l.date)
            }
        case .day:
            todayMode = "day"
        case .week:
            todayMode = "week"
        case .open:
            todayMode = "day"
            model.refreshOpen()
            if model.openCount > 0 { selection = .open }
        }
    }
}

/// Lerngruppe der geöffneten Stunde: heller Akzentgrund, leiser als die Auswahl des Systems.
private struct LessonCourseBackground: View {
    var body: some View {
        RoundedRectangle(cornerRadius: 12).fill(Theme.accentSoft)
    }
}

/// Was beim Öffnen der App erscheint; gilt je Gerät.
enum StartView: String, CaseIterable {
    case lesson, day, week, open
    static let key = "startView"

    var label: String {
        switch self {
        case .lesson: "Laufende Stunde"
        case .day: "Tag"
        case .week: "Woche"
        case .open: "Offen"
        }
    }

    var detail: String {
        switch self {
        case .lesson: "Läuft eine Stunde oder beginnt eine in den nächsten 10 Minuten, öffnet NoKuS sie direkt; sonst die Tagesansicht."
        case .day: "Die Tagesansicht mit dem nächsten Unterrichtstag."
        case .week: "Die Wochenansicht."
        case .open: "„Offen“, wenn etwas ansteht; sonst die Tagesansicht."
        }
    }
}

/// „Heute“: Tagesliste oder Wochenraster wie in Untis.
private struct TodayView: View {
    @Bindable var model: AppModel
    @Binding var day: Date
    @Binding var columns: NavigationSplitViewVisibility
    @Binding var lessonCourse: String?
    @AppStorage("todayMode") private var mode = "day"
    @State private var openLesson: String?
    /// App-weiter Bildschirmwächter (M3)
    private var monitor: PrivacyMonitor { model.privacy }
    @State private var prompt: LessonPrompt?
    @State private var addingLesson = false
    @State private var extraLesson: DeviationInfo?
    @State private var backingUp = false
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var privacyOn: Bool { model.privacyManual || monitor.screenShared }
    /// iPhone (und schmales Fenster am iPad): nur die Tagesliste, das Wochenraster braucht Breite
    private var compact: Bool { sizeClass == .compact }

    var body: some View {
        VStack(spacing: 0) {
            if mode == "week" && !compact {
                WeekView(model: model, day: $day, privacy: privacyOn, open: { openLesson = $0 }, ask: { prompt = $0 })
            } else {
                dayList
                    // Wie in der Woche: mit einem Tipp zum vorigen/nächsten Schultag (Mo–Fr)
                    .toolbar {
                        ToolbarItemGroup(placement: .primaryAction) {
                            Button { stepDay(-1) } label: { Label("Voriger Tag", systemImage: "chevron.left") }
                            DayPickerButton(day: $day, today: { model.nextTeachingDay() })
                            Button { stepDay(1) } label: { Label("Nächster Tag", systemImage: "chevron.right") }
                        }
                    }
            }
        }
        // Sichtschutz: dezenter Hinweis unten statt eines dunklen Balkens über der Ansicht
        .safeAreaInset(edge: .bottom) {
            if privacyOn {
                PrivacyPill(shared: monitor.screenShared, manual: model.privacyManual) {
                    model.privacyManual = false
                }
                .padding(.bottom, 8)
                .transition(reduceMotion ? .opacity : .move(edge: .bottom).combined(with: .opacity))
            }
        }
        .animation(.easeInOut(duration: 0.2), value: privacyOn)
        .lessonPrompts(model: model, prompt: $prompt)
        // Die Seitenleiste bleibt, wie sie ist: kein automatisches Aus- und Einblenden mehr
        .navigationDestination(item: $openLesson) { id in
            LessonView(app: model, lessonId: id)
        }
        .onChange(of: openLesson, initial: true) {
            lessonCourse = openLesson.flatMap { id in
                model.perform { try $0.roster(lessonId: id) }?.lesson.courseId
            }
        }
        .onAppear(perform: takeLessonRequest)
        .onChange(of: model.openLessonRequest) { takeLessonRequest() }
        .toolbar {
            if !compact {
                ToolbarItem(placement: .principal) {
                    Picker("Ansicht", selection: $mode) {
                        Text("Tag").tag("day")
                        Text("Woche").tag("week")
                    }
                    .pickerStyle(.segmented)
                    .fixedSize()
                }
            }
        }
        .onAppear { monitor.refresh() }
    }

    /// Stunde, die „Offen“ öffnen möchte (Tag stellt MainView schon ein).
    private func takeLessonRequest() {
        guard let t = model.openLessonRequest else { return }
        model.openLessonRequest = nil
        openLesson = t.lesson
    }

    /// Einen Werktag vor oder zurück; Samstag und Sonntag werden übersprungen.
    private func stepDay(_ dir: Int) {
        let cal = Calendar.current
        var d = day
        repeat {
            d = cal.date(byAdding: .day, value: dir, to: d) ?? d
        } while cal.isDateInWeekend(d)
        day = d
    }

    /// Eine Zeile nach der letzten Stunde des Tages, nie während des Unterrichts (DESIGN.md, Sprache):
    /// vor Ferien deren Name und der nächste Unterrichtstag; freitags „Schönes Wochenende“ nur,
    /// wenn „Offen“ leer ist. Sonst nichts – kein Druck.
    /// Satz nach der letzten Stunde; `holiday`: es ist die letzte vor Ferien (dann „Jetzt sichern“)
    private func dayEndLine(_ lessons: [LessonInfo]) -> (text: String, holiday: Bool)? {
        let now = Date.now
        guard Calendar.current.isDate(day, inSameDayAs: now) else { return nil }
        let held = lessons.filter { $0.status != "cancelled" }
        let c = Calendar.current.dateComponents([.hour, .minute], from: now)
        let nowHM = String(format: "%02d:%02d", c.hour ?? 0, c.minute ?? 0)
        guard let last = held.map(\.end).max(), last <= nowHM else { return nil }
        let today = ISODay.string(now)
        let cal = Calendar.current
        let tomorrow = cal.startOfDay(for: cal.date(byAdding: .day, value: 1, to: now) ?? now)
        let soon = ISODay.string(cal.date(byAdding: .day, value: 4, to: now) ?? now)
        // Ferien, die in den nächsten Tagen beginnen (auch Fr → Mo)
        if let y = model.schoolYear,
           let h = (model.perform { try $0.calendarEntries(schoolYearId: y.id) } ?? [])
               .first(where: { $0.kind == "holiday" && $0.start > today && $0.start <= soon }) {
            // Nächster Unterrichtstag; die Suche reicht drei Wochen, Sommerferien sind länger
            let next = model.nextTeachingDay(from: tomorrow)
            let found = model.lessons(on: next).contains { $0.status != "cancelled" }
            let nextDay = ISODay.string(next)
            // Liegt vor den Ferien noch Unterricht, ist heute nicht die letzte Stunde davor
            if found && nextDay < h.start { return nil }
            let after = found ? " Weiter geht's am \(ISODay.short(nextDay))." : ""
            return ("Das war die letzte Stunde vor den \(h.label).\(after)", true)
        }
        if Calendar.current.component(.weekday, from: now) == 6, model.openCount == 0 {
            return ("Nichts offen. Schönes Wochenende.", false)
        }
        return nil
    }

    private var dayList: some View {
        let lessons = model.lessons(on: day)
        return List {
            if !privacyOn, !model.deviations.isEmpty || model.syncError != nil {
                Section {
                    if let e = model.syncError {
                        Label(e, systemImage: "wifi.exclamationmark").foregroundStyle(.secondary)
                    }
                    ForEach(model.deviations, id: \.key) { d in
                        DeviationRow(deviation: d,
                                     accept: { model.accept(d) },
                                     dismiss: { model.dismiss(d) },
                                     create: { extraLesson = d })
                    }
                } header: {
                    Text("Änderungen laut WebUntis")
                } footer: {
                    if let t = model.lastSync {
                        Text("Abgerufen \(t.formatted(.dateTime.hour().minute())). Nichts wird ohne deine Bestätigung geändert.")
                    }
                }
            }
            if !privacyOn, !model.pcConflicts.isEmpty {
                Section {
                    NavigationLink {
                        SyncConflictsView(model: model)
                    } label: {
                        let decide = model.pcConflicts.filter(\.needsDecision).count
                        let notes = model.pcConflicts.count - decide
                        Label("\(decide) bitte entscheiden, \(notes) Hinweise", systemImage: "arrow.triangle.2.circlepath")
                    }
                } header: {
                    Text("Abgleich mit dem PC")
                }
            }
            if !privacyOn, model.retentionDue > 0 {
                Section {
                    NavigationLink {
                        RetentionView(model: model)
                    } label: {
                        Label("Löschfrist erreicht: \(model.retentionDue) Personen", systemImage: "trash")
                            .foregroundStyle(Theme.neg)
                    }
                } header: {
                    Text("Datenschutz")
                } footer: {
                    Text("\(retentionRule(land: model.schoolYear?.land ?? "NRW").norm) – die Daten müssen jetzt gelöscht werden.")
                }
            }
            // Fristen stehen unter „Offen“ (20 Konzept/Offen.md); hier nur der Hinweis
            if !privacyOn, let n = model.openOverview?.deadlines.count, n > 0 {
                Section("Fristen") {
                    Button {
                        model.showOpenRequest += 1
                    } label: {
                        // Text neutral, die Zahl als Status-Kapsel, Chevron rechts
                        // (DESIGN.md Status-Regeln; Design-Prüfung iOS 26, C4)
                        HStack(spacing: 10) {
                            Image(systemName: "calendar.badge.exclamationmark")
                                .foregroundStyle(Theme.late)
                            VStack(alignment: .leading, spacing: 1) {
                                Text("Offene Fristen").foregroundStyle(.primary)
                                Text("Mahnung, Zeugnisvermerk, Quartalsrückmeldung")
                                    .font(.caption).foregroundStyle(Theme.text3)
                            }
                            Spacer(minLength: 8)
                            StatusPill(text: "\(n)", kind: .late)
                            Image(systemName: "chevron.right")
                                .font(.caption.weight(.semibold)).foregroundStyle(Theme.text3)
                                .accessibilityHidden(true)
                        }
                    }
                    .accessibilityLabel("\(n) \(n == 1 ? "Frist" : "Fristen") offen")
                    .accessibilityHint("Öffnet die Übersicht Offen")
                }
            }
            // Ohne Sicherung ist ein verlorenes Gerät ein Totalverlust (Datenbank nicht im iCloud-Backup)
            if !privacyOn, model.backupDue {
                Section {
                    Button { backingUp = true } label: {
                        Label(model.lastBackup.map { "Letzte Sicherung am \(ISODay.short($0)) – jetzt sichern" }
                              ?? "Noch keine Sicherung auf diesem \(Device.name) – jetzt sichern",
                              systemImage: "externaldrive.badge.exclamationmark")
                    }
                } header: {
                    Text("Sicherung")
                } footer: {
                    Text("Leg die Sicherung auf einem Dienstspeicher oder USB-Stick ab. Der Abgleich mit anderen Geräten ersetzt keine Sicherung.")
                }
            }
            Section {
                if lessons.isEmpty {
                    Text("An diesem Tag hast du keinen Unterricht.")
                        .foregroundStyle(.secondary)
                }
                ForEach(lessons, id: \.id) { l in
                    Button { openLesson = l.id } label: {
                    HStack(alignment: .firstTextBaseline) {
                        Text(Labels.periods(l.periods))
                            .monospacedDigit().bold()
                            .frame(minWidth: 56, alignment: .leading)
                        VStack(alignment: .leading) {
                            HStack(spacing: 6) {
                                SubjectDot(color: model.color(forCourse: l.courseLabel))
                                Text(l.courseLabel).font(.headline)
                            }
                            Text("\(l.start)–\(l.end) · \(l.room)")
                                .font(.subheadline).foregroundStyle(.secondary)
                            if !l.topic.isEmpty {
                                Text(l.topic).font(.subheadline).foregroundStyle(Theme.text2).lineLimit(1)
                            }
                        }
                        Spacer()
                        LessonMarkers(lesson: l, hidden: privacyOn)
                        if l.status != "planned" {
                            Text([Labels.status(l.status), l.statusNote].compactMap { $0 }.joined(separator: " · "))
                                .font(.subheadline).foregroundStyle(Theme.neg)
                        }
                    }
                    }
                    .foregroundStyle(.primary)
                    .accessibilityIdentifier("lesson.row")
                    // Langer Druck: Schnellaktionen (entfällt, Thema …)
                    .contextMenu {
                        LessonQuickMenu(model: model, lesson: l, open: { openLesson = l.id }, ask: { prompt = $0 })
                    }
                    // dieselben Schnellaktionen für VoiceOver, Sprachsteuerung und Switch Control
                    .accessibilityActions {
                        LessonQuickMenu(model: model, lesson: l, open: { openLesson = l.id }, ask: { prompt = $0 })
                    }
                }
                if !privacyOn, !model.courses.isEmpty {
                    Button { addingLesson = true } label: {
                        Label("Zusatzstunde …", systemImage: "plus")
                    }
                }
            } footer: {
                if !lessons.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Langer Druck auf eine Stunde: entfällt, verlegen, Thema, nichts einzutragen.")
                        if let t = dayEndLine(lessons) {
                            Text(t.text).foregroundStyle(Theme.text2)
                            // Vor den Ferien der richtige Moment für eine Sicherung, ohne Mahnung
                            if t.holiday, !privacyOn, !model.isDemo, !model.courses.isEmpty {
                                if model.lastBackup == ISODay.string(.now) {
                                    Label("Heute gesichert.", systemImage: "checkmark")
                                        .foregroundStyle(Theme.text2)
                                } else {
                                    Button("Einmal sichern, dann ist alles gut verwahrt …") { backingUp = true }
                                }
                            }
                        }
                    }
                }
            }
        }
        .sheet(isPresented: $addingLesson) {
            LessonTimeSheet(model: model, lesson: nil, day: day)
        }
        // WebUntis-Zusatztermin als Stunde anlegen, danach ausblenden (wie am PC)
        .sheet(isPresented: Binding(get: { extraLesson != nil }, set: { if !$0 { extraLesson = nil } })) {
            if let x = extraLesson {
                LessonTimeSheet(model: model, lesson: nil, day: ISODay.date(x.date) ?? day,
                                extra: x, onSaved: { model.dismiss(x) })
            }
        }
        .sheet(isPresented: $backingUp) {
            PasswordExportSheet(model: model, kind: .backup)
        }
        // iPhone: kurzer Titel in der Leiste. Der große Titel überlagerte dort neben
        // „Heute“ die erste Abschnittsüberschrift und stand zusätzlich gekürzt in der Leiste.
        .navigationTitle(compact
            ? day.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated).locale(Locale(identifier: "de_DE")))
            : day.formatted(.dateTime.weekday(.wide).day().month(.wide).locale(Locale(identifier: "de_DE"))))
        .navigationBarTitleDisplayMode(compact ? .inline : .large)
        .refreshable { await model.syncWebUntis(force: true) }
        .toolbar {
            if !model.webUntisLink.isEmpty {
                Button {
                    Task { await model.syncWebUntis(force: true) }
                } label: {
                    if model.syncing { ProgressView() } else { Label("Mit WebUntis abgleichen", systemImage: "arrow.triangle.2.circlepath") }
                }
                .accessibilityLabel(model.syncing ? "WebUntis wird abgeglichen" : "Mit WebUntis abgleichen")
                .disabled(model.syncing)
            }
        }
    }
}

/// Woche im Untis-Raster mit den tatsächlichen Stunden (entfallene gestrichelt).
private struct WeekView: View {
    @Bindable var model: AppModel
    @Binding var day: Date
    let privacy: Bool
    let open: (String) -> Void
    let ask: (LessonPrompt) -> Void

    private var monday: Date {
        var cal = Calendar(identifier: .iso8601)
        cal.timeZone = TimeZone(identifier: "Europe/Berlin") ?? .current
        return cal.date(from: cal.dateComponents([.yearForWeekOfYear, .weekOfYear], from: day)) ?? day
    }

    private var days: [Date] {
        (0..<5).compactMap { Calendar.current.date(byAdding: .day, value: $0, to: monday) }
    }

    /// Ferien, die in diese Woche (Mo–Fr) fallen
    private var holiday: CalendarEntryInfo? {
        guard let y = model.schoolYear, let mon = days.first, let fri = days.last else { return nil }
        let a = ISODay.string(mon), b = ISODay.string(fri)
        return (model.perform { try $0.calendarEntries(schoolYearId: y.id) } ?? [])
            .first { $0.kind == "holiday" && $0.start <= b && $0.end >= a }
    }

    /// „Bis Fr. 8.01. Danach: Mo. 11.01., 9b Deutsch, 1. Stunde.“
    private func holidayText(_ h: CalendarEntryInfo) -> String {
        var text = "Bis \(ISODay.short(h.end))."
        if let end = ISODay.date(h.end) {
            // erste Stunde nach den Ferien, die nicht entfällt (Sommerferien: bis zu 10 Wochen)
            for offset in 1...70 {
                guard let d = Calendar.current.date(byAdding: .day, value: offset, to: end) else { break }
                if let l = model.lessons(on: d).first(where: { $0.status != "cancelled" }) {
                    text += " Danach: \(ISODay.short(l.date)), \(l.courseLabel), \(Labels.periods(l.periods))."
                    break
                }
            }
        }
        return text
    }

    var body: some View {
        let lessons = days.flatMap { model.lessons(on: $0) }
        let changedIds = Set(model.deviations.compactMap(\.lessonId))
        let entries = lessons.map { l in
            GridEntry(id: l.id,
                      weekday: UInt8(days.firstIndex { ISODay.string($0) == l.date } ?? 0),
                      start: l.start, end: l.end, title: l.courseLabel,
                      subtitle: l.status == "planned" ? LessonMarkers.text(l, hidden: privacy) : Labels.status(l.status),
                      room: l.room, pattern: "all",
                      excluded: l.status == "cancelled", warning: false,
                      color: model.color(forCourse: l.courseLabel),
                      mark: Self.mark(l, changed: changedIds.contains(l.id)))
        }
        let titles = days.map {
            $0.formatted(.dateTime.weekday(.abbreviated).day().month(.twoDigits).locale(Locale(identifier: "de_DE")))
        }
        let today = days.firstIndex { Calendar.current.isDateInToday($0) }
        ScrollView {
            if entries.isEmpty {
                // Ferienwoche: Name, Ende und die erste Stunde danach statt eines Rätsels
                let h = holiday
                ContentUnavailableView {
                    Label { Text(h?.label ?? "Kein Unterricht in dieser Woche") } icon: {
                        EmptyStateIcon(fallback: "calendar", hidden: privacy)
                    }
                } description: {
                    if let h {
                        Text(holidayText(h))
                    } else {
                        Text("Feiertage oder noch kein Stundenplan. Den Stundenplan liest du unter Einstellungen › Stundenplan ein.")
                    }
                }
                    .padding(.top, 60)
            } else {
                TimetableGridView(entries: entries, dayTitles: titles, todayIndex: today, onTap: { open($0.id) },
                                  menu: { e in
                                      AnyView(Group {
                                          if let l = lessons.first(where: { $0.id == e.id }) {
                                              LessonQuickMenu(model: model, lesson: l, open: { open(l.id) }, ask: ask)
                                          }
                                      })
                                  })
                    .padding()
            }
            HStack(alignment: .firstTextBaseline) {
                syncLine
                GridLegend(marks: entries.map(\.mark))
            }
            .padding(.horizontal).padding(.bottom)
        }
        .navigationTitle(weekTitle)
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                Button { shift(-7) } label: { Label("Vorige Woche", systemImage: "chevron.left") }
                DayPickerButton(day: $day, today: { model.nextTeachingDay() })
                Button { shift(7) } label: { Label("Nächste Woche", systemImage: "chevron.right") }
            }
        }
    }

    /// Farbe wie in WebUntis: Entfall vor Prüfung vor Änderung.
    static func mark(_ l: LessonInfo, changed: Bool) -> GridMark {
        if l.status == "cancelled" { return .cancelled }
        if !l.assessments.isEmpty { return .exam }
        if changed || l.status == "moved" || l.status == "special" { return .changed }
        return .none
    }

    /// Stand des WebUntis-Abgleichs, klein unter dem Raster.
    private var syncLine: some View {
        HStack(spacing: 6) {
            if model.syncing {
                ProgressView().controlSize(.mini)
                Text("WebUntis wird abgeglichen …")
            } else if let t = model.lastSync {
                Image(systemName: "arrow.triangle.2.circlepath")
                Text("WebUntis-Stand: \(t.formatted(.dateTime.day().month(.twoDigits).year().hour().minute().locale(Locale(identifier: "de_DE")))) Uhr")
                if !model.deviations.isEmpty {
                    Text("· \(model.deviations.count) offene Änderungen unter „Tag“")
                        .foregroundStyle(Theme.neg)
                }
            } else if let e = model.syncError {
                Image(systemName: "wifi.exclamationmark")
                Text(e)
            } else {
                Text("Noch nicht mit WebUntis abgeglichen")
            }
            Spacer()
        }
        .font(.caption)
        .foregroundStyle(Theme.text3)
    }

    private var weekTitle: String {
        let f = Date.FormatStyle.dateTime.day().month(.twoDigits).locale(Locale(identifier: "de_DE"))
        let friday = Calendar.current.date(byAdding: .day, value: 4, to: monday) ?? monday
        let kw = Calendar(identifier: .iso8601).component(.weekOfYear, from: monday)
        return "KW \(kw) · \(monday.formatted(f)) – \(friday.formatted(f))"
    }

    private func shift(_ days: Int) {
        day = Calendar.current.date(byAdding: .day, value: days, to: day) ?? day
    }
}

/// Sichtschutz-Hinweis als ruhige Kapsel (statt eines dunklen Balkens).
struct PrivacyPill: View {
    let shared: Bool
    let manual: Bool
    var extra: String? = nil
    let end: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            // Hinweistext als ein Element; „Beenden“ bleibt ein eigener Knopf
            HStack(spacing: 8) {
                Image(systemName: "eye.slash.fill")
                    .foregroundStyle(Theme.accent)
                    .accessibilityHidden(true)
                Text(shared ? "Sichtschutz an · Bildschirm wird geteilt" : "Sichtschutz an")
                if let extra {
                    Text("· \(extra)").foregroundStyle(Theme.text2)
                }
            }
            .accessibilityElement(children: .combine)
            if manual {
                Button("Beenden", action: end)
                    .buttonStyle(.borderless)
                    .bold()
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
            }
        }
        .font(.subheadline.weight(.medium))
        .padding(.horizontal, 14).padding(.vertical, manual ? 0 : 8)
        .background(.regularMaterial, in: Capsule())
        .overlay(Capsule().stroke(Theme.lineStrong, lineWidth: 1))
        .shadow(color: .black.opacity(0.08), radius: 6, y: 2)
    }
}

/// „Heute“ öffnet den Kalender (wie in iOS üblich); darin springt „Heute“ zum nächsten Unterrichtstag.
struct DayPickerButton: View {
    @Binding var day: Date
    let today: () -> Date
    @State private var showing = false

    var body: some View {
        Button("Heute") { showing = true }
            // nennt den geöffneten Tag; sichtbar bleibt „Heute“
            .accessibilityValue(day.formatted(.dateTime.weekday(.wide).day().month(.wide).locale(Locale(identifier: "de_DE"))))
            .popover(isPresented: $showing) {
                VStack(spacing: 8) {
                    DatePicker("Tag", selection: Binding(get: { day }, set: { day = $0; showing = false }),
                               displayedComponents: .date)
                        .datePickerStyle(.graphical)
                        .labelsHidden()
                        .environment(\.locale, Locale(identifier: "de_DE"))
                    Button("Heute") {
                        day = today()
                        showing = false
                    }
                    .buttonStyle(.bordered)
                    .padding(.bottom, 8)
                }
                .padding(.horizontal, 8)
                .frame(minWidth: 320)
                .presentationCompactAdaptation(.popover)
            }
            .accessibilityHint(Text("Öffnet den Kalender"))
    }
}

/// Eine Abweichung mit passenden Knöpfen.
private struct DeviationRow: View {
    let deviation: DeviationInfo
    let accept: () -> Void
    let dismiss: () -> Void
    var create: (() -> Void)? = nil

    private var icon: String {
        switch deviation.kind {
        case "missing": "calendar.badge.minus"
        case "back": "calendar.badge.plus"
        case "room": "door.left.hand.open"
        default: "calendar.badge.exclamationmark"
        }
    }

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: icon)
                .foregroundStyle(deviation.kind == "missing" ? Theme.neg : Theme.accent)
                .frame(width: 24)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text("\(ISODay.short(deviation.date)) · \(deviation.start)–\(deviation.end) · \(deviation.title)")
                    .font(.headline)
                Text(deviation.detail).font(.subheadline).foregroundStyle(.secondary)
                if deviation.kind == "extra", !deviation.room.isEmpty {
                    Text("Raum \(deviation.room)").font(.subheadline).foregroundStyle(.secondary)
                }
                HStack {
                    switch deviation.kind {
                    case "missing":
                        Button("Entfällt", action: accept).buttonStyle(.borderedProminent)
                        Button("Findet statt", action: dismiss).buttonStyle(.bordered)
                    case "back":
                        Button("Findet statt", action: accept).buttonStyle(.borderedProminent)
                        Button("Bleibt entfallen", action: dismiss).buttonStyle(.bordered)
                    case "room":
                        Button("Raum übernehmen", action: accept).buttonStyle(.borderedProminent)
                        Button("Ignorieren", action: dismiss).buttonStyle(.bordered)
                    case "extra":
                        if let create {
                            Button("Als Stunde anlegen …", action: create).buttonStyle(.borderedProminent)
                        }
                        Button("Ausblenden", action: dismiss).buttonStyle(.bordered)
                    default:
                        Button("Gesehen", action: dismiss).buttonStyle(.bordered)
                    }
                }
                .padding(.top, 4)
            }
        }
        .padding(.vertical, 4)
    }
}



/// Kurze Zeichen an einer Stunde: Eindrücke erfasst, Fehlende, Arbeit/Klausur an diesem Tag.
/// Im Sichtschutz nur die Termine von Arbeiten, keine Zahlen zur Lerngruppe.
struct LessonMarkers: View {
    let lesson: LessonInfo
    let hidden: Bool

    var body: some View {
        HStack(spacing: 8) {
            ForEach(lesson.assessments, id: \.self) { a in
                Label(a, systemImage: "doc.text")
                    .font(.caption.weight(.semibold))
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(Theme.accentSoft, in: Capsule())
                    .foregroundStyle(Theme.accent)
            }
            if !hidden, lesson.impressions > 0 {
                Label("\(lesson.impressions)", systemImage: "checkmark.circle")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(Theme.pos)
                    .accessibilityLabel(Text("\(lesson.impressions) Eindrücke erfasst"))
            }
            if !hidden, lesson.absent > 0 {
                Label("\(lesson.absent)", systemImage: "person.fill.xmark")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(Theme.neg)
                    .accessibilityLabel(Text("\(lesson.absent) fehlen"))
            }
        }
    }

    /// Kurzform für das Wochenraster, z. B. „KA 2 · ✓ 12“.
    static func text(_ l: LessonInfo, hidden: Bool) -> String {
        var parts = l.assessments
        if !hidden, l.impressions > 0 { parts.append("✓ \(l.impressions)") }
        return parts.joined(separator: " · ")
    }
}
