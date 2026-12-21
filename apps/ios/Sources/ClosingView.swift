import SwiftUI

// „Offen“ (20 Konzept/Offen.md) mit der Abschluss-Prüfliste (20 Konzept/Abschluss-Prüfliste.md):
// Halbjahresabschluss ab drei Wochen vor dem Notenschluss, „Abschluss prüfen …“ jederzeit im
// Notenbuch. Alles kommt aus dem Kern (openOverview / closingCheck), hier wird nur angezeigt.

extension ClosingCourseInfo {
    var openKey: String { "\(courseId)-\(half)-\(part)" }
}

enum ClosingText {
    static func title(_ c: ClosingCourseInfo) -> String { "\(c.courseLabel) · \(period(c))" }

    static func period(_ c: ClosingCourseInfo) -> String {
        c.part == 0 ? "\(c.half). Halbjahr" : "\((c.half - 1) * 2 + c.part). Quartal"
    }

    static func close(_ c: ClosingCourseInfo) -> String {
        let day = ISODay.date(c.gradeClose)?
            .formatted(.dateTime.day(.twoDigits).month(.twoDigits).year().locale(Locale(identifier: "de_DE")))
            ?? c.gradeClose
        return "Notenschluss \(day)" + (c.gradeCloseSet ? "" : " (14 Tage vor Halbjahresende)")
    }

    /// „13.12.“ für die Kopfzeile
    static func closeShort(_ c: ClosingCourseInfo) -> String {
        ISODay.date(c.gradeClose)?
            .formatted(.dateTime.day(.twoDigits).month(.twoDigits).locale(Locale(identifier: "de_DE")))
            ?? c.gradeClose
    }

    static func who(_ i: ClosingItemInfo) -> String {
        i.personId == nil ? "Lerngruppe" : "\(i.lastName), \(i.firstName)"
    }
}

/// Arten der Abschlusspunkte (Kern: closing.rs, `ClosingKind::as_str`) mit Titel, Symbol und Pill-Ton
enum ClosingKindStyle {
    static func title(_ kind: String) -> String {
        switch kind {
        case "grade_missing": "Note fehlt"
        case "year_grade_missing": "Jahresnote fehlt"
        case "part_missing": "Teilnote fehlt"
        case "score_missing": "Wert fehlt"
        case "makeup_pending": "Nachschreiben offen"
        case "absence_open": "Fehlstunden offen"
        case "vermerk": "Zeugnisvermerk"
        case "noten42_not_filled": "Noten42 nicht gefüllt"
        case "noten42_changed": "Noten42 geändert"
        case "few_impressions": "Wenige Eindrücke"
        case "deviation": "Weicht vom Vorschlag ab"
        case "changed_after_close": "Nach Notenschluss geändert"
        default: "Weitere"
        }
    }

    static func symbol(_ kind: String) -> String {
        switch kind {
        case "grade_missing", "year_grade_missing", "part_missing": "exclamationmark.circle"
        case "score_missing": "square.dashed"
        case "makeup_pending": "clock.arrow.circlepath"
        case "absence_open": "calendar.badge.clock"
        case "vermerk": "text.badge.checkmark"
        case "noten42_not_filled": "tablecells"
        case "noten42_changed": "arrow.triangle.2.circlepath"
        case "few_impressions": "eye"
        case "deviation": "arrow.up.arrow.down"
        case "changed_after_close": "clock.badge.exclamationmark"
        default: "ellipsis.circle"
        }
    }

    static func tone(_ kind: String) -> StatusPill.Kind {
        switch kind {
        case "grade_missing", "year_grade_missing", "part_missing", "score_missing": .neg
        case "makeup_pending", "absence_open": .late
        default: .accent
        }
    }
}

/// Punkte einer Art, in der Reihenfolge des Kerns
struct ClosingKindGroup: Identifiable {
    let kind: String
    var items: [ClosingItemInfo]
    var id: String { kind }

    static func make(_ items: [ClosingItemInfo]) -> [ClosingKindGroup] {
        var groups: [ClosingKindGroup] = []
        for i in items {
            if let n = groups.firstIndex(where: { $0.kind == i.kind }) {
                groups[n].items.append(i)
            } else {
                groups.append(ClosingKindGroup(kind: i.kind, items: [i]))
            }
        }
        return groups
    }
}

/// Punkte einer Lerngruppe: was das Zeugnis braucht, darunter „Prüfen“ zum Abhaken.
struct ClosingSections: View {
    let app: AppModel
    let course: ClosingCourseInfo
    /// Überschrift mit Lerngruppe (Liste „Offen“) oder nur Notenschluss (im Notenbuch)
    let showTitle: Bool
    let onOpen: (ClosingItemInfo) -> Void
    let changed: () -> Void
    /// Auf- und Zuklappen je Art; ohne Eintrag sind Arten mit offenen Punkten offen
    @State private var expanded: [String: Bool] = [:]

    var body: some View {
        let must = course.items.filter { !$0.isCheck }
        let check = course.items.filter(\.isCheck)
        let progress = progressCounts()
        Section {
            if progress.total > 0 {
                VStack(alignment: .leading, spacing: 6) {
                    ProgressStrip(done: progress.done, total: progress.total)
                    Text(progress.persons ? "\(progress.done) von \(progress.total) fertig"
                                          : "\(progress.done) von \(progress.total) Punkten erledigt")
                        .font(.footnote.monospacedDigit()).foregroundStyle(Theme.text3)
                }
                .padding(.vertical, 2)
                .accessibilityElement(children: .combine)
            }
            if must.isEmpty {
                Text(course.part == 0 ? "Alles, was das Zeugnis braucht, ist erledigt." : "Keine Lücken in diesem Quartal.")
                    .foregroundStyle(Theme.text2)
            }
            ForEach(ClosingKindGroup.make(must)) { g in
                DisclosureGroup(isExpanded: expansion(g.kind, open: true)) {
                    ForEach(Array(g.items.enumerated()), id: \.offset) { _, i in
                        HStack {
                            line(i)
                            Spacer()
                            Button("Öffnen") { onOpen(i) }.buttonStyle(.borderless)
                                .accessibilityLabel("Öffnen, \(ClosingText.who(i))")
                        }
                    }
                } label: {
                    groupLabel(g.kind, pill: "\(g.items.count) offen", tone: ClosingKindStyle.tone(g.kind))
                }
            }
        } header: {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 8) {
                    Text(showTitle ? ClosingText.title(course) : "Halbjahresabschluss")
                    Spacer()
                    Text("\(course.part == 0 ? "Notenschluss" : "Quartalsende") \(ClosingText.closeShort(course))")
                        .monospacedDigit()
                }
                if !course.gradeCloseSet {
                    Text("14 Tage vor Halbjahresende").textCase(nil).font(.caption).foregroundStyle(Theme.text3)
                }
            }
        }
        if !check.isEmpty {
            Section("Prüfen") {
                ForEach(ClosingKindGroup.make(check)) { g in
                    let open = g.items.filter { !$0.seen }.count
                    DisclosureGroup(isExpanded: expansion(g.kind, open: open > 0)) {
                        ForEach(Array(g.items.enumerated()), id: \.offset) { _, i in
                            // Haken gelten für das Halbjahr; im Quartal ist es nur ein Hinweis
                            if course.part != 0 {
                                line(i)
                            } else {
                                Toggle(isOn: Binding(get: { i.seen }, set: { seen in
                                    if let p = i.personId {
                                        app.perform {
                                            try $0.setClosingSeen(courseId: course.courseId, half: course.half, personId: p,
                                                                  kind: i.kind, seen: seen, today: ISODay.string(.now))
                                        }
                                    }
                                    changed()
                                })) {
                                    line(i)
                                }
                                .foregroundStyle(i.seen ? Theme.text3 : .primary)
                            }
                        }
                    } label: {
                        groupLabel(g.kind, pill: open > 0 ? "\(open) offen" : "erledigt",
                                   tone: open > 0 ? ClosingKindStyle.tone(g.kind) : .pos)
                    }
                }
            }
        }
    }

    private func expansion(_ kind: String, open: Bool) -> Binding<Bool> {
        Binding(get: { expanded[kind] ?? open }, set: { expanded[kind] = $0 })
    }

    private func groupLabel(_ kind: String, pill: String, tone: StatusPill.Kind) -> some View {
        HStack(spacing: 8) {
            Label(ClosingKindStyle.title(kind), systemImage: ClosingKindStyle.symbol(kind))
            Spacer()
            StatusPill(text: pill, kind: tone)
        }
    }

    /// Fortschritt: Personen ohne offenen Punkt von allen Personen der Lerngruppe.
    /// Ohne Mitgliederliste (Lerngruppe nicht im geöffneten Schuljahr): erledigte von allen Punkten.
    private func progressCounts() -> (done: Int, total: Int, persons: Bool) {
        let members = app.courses.first { $0.id == course.courseId }.map { app.members(of: $0) } ?? []
        if !members.isEmpty {
            let open = Set(course.items.filter { !$0.isCheck || !$0.seen }.compactMap(\.personId))
            let all = Set(members.map(\.personId)).union(course.items.compactMap(\.personId))
            return (all.subtracting(open).count, all.count, true)
        }
        let done = course.items.filter { $0.isCheck && $0.seen }.count
        return (done, course.items.count, false)
    }

    private func line(_ i: ClosingItemInfo) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(ClosingText.who(i))
            Text(Theme.glyph(i.detail)).font(.subheadline).foregroundStyle(Theme.text2)
        }
    }
}

/// „Offen“ in der Seitenleiste (20 Konzept/Offen.md): Fristen · Wiedervorlage · Quartalsnoten · Halbjahresabschluss · Häkchen ·
/// Nachschreiben · Stunden ohne Eintrag · Kursbuch fehlt.
struct OpenListView: View {
    @Bindable var model: AppModel
    /// Punkt des Halbjahresabschlusses öffnen
    let onOpen: (ClosingCourseInfo, ClosingItemInfo) -> Void
    /// Nachschreiben: Notenbuch der Lerngruppe im Halbjahr der Leistung
    let onMakeup: (MakeupGroupInfo) -> Void
    /// App-weiter Bildschirmwächter (M3)
    private var monitor: PrivacyMonitor { model.privacy }
    /// „<Schuljahr>-<Halbjahr>“, dessen Abschluss zuletzt unter „Offen“ stand bzw. schon gewürdigt wurde
    @AppStorage("closingPending") private var closingPending = ""
    @AppStorage("closingCelebrated") private var closingCelebrated = ""
    @AppStorage("closingUntil") private var closingUntil = ""
    @State private var celebrate = false
    @State private var showPeriod = false

    var body: some View {
        Group {
            if model.privacyManual || monitor.screenShared {
                ContentUnavailableView {
                    Label("Sichtschutz an", systemImage: "eye.slash")
                } description: {
                    Text("Die offenen Punkte sind verborgen.")
                } actions: {
                    if model.privacyManual && !monitor.screenShared {
                        Button("Sichtschutz beenden") { model.privacyManual = false }.buttonStyle(.borderedProminent)
                    }
                }
            } else if let o = model.openOverview, o.open > 0 {
                List {
                    if !o.errors.isEmpty {
                        Section {
                            ForEach(o.errors, id: \.self) { m in
                                Label(m, systemImage: "exclamationmark.triangle")
                                    .foregroundStyle(Theme.neg)
                            }
                        } header: {
                            Text("Nicht geprüft")
                        } footer: {
                            Text("Die übrigen Abschnitte sind vollständig. Bitte melden, wenn das bleibt.")
                        }
                    }
                    // Einrichtung, die noch fehlt (z. B. Sachsen 12: eigene Halbjahresgrenze)
                    if !o.setupHints.isEmpty {
                        Section("Einrichten") {
                            ForEach(o.setupHints, id: \.self) { m in
                                Label(m, systemImage: "calendar.badge.exclamationmark")
                            }
                        }
                    }
                    if !o.deadlines.isEmpty {
                        DeadlinesSection(app: model) { model.refreshOpen() }
                    }
                    let followGroups = CourseGroup<FollowUpInfo>.make(o.followUps) { $0.courseLabel }
                    ForEach(followGroups) { g in
                        Section {
                            ForEach(g.items, id: \.noteId) { f in
                                HStack(alignment: .top) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text("\(f.lastName), \(f.firstName)").bold()
                                        Text("Notiz vom \(ISODay.short(f.date))")
                                            .font(.subheadline).foregroundStyle(Theme.text2)
                                        Text(f.text).font(.subheadline)
                                    }
                                    Spacer()
                                    Button("Erledigt") {
                                        model.perform { try $0.setNoteFollowUp(noteId: f.noteId, day: nil) }
                                        model.refreshOpen()
                                    }
                                    .buttonStyle(.bordered)
                                }
                            }
                        } header: {
                            courseHeader("Wiedervorlage", g.id)
                        } footer: {
                            if g.id == followGroups.last?.id {
                                Text("Gesprächsnotizen mit Wiedervorlage. „Erledigt“ nimmt nur die Wiedervorlage weg, die Notiz bleibt im Profil.")
                            }
                        }
                    }
                    // Kennung mit Zeitraum: Eine Lerngruppe kann mit zwei Quartalen oder Halbjahren dastehen
                    ForEach(o.quarters, id: \.openKey) { c in
                        ClosingSections(app: model, course: c, showTitle: true,
                                        onOpen: { onOpen(c, $0) }, changed: { model.refreshOpen() })
                    }
                    ForEach(o.closing, id: \.openKey) { c in
                        ClosingSections(app: model, course: c, showTitle: true,
                                        onOpen: { onOpen(c, $0) }, changed: { model.refreshOpen() })
                    }
                    if !o.makeups.isEmpty {
                        Section("Nachschreiben") {
                            ForEach(o.makeups, id: \.assessmentId) { m in
                                HStack(alignment: .top) {
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text("\(m.assessmentLabel) · \(ISODay.short(m.date))")
                                        Text(m.courseLabel).font(.subheadline).foregroundStyle(Theme.text2)
                                        FlowLayout(spacing: 4) {
                                            ForEach(m.persons, id: \.personId) { p in
                                                NameChip(text: "\(p.lastName), \(p.firstName)")
                                            }
                                        }
                                        .padding(.top, 2)
                                    }
                                    Spacer()
                                    Button("Öffnen") { onMakeup(m) }.buttonStyle(.borderless)
                                        .accessibilityLabel("Öffnen, \(m.assessmentLabel), \(m.courseLabel)")
                                }
                            }
                        }
                    }
                    ForEach(o.checklists, id: \.checklistId) { l in
                        Section {
                            ForEach(l.missing, id: \.personId) { p in
                                HStack {
                                    Text("\(p.lastName), \(p.firstName)")
                                    Spacer()
                                    Button("Abhaken") {
                                        model.perform {
                                            try $0.setCheck(checklistId: l.checklistId, personId: p.personId, on: true,
                                                            today: ISODay.string(.now))
                                        }
                                        model.refreshOpen()
                                    }
                                    .buttonStyle(.bordered)
                                    .accessibilityLabel("Abhaken, \(p.lastName), \(p.firstName)")
                                }
                            }
                        } header: {
                            VStack(alignment: .leading, spacing: 4) {
                                Text("Häkchen · \(l.label)")
                                HStack(spacing: 6) {
                                    Text("\(l.courseLabel) · Frist \(ISODay.short(l.due))")
                                        .font(.caption).foregroundStyle(Theme.text3)
                                    StatusPill(text: overdueText(l.due), kind: .neg)
                                    StatusPill(text: l.missing.count == 1 ? "1 fehlt" : "\(l.missing.count) fehlen")
                                }
                                .textCase(nil)
                            }
                        }
                    }
                    let unrecordedGroups = CourseGroup<OpenLessonInfo>.make(o.unrecorded) { $0.courseLabel }
                    ForEach(unrecordedGroups) { g in
                        Section {
                            ForEach(g.items, id: \.lessonId) { l in
                                HStack {
                                    lessonLine(l, showCourse: false)
                                    Spacer()
                                    Button("Öffnen") { openLesson(l) }.buttonStyle(.borderless)
                                        .accessibilityLabel("Öffnen, \(l.courseLabel), \(ISODay.short(l.date))")
                                    Button("Nichts einzutragen") {
                                        model.perform {
                                            try $0.setNothingToRecord(lessonId: l.lessonId, on: true, today: ISODay.string(.now))
                                        }
                                        model.refreshOpen()
                                    }
                                    .buttonStyle(.bordered)
                                    .accessibilityLabel("Nichts einzutragen, \(l.courseLabel), \(ISODay.short(l.date))")
                                }
                            }
                        } header: {
                            courseHeader("Stunden ohne Eintrag", g.id)
                        } footer: {
                            if g.id == unrecordedGroups.last?.id {
                                Text("Stunden der letzten sieben Tage ohne Eindruck, Fehlen oder Vermerk. NoKuS speichert nur Abweichungen – war nichts Besonderes, hake die Stunde ab.")
                            }
                        }
                    }
                    if !o.courseBook.isEmpty {
                        Section {
                            ForEach(o.courseBook, id: \.lessonId) { l in
                                HStack {
                                    lessonLine(l)
                                    Spacer()
                                    TopicField(app: model, lessonId: l.lessonId, initial: "") { model.refreshOpen() }
                                        .frame(maxWidth: 280)
                                    Button("Leer lassen") {
                                        model.perform {
                                            try $0.setNoTopic(lessonId: l.lessonId, on: true, today: ISODay.string(.now))
                                        }
                                        model.refreshOpen()
                                    }
                                    .buttonStyle(.bordered)
                                }
                            }
                        } header: {
                            Text("Kursbuch fehlt")
                        } footer: {
                            Text("Stunden dieses Halbjahres ohne Thema. Themen aus deinen Stundenentwürfen werden beim Abgleich übernommen. „Leer lassen“ hakt eine Stunde ohne Thema ab, z. B. eine Klassenarbeit.")
                        }
                    }
                    Section {
                    } footer: {
                        Text("NoKuS prüft nur und setzt nichts selbst. Fehlende Quartalsnoten erscheinen zwei Wochen vor dem Quartalsende, der Halbjahresabschluss drei Wochen vor dem Notenschluss. Alles andere prüfst du jederzeit oben mit „Quartal oder Halbjahr prüfen“.")
                    }
                }
            } else if celebrate {
                HalfClosedView()
            } else {
                // Alles liegt auf oder über der Linie: die Marke, ruhig in text-3
                ContentUnavailableView {
                    Label {
                        Text("Nichts offen")
                    } icon: {
                        NoKuSMark().frame(width: 56).foregroundStyle(Theme.text3)
                    }
                } description: {
                    Text("Keine Fristen, kein Nachschreiben, keine Stunde ohne Eintrag.")
                }
            }
        }
        .navigationTitle("Offen")
        .toolbar {
            if model.schoolYear != nil, !model.courses.isEmpty {
                ToolbarItem(placement: .primaryAction) {
                    Button { showPeriod = true } label: {
                        Label("Quartal oder Halbjahr prüfen", systemImage: "checklist")
                    }
                    .labelStyle(.titleAndIcon)
                }
            }
        }
        .sheet(isPresented: $showPeriod) {
            ClosingPeriodSheet(app: model) { c, i in
                // Erst nach dem Schließen des Blatts zur Lerngruppe wechseln
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { onOpen(c, i) }
            }
        }
        .onAppear {
            monitor.refresh()
            model.refreshOpen()
            trackClosing()
        }
        .onChange(of: model.openCount) { trackClosing() }
    }

    /// Halbjahresabschluss im Blick behalten: Stand er einmal unter „Offen“ und ist jetzt alles erledigt,
    /// zeigt die Seite einmal je Halbjahr „Halbjahr abgeschlossen“ (DESIGN.md, Bewegung).
    private func trackClosing() {
        guard let o = model.openOverview, let y = model.schoolYear else { return }
        if let c = o.closing.first {
            closingPending = "\(y.id)-\(c.half)"
            closingUntil = o.closing.map(\.gradeClose).max() ?? c.gradeClose
        } else if o.open == 0, o.errors.isEmpty, !closingPending.isEmpty,
                  closingPending.hasPrefix(y.id), closingPending != closingCelebrated,
                  // Verschwand der Abschluss nur, weil das Halbjahr endete, gibt es nichts zu würdigen
                  stillInWindow {
            closingCelebrated = closingPending
            celebrate = true
        }
    }

    /// Bis zwei Wochen nach dem spätesten Notenschluss (Standard: Halbjahresende)
    private var stillInWindow: Bool {
        guard let close = ISODay.date(closingUntil),
              let end = Calendar.current.date(byAdding: .day, value: 14, to: close) else { return false }
        return Date.now <= end
    }

    private func lessonLine(_ l: OpenLessonInfo, showCourse: Bool = true) -> some View {
        HStack(spacing: 6) {
            if showCourse {
                SubjectDot(color: model.color(forCourse: l.courseLabel))
                Text(l.courseLabel)
                Text("· \(ISODay.short(l.date)) · \(Labels.periods(l.periods)) Std.")
                    .font(.subheadline).foregroundStyle(Theme.text2)
            } else {
                Text(ISODay.short(l.date)).monospacedDigit()
                Text("· \(Labels.periods(l.periods)) Std.")
                    .font(.subheadline).foregroundStyle(Theme.text2)
            }
        }
    }

    /// Abschnittskopf „Bereich · Lerngruppe“ mit Fachfarbe statt der Lerngruppe in jeder Zeile
    private func courseHeader(_ title: String, _ course: String) -> some View {
        HStack(spacing: 6) {
            SubjectDot(color: model.color(forCourse: course))
            Text("\(title) · \(course)")
        }
    }

    private var berlin: Calendar {
        var c = Calendar(identifier: .gregorian)
        c.timeZone = TimeZone(identifier: "Europe/Berlin") ?? .current
        return c
    }

    /// „seit 3 Tagen überfällig“ aus der Frist (beide Tage als Mitternacht Europe/Berlin)
    private func overdueText(_ due: String) -> String {
        guard let d = ISODay.date(due), let today = ISODay.date(ISODay.string(.now)),
              let n = berlin.dateComponents([.day], from: d, to: today).day, n > 0 else {
            return "überfällig"
        }
        return n == 1 ? "seit 1 Tag überfällig" : "seit \(n) Tagen überfällig"
    }

    private func openLesson(_ l: OpenLessonInfo) {
        model.openLessonRequest = .init(lesson: l.lessonId, date: l.date)
    }
}

/// Zeilen einer Lerngruppe, Lerngruppen in der Reihenfolge ihres ersten Auftretens
private struct CourseGroup<Item>: Identifiable {
    let id: String
    var items: [Item]

    static func make(_ items: [Item], _ course: (Item) -> String) -> [CourseGroup<Item>] {
        var groups: [CourseGroup<Item>] = []
        for i in items {
            let c = course(i)
            if let n = groups.firstIndex(where: { $0.id == c }) {
                groups[n].items.append(i)
            } else {
                groups.append(CourseGroup(id: c, items: [i]))
            }
        }
        return groups
    }
}

/// Name als kleiner Chip (Nachschreiben)
private struct NameChip: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.footnote)
            .foregroundStyle(Theme.text2)
            .padding(.horizontal, 7).padding(.vertical, 3)
            .background(Theme.sunk, in: RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Theme.lineStrong, lineWidth: 1))
    }
}

/// Einfacher Zeilenumbruch für Chips: von links nach rechts, neue Reihe, wenn die Breite nicht reicht
private struct FlowLayout: SwiftUI.Layout {
    var spacing: CGFloat = 4

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = arrange(width: proposal.width ?? .infinity, subviews: subviews)
        let height = rows.last.map { $0.y + $0.height } ?? 0
        let width = rows.map(\.width).max() ?? 0
        return CGSize(width: proposal.width ?? width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let rows = arrange(width: bounds.width, subviews: subviews)
        for row in rows {
            var x = bounds.minX
            for index in row.indices {
                let size = subviews[index].sizeThatFits(.unspecified)
                subviews[index].place(at: CGPoint(x: x, y: bounds.minY + row.y),
                                      proposal: ProposedViewSize(size))
                x += size.width + spacing
            }
        }
    }

    private struct Row {
        var indices: [Int] = []
        var y: CGFloat = 0
        var width: CGFloat = 0
        var height: CGFloat = 0
    }

    private func arrange(width maxWidth: CGFloat, subviews: Subviews) -> [Row] {
        var rows: [Row] = []
        var current = Row()
        for index in subviews.indices {
            let size = subviews[index].sizeThatFits(.unspecified)
            let needed = current.indices.isEmpty ? size.width : current.width + spacing + size.width
            if !current.indices.isEmpty && needed > maxWidth {
                rows.append(current)
                current = Row(y: current.y + current.height + spacing)
            }
            current.width = current.indices.isEmpty ? size.width : current.width + spacing + size.width
            current.height = max(current.height, size.height)
            current.indices.append(index)
        }
        if !current.indices.isEmpty { rows.append(current) }
        return rows
    }
}

/// Thema einer Stunde von Hand (Kursbuch in NoKuS). Sichert beim Bestätigen oder Verlassen.
struct TopicField: View {
    let app: AppModel
    let lessonId: String
    let initial: String
    var saved: () -> Void = {}
    @State private var text = ""
    @State private var last = ""
    @FocusState private var focused: Bool

    var body: some View {
        TextField("Thema", text: $text)
            .textFieldStyle(.roundedBorder)
            .focused($focused)
            .submitLabel(.done)
            .onSubmit(save)
            .onChange(of: focused) { if !focused { save() } }
            .onAppear {
                text = initial
                last = initial
            }
    }

    private func save() {
        guard text.trimmingCharacters(in: .whitespaces) != last.trimmingCharacters(in: .whitespaces) else { return }
        last = text
        app.perform { try $0.setTopic(lessonId: lessonId, topic: text) }
        saved()
    }
}

/// „Mehr … → Abschluss prüfen …“ im Notenbuch: Prüfliste dieser Lerngruppe, jederzeit.
struct ClosingCheckSheet: View {
    let model: GradebookModel
    let onOpen: (ClosingItemInfo) -> Void
    @State private var check: ClosingCourseInfo?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                if let c = check {
                    ClosingSections(app: model.app, course: c, showTitle: false,
                                    onOpen: { i in
                                        dismiss()
                                        onOpen(i)
                                    },
                                    changed: load)
                }
                if let m = model.app.message { Text(m).foregroundStyle(Theme.neg) }
            }
            // Namen mit fehlenden Noten, Fehlzeiten und Vermerken (Audit X-cce4c78629)
            .privacyGuarded(model.app, "Die Abschlussprüfung")
            .navigationTitle("Abschluss prüfen · \(model.course.label), \(model.half). Halbjahr")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
            .onAppear(perform: load)
        }
    }

    private func load() {
        check = model.app.perform {
            try $0.closingCheck(courseId: model.course.id, half: model.half, today: ISODay.string(.now))
        }
        model.app.refreshOpen()
    }
}
