import SwiftUI

// „Offen“ (20 Konzept/Offen.md) mit der Abschluss-Prüfliste (20 Konzept/Abschluss-Prüfliste.md):
// Halbjahresabschluss ab drei Wochen vor dem Notenschluss, „Abschluss prüfen …“ jederzeit im
// Notenbuch. Alles kommt aus dem Kern (openOverview / closingCheck), hier wird nur angezeigt.

enum ClosingText {
    static func title(_ c: ClosingCourseInfo) -> String { "\(c.courseLabel) · \(c.half). Halbjahr" }

    static func close(_ c: ClosingCourseInfo) -> String {
        let day = ISODay.date(c.gradeClose)?
            .formatted(.dateTime.day(.twoDigits).month(.twoDigits).year().locale(Locale(identifier: "de_DE")))
            ?? c.gradeClose
        return "Notenschluss \(day)" + (c.gradeCloseSet ? "" : " (14 Tage vor Halbjahresende)")
    }

    static func who(_ i: ClosingItemInfo) -> String {
        i.personId == nil ? "Lerngruppe" : "\(i.lastName), \(i.firstName)"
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

    var body: some View {
        let must = course.items.filter { !$0.isCheck }
        let check = course.items.filter(\.isCheck)
        Section {
            if must.isEmpty {
                Text("Alles, was das Zeugnis braucht, ist erledigt.").foregroundStyle(Theme.text2)
            }
            ForEach(Array(must.enumerated()), id: \.offset) { _, i in
                HStack {
                    line(i)
                    Spacer()
                    Button("Öffnen") { onOpen(i) }.buttonStyle(.borderless)
                }
            }
        } header: {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 8) {
                    Text(showTitle ? ClosingText.title(course) : ClosingText.close(course))
                    Text(course.open > 0 ? "\(course.open) offen" : "alles erledigt")
                        .font(.caption.weight(.semibold))
                        .padding(.horizontal, 6).padding(.vertical, 1)
                        .background(Theme.accentSoft, in: Capsule())
                        .foregroundStyle(Theme.accent)
                }
                if showTitle {
                    Text(ClosingText.close(course)).textCase(nil).font(.caption).foregroundStyle(Theme.text3)
                }
            }
        }
        if !check.isEmpty {
            Section("Prüfen") {
                ForEach(Array(check.enumerated()), id: \.offset) { _, i in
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
        }
    }

    private func line(_ i: ClosingItemInfo) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(ClosingText.who(i))
            Text(Theme.glyph(i.detail)).font(.subheadline).foregroundStyle(Theme.text2)
        }
    }
}

/// „Offen“ in der Seitenleiste (20 Konzept/Offen.md): Fristen · Wiedervorlage · Halbjahresabschluss · Häkchen ·
/// Nachschreiben · Stunden ohne Eintrag · Kursbuch fehlt.
struct OpenListView: View {
    @Bindable var model: AppModel
    /// Punkt des Halbjahresabschlusses öffnen
    let onOpen: (ClosingCourseInfo, ClosingItemInfo) -> Void
    /// Nachschreiben: Notenbuch der Lerngruppe im Halbjahr der Leistung
    let onMakeup: (MakeupGroupInfo) -> Void
    @State private var monitor = PrivacyMonitor()
    /// „<Schuljahr>-<Halbjahr>“, dessen Abschluss zuletzt unter „Offen“ stand bzw. schon gewürdigt wurde
    @AppStorage("closingPending") private var closingPending = ""
    @AppStorage("closingCelebrated") private var closingCelebrated = ""
    @AppStorage("closingUntil") private var closingUntil = ""
    @State private var celebrate = false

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
                                    .foregroundStyle(.red)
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
                    if !o.followUps.isEmpty {
                        Section {
                            ForEach(o.followUps, id: \.noteId) { f in
                                HStack(alignment: .top) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text("\(f.lastName), \(f.firstName)").bold()
                                        Text("\(f.courseLabel) · Notiz vom \(ISODay.short(f.date))")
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
                            Text("Wiedervorlage")
                        } footer: {
                            Text("Gesprächsnotizen mit Wiedervorlage. „Erledigt“ nimmt nur die Wiedervorlage weg, die Notiz bleibt im Profil.")
                        }
                    }
                    ForEach(o.closing, id: \.courseId) { c in
                        ClosingSections(app: model, course: c, showTitle: true,
                                        onOpen: { onOpen(c, $0) }, changed: { model.refreshOpen() })
                    }
                    if !o.makeups.isEmpty {
                        Section("Nachschreiben") {
                            ForEach(o.makeups, id: \.assessmentId) { m in
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text("\(m.assessmentLabel) · \(m.courseLabel) · \(ISODay.short(m.date))")
                                        Text(m.persons.map { "\($0.lastName), \($0.firstName)" }.joined(separator: " · "))
                                            .font(.subheadline).foregroundStyle(Theme.text2)
                                    }
                                    Spacer()
                                    Button("Öffnen") { onMakeup(m) }.buttonStyle(.borderless)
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
                                }
                            }
                        } header: {
                            Text("Häkchen · \(l.label) · \(l.courseLabel) · Frist \(ISODay.short(l.due))")
                        }
                    }
                    if !o.unrecorded.isEmpty {
                        Section {
                            ForEach(o.unrecorded, id: \.lessonId) { l in
                                HStack {
                                    lessonLine(l)
                                    Spacer()
                                    Button("Öffnen") { openLesson(l) }.buttonStyle(.borderless)
                                    Button("Nichts einzutragen") {
                                        model.perform {
                                            try $0.setNothingToRecord(lessonId: l.lessonId, on: true, today: ISODay.string(.now))
                                        }
                                        model.refreshOpen()
                                    }
                                    .buttonStyle(.bordered)
                                }
                            }
                        } header: {
                            Text("Stunden ohne Eintrag")
                        } footer: {
                            Text("Stunden der letzten sieben Tage ohne Eindruck, Fehlen oder Vermerk. NoKuS speichert nur Abweichungen – war nichts Besonderes, hake die Stunde ab.")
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
                        Text("NoKuS prüft nur und setzt nichts selbst. Der Halbjahresabschluss erscheint drei Wochen vor dem Notenschluss und verschwindet mit dem Halbjahresende.")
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

    private func lessonLine(_ l: OpenLessonInfo) -> some View {
        HStack(spacing: 6) {
            SubjectDot(color: model.color(forCourse: l.courseLabel))
            Text(l.courseLabel)
            Text("· \(ISODay.short(l.date)) · \(Labels.periods(l.periods)) Std.")
                .font(.subheadline).foregroundStyle(Theme.text2)
        }
    }

    private func openLesson(_ l: OpenLessonInfo) {
        model.openLessonRequest = .init(lesson: l.lessonId, date: l.date)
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
