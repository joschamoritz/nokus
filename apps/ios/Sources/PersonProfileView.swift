import SwiftUI

// Personenprofil (20 Konzept/Personenprofil, Startansicht, Bundesländer.md): alles zu einer Person
// im gewählten Halbjahr – für Notenbesprechung und Elternsprechtag. Eindrücke lassen sich hier
// nachträglich ändern; „Gesprächsansicht“ blendet Kommentare und Gesprächsnotizen aus.

enum MarkLabels {
    static func text(_ kind: String) -> String {
        switch kind {
        case "homework_missing": "HA fehlt"
        case "material_missing": "Material fehlt"
        default: kind
        }
    }
}

struct PersonProfileView: View {
    let app: AppModel
    let courseId: String
    let personId: String
    let half: UInt8
    var points = false
    /// Vorher im Halbjahr in anderen Lerngruppen (Kurswechsel): Noten zum Nachsehen
    var earlier: [EarlierInfo] = []

    @State private var profile: PersonProfileInfo?
    /// Dauerkürzel (nur mit eingeschaltetem Modul; leer = noch nicht vergeben)
    @State private var code: String?
    @State private var talk = false
    @State private var editing: ProfileImpressionInfo?
    @State private var editingNote: NoteDraft?
    /// App-weiter Bildschirmwächter (M3)
    private var monitor: PrivacyMonitor { app.privacy }
    @Environment(\.dismiss) private var dismiss

    private static let values = ["++", "+", "o", "-", "--"]

    private var title: String {
        guard !(app.privacyManual || monitor.screenShared), let p = profile else { return "" }
        return "\(p.firstName) \(p.lastName)"
    }

    var body: some View {
        NavigationStack {
            Group {
                if app.privacyManual || monitor.screenShared {
                    ContentUnavailableView("Sichtschutz an", systemImage: "eye.slash",
                                           description: Text("Das Profil ist verborgen."))
                } else if let p = profile {
                    content(p)
                } else {
                    ProgressView()
                }
            }
            // Titel außerhalb der Sichtschutz-Weiche: Name dort ebenfalls verbergen (Audit F-4eacf11bb1)
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Toggle(isOn: $talk) { Label("Gesprächsansicht", systemImage: "person.2") }
                        .toggleStyle(.button)
                        .accessibilityHint(Text("Blendet Kommentare und Gesprächsnotizen aus"))
                }
                ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } }
            }
            .onAppear(perform: load)
            .sheet(item: $editing, onDismiss: load) { i in
                ImpressionEditSheet(app: app, personId: personId, impression: i)
            }
            .sheet(item: $editingNote, onDismiss: load) { n in
                NoteEditSheet(app: app, courseId: courseId, personId: personId, draft: n)
            }
        }
    }

    private func load() {
        profile = app.perform {
            try $0.personProfile(courseId: courseId, personId: personId, half: half, today: ISODay.string(.now))
        }
        app.refreshOpen()
        if app.pseudonymsOn {
            let list = app.perform { try $0.courseCodes(courseId: courseId, today: ISODay.string(.now)) }
            code = list?.entries.first(where: { $0.personId == personId })?.long ?? ""
        } else {
            code = nil
        }
    }

    private func grade(_ v: String) -> String { points ? "\(v) P" : Theme.glyph(v) }

    @ViewBuilder
    private func content(_ p: PersonProfileInfo) -> some View {
        List {
            Section {
                summary(p)
            } header: {
                Text("\(p.courseLabel) · \(p.half). Halbjahr (\(ISODay.short(p.start)) – \(ISODay.short(p.end)))")
            }
            // Kurswechsel: Noten aus der alten Lerngruppe, nicht verrechnet
            ForEach(earlier, id: \.courseId) { e in
                Section {
                    if let g = e.grade {
                        LabeledContent("Note dort", value: grade(g))
                    }
                    ForEach(Array(e.entries.enumerated()), id: \.offset) { _, x in
                        LabeledContent("\(x.label) · \(ISODay.short(x.date))", value: x.value)
                    }
                    if e.grade == nil && e.entries.isEmpty {
                        Text("Dort noch keine Noten.").foregroundStyle(.secondary)
                    }
                } header: {
                    Text("Vorher in \(e.courseLabel) (bis \(ISODay.short(e.left)))")
                } footer: {
                    Text("Nicht verrechnet: Die Note hier bildest du selbst, z. B. über eine gesetzte Note.")
                }
            }
            if !p.impressions.isEmpty {
                Section("Eindrücke im Verlauf") {
                    ImpressionChart(impressions: p.impressions)
                }
            }
            Section("Leistungen im Verlauf") {
                GradeChart(points: p.gradePoints, areas: p.areas, total: p.total, shown: grade, pointsScale: points)
            }
            Section {
                if p.impressions.isEmpty {
                    Text("Noch keine Eindrücke in diesem Halbjahr.").foregroundStyle(.secondary)
                }
                ForEach(p.impressions, id: \.lessonId) { i in
                    if talk {
                        HStack {
                            Text(ISODay.short(i.date))
                            Spacer()
                            Text(Theme.glyph(i.value)).font(.body.monospaced().bold())
                                .accessibilityLabel("Eindruck \(Theme.spoken(i.value))")
                        }
                        .accessibilityElement(children: .combine)
                    } else {
                        Button { editing = i } label: {
                            HStack(alignment: .firstTextBaseline) {
                                Text(ISODay.short(i.date)).frame(minWidth: 96, alignment: .leading)
                                Text(Theme.glyph(i.value)).font(.body.monospaced().bold()).frame(minWidth: 36)
                                    .accessibilityLabel("Eindruck \(Theme.spoken(i.value))")
                                Text(i.comment).foregroundStyle(.secondary).lineLimit(2)
                                Spacer()
                                Image(systemName: "chevron.right").font(.caption).foregroundStyle(Theme.text3)
                                    .accessibilityHidden(true)
                            }
                        }
                        .foregroundStyle(.primary)
                    }
                }
            } header: {
                Text("Eindrücke")
            } footer: {
                if !talk && !p.impressions.isEmpty {
                    Text("Antippen ändert Wert oder Kommentar. Der Vorschlag rechnet sofort neu.")
                }
            }
            Section("Leistungen") {
                if p.scores.isEmpty { Text("Keine Leistungen.").foregroundStyle(.secondary) }
                // Nach Bereich gruppiert (Reihenfolge des ersten Auftretens), Einzelleistungen eingerückt
                ForEach(Array(Self.scoreGroups(p.scores).enumerated()), id: \.offset) { _, g in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Text(g.area).font(.body.weight(.semibold))
                            Spacer(minLength: 8)
                            if let a = p.areas.first(where: { $0.label == g.area }) {
                                Text(a.display).font(.subheadline.monospacedDigit()).foregroundStyle(Theme.text3)
                                Text(grade(a.grade)).font(.body.monospaced().weight(.semibold))
                            }
                        }
                        .accessibilityElement(children: .combine)
                        ForEach(Array(g.items.enumerated()), id: \.offset) { _, item in
                            scoreRow(item)
                        }
                    }
                    .padding(.vertical, 2)
                }
            }
            if !p.absences.isEmpty {
                Section("Fehlzeiten") {
                    ForEach(Array(p.absences.enumerated()), id: \.offset) { _, a in
                        HStack {
                            Text("\(ISODay.short(a.date)) · \(a.start) · \(a.periods) Std.")
                            Spacer()
                            StatusPill(text: ExcusedLabels.text(a.excused), kind: Self.excusedKind(a.excused))
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            }
            if !p.marks.isEmpty {
                Section("HA und Material") {
                    let kinds = Self.markKinds(p.marks)
                    HStack(spacing: 6) {
                        ForEach(kinds, id: \.kind) { k in
                            StatusPill(text: "\(MarkLabels.text(k.kind)) \(k.dates.count)×", kind: .neg)
                        }
                    }
                    ForEach(kinds, id: \.kind) { k in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(MarkLabels.text(k.kind)).font(.subheadline)
                            Text(k.dates.map { ISODay.short($0) }.joined(separator: ", "))
                                .font(.footnote.monospacedDigit())
                                .foregroundStyle(Theme.text2)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            }
            if !p.warnings.isEmpty {
                Section("Fristen und Vermerke") {
                    ForEach(p.warnings, id: \.self) { Text($0) }
                }
            }
            if !talk {
                Section {
                    Button {
                        editingNote = NoteDraft(id: nil, date: .now, text: "")
                    } label: {
                        Label("Gesprächsnotiz hinzufügen", systemImage: "plus")
                    }
                    ForEach(p.notes, id: \.id) { n in
                        Button {
                            editingNote = NoteDraft(id: n.id, date: ISODay.date(n.date) ?? .now, text: n.text,
                                                    followUp: n.followUp.isEmpty ? nil : ISODay.date(n.followUp))
                        } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(ISODay.short(n.date)
                                     + (n.followUp.isEmpty ? "" : " · Wiedervorlage \(ISODay.short(n.followUp))")
                                     + (n.fromCourse.isEmpty ? "" : " · aus \(n.fromCourse)"))
                                    .font(.caption).foregroundStyle(.secondary)
                                Text(n.text)
                            }
                        }
                        .foregroundStyle(.primary)
                        // Aus der früheren Lerngruppe (Kurswechsel): nur lesen, bearbeiten dort
                        .disabled(!n.fromCourse.isEmpty)
                    }
                    .onDelete { idx in
                        for i in idx where p.notes[i].fromCourse.isEmpty {
                            app.perform { try $0.deletePersonNote(noteId: p.notes[i].id) }
                        }
                        load()
                    }
                } header: {
                    Text("Gesprächsnotizen")
                } footer: {
                    Text("Notizen sind Personendaten: Sie stehen in der Auskunft je Person und werden mit der Löschfrist gelöscht. Mit Wiedervorlage erscheint eine Notiz ab dem Tag unter „Offen“; gelöschte Notizen bleiben 30 Tage im Papierkorb (Einstellungen).")
                }
            }
        }
    }

    private func summary(_ p: PersonProfileInfo) -> some View {
        let dist = Self.values.compactMap { v -> String? in
            let n = p.impressions.filter { $0.value == v }.count
            return n > 0 ? "\(n)× \(Theme.glyph(v))" : nil
        }
        let hw = p.marks.filter { $0.kind == "homework_missing" }.count
        let mat = p.marks.filter { $0.kind == "material_missing" }.count
        let proposalFact = fact("Vorschlag", p.proposal.map { "\(grade($0))\(p.proposalAlternative.map { " / \(grade($0))" } ?? "")" } ?? "–",
                                sub: p.total.map { "Schnitt \($0.display)" })
        let quarters = p.quarterGrades.map { "\($0.quarter). Q. \(grade($0.value))" }.joined(separator: " · ")
        let gradeFact = fact("Note", p.setGrade.map(grade) ?? "–", sub: quarters.isEmpty ? nil : quarters)
        let impressionFact = fact("Eindrücke", p.impressions.isEmpty ? "keine" : "\(p.impressions.count)",
                                  sub: dist.isEmpty ? nil : dist.joined(separator: " "))
        let absence = absenceFact(p)
        let hwFact = fact("HA fehlt", "\(hw)")
        let matFact = fact("Material fehlt", "\(mat)")
        // Passt das dreispaltige Raster bei großer Schrift nicht, stehen die Angaben untereinander
        return ViewThatFits(in: .horizontal) {
            Grid(alignment: .leading, horizontalSpacing: 24, verticalSpacing: 10) {
                GridRow {
                    proposalFact
                    gradeFact
                    impressionFact
                }
                GridRow {
                    absence
                    hwFact
                    matFact
                }
                if let code {
                    GridRow {
                        fact("Dauerkürzel", code.isEmpty ? "–" : code, sub: code.isEmpty ? "noch nicht vergeben" : nil)
                    }
                }
            }
            VStack(alignment: .leading, spacing: 10) {
                proposalFact
                gradeFact
                impressionFact
                absence
                hwFact
                matFact
                if let code {
                    fact("Dauerkürzel", code.isEmpty ? "–" : code, sub: code.isEmpty ? "noch nicht vergeben" : nil)
                }
            }
        }
        .padding(.vertical, 4)
    }

    private func fact(_ label: String, _ value: String, sub: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.caption).foregroundStyle(.secondary)
            Text(value).font(.title3.monospacedDigit().weight(.semibold))
            if let sub { Text(sub).font(.caption).foregroundStyle(.secondary) }
        }
    }

    /// Fehlzeiten: Summe, darunter ein Balken entschuldigt · unentschuldigt · offen mit Legende
    private func absenceFact(_ p: PersonProfileInfo) -> some View {
        let all: [AbsencePart] = [
            AbsencePart(count: Int(p.absenceExcused), color: Theme.pos, label: "entschuldigt"),
            AbsencePart(count: Int(p.absenceUnexcused), color: Theme.neg, label: "unentschuldigt"),
            AbsencePart(count: Int(p.absenceOpen), color: Theme.late, label: "offen"),
        ]
        let parts = all.filter { $0.count > 0 }
        return VStack(alignment: .leading, spacing: 4) {
            Text("Fehlzeiten").font(.caption).foregroundStyle(.secondary)
            Text(p.absenceTotal == 0 ? "keine" : "\(p.absenceTotal) Std.")
                .font(.title3.monospacedDigit().weight(.semibold))
            if p.absenceTotal > 0 && !parts.isEmpty {
                SegmentBar(parts: parts.map { SegmentBar.Part(value: Double($0.count), color: $0.color) }, height: 6)
                    .frame(width: 140)
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 10) {
                        ForEach(parts, id: \.label) { x in
                            LegendItem(color: x.color, text: "\(x.count) \(x.label)")
                        }
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(parts, id: \.label) { x in
                            LegendItem(color: x.color, text: "\(x.count) \(x.label)")
                        }
                    }
                }
            }
        }
        .accessibilityElement(children: .combine)
    }

    /// Eine Einzelleistung, eingerückt unter ihrem Bereich
    private func scoreRow(_ item: ScoreItem) -> some View {
        let s = item.line
        let status = s.value == "nachschreiben" || s.value == "befreit"
        return HStack(alignment: .firstTextBaseline, spacing: 8) {
            VStack(alignment: .leading, spacing: 1) {
                Text(s.title).strikethrough(!item.counts)
                Text(item.counts ? ISODay.short(s.date) : "\(ISODay.short(s.date)) · zählt nicht")
                    .font(.footnote).foregroundStyle(Theme.text3)
            }
            Spacer(minLength: 8)
            if status {
                Text(s.value).font(.footnote).foregroundStyle(Theme.text3)
            } else {
                Text(Theme.glyph(s.value)).font(.body.monospaced())
            }
        }
        .font(.subheadline)
        .foregroundStyle(item.counts ? Color.primary : Theme.text3)
        .padding(.leading, 14)
        .accessibilityElement(children: .combine)
    }

    struct ScoreItem {
        let line: ReportLineInfo
        let counts: Bool
    }

    struct ScoreGroup {
        let area: String
        var items: [ScoreItem]
    }

    /// `detail` ist der Bereich oder „<Bereich> (zählt nicht)“ (core, score_line_info)
    static func scoreGroups(_ scores: [ReportLineInfo]) -> [ScoreGroup] {
        let suffix = " (zählt nicht)"
        var groups: [ScoreGroup] = []
        for s in scores {
            let counts = !s.detail.hasSuffix(suffix)
            let area = counts ? s.detail : String(s.detail.dropLast(suffix.count))
            let item = ScoreItem(line: s, counts: counts)
            if let i = groups.firstIndex(where: { $0.area == area }) {
                groups[i].items.append(item)
            } else {
                groups.append(ScoreGroup(area: area, items: [item]))
            }
        }
        return groups
    }

    static func excusedKind(_ s: String) -> StatusPill.Kind {
        switch s {
        case "yes": .pos
        case "no": .neg
        default: .late
        }
    }

    /// HA und Material je Art mit Daten, chronologisch; Arten in fester Reihenfolge
    static func markKinds(_ marks: [ProfileMarkInfo]) -> [MarkKind] {
        var order: [String] = ["homework_missing", "material_missing"]
        for m in marks where !order.contains(m.kind) { order.append(m.kind) }
        return order.compactMap { k -> MarkKind? in
            let dates = marks.filter { $0.kind == k }.map { $0.date }.sorted()
            return dates.isEmpty ? nil : MarkKind(kind: k, dates: dates)
        }
    }

    struct MarkKind {
        let kind: String
        let dates: [String]
    }

    struct AbsencePart {
        let count: Int
        let color: Color
        let label: String
    }
}

extension ProfileImpressionInfo: Identifiable {
    public var id: String { lessonId }
}

/// Einen Eindruck nachträglich ändern oder löschen.
private struct ImpressionEditSheet: View {
    let app: AppModel
    let personId: String
    let impression: ProfileImpressionInfo
    @State private var value = ""
    @State private var comment = ""
    @State private var loaded = false
    @Environment(\.dismiss) private var dismiss

    // Liegt über dem Profil, außerhalb von dessen Sichtschutz: eigener Schutz (Audit F-89041a06c9)
    var body: some View { content.privacyGuarded(app, "Der Eindruck") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                Section {
                    Picker("Eindruck", selection: $value) {
                        ForEach(["++", "+", "o", "-", "--"], id: \.self) { Text(Theme.glyph($0)).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    TextField("Kommentar", text: $comment, axis: .vertical)
                } header: {
                    Text(ISODay.short(impression.date))
                }
                Section {
                    Button("Eindruck löschen", role: .destructive) {
                        app.perform { try $0.setImpression(lessonId: impression.lessonId, personId: personId, value: nil, comment: nil) }
                        if app.message == nil { dismiss() }
                    }
                }
            }
            .navigationTitle("Eindruck ändern")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") {
                        app.perform {
                            try $0.setImpression(lessonId: impression.lessonId, personId: personId, value: value, comment: comment)
                        }
                        if app.message == nil { dismiss() }
                    }
                }
            }
            .onAppear {
                // nur einmal: nach dem Sichtschutz bleibt Ungesichertes erhalten
                guard !loaded else { return }
                loaded = true
                value = impression.value
                comment = impression.comment
            }
        }
        .presentationDetents([.medium])
    }
}

struct NoteDraft: Identifiable {
    var id: String?
    var date: Date
    var text: String
    /// Wiedervorlage (nil = keine)
    var followUp: Date? = nil
}

/// Gesprächsnotiz anlegen oder ändern; leerer Text löscht sie.
private struct NoteEditSheet: View {
    let app: AppModel
    let courseId: String
    let personId: String
    let draft: NoteDraft
    @State private var date = Date.now
    @State private var text = ""
    @State private var follow = false
    @State private var followDate = Date.now
    @State private var loaded = false
    @Environment(\.dismiss) private var dismiss

    // Liegt über dem Profil, außerhalb von dessen Sichtschutz: eigener Schutz (Audit F-89041a06c9)
    var body: some View { content.privacyGuarded(app, "Die Gesprächsnotiz") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                DatePicker("Datum", selection: $date, displayedComponents: .date)
                    .environment(\.locale, Locale(identifier: "de_DE"))
                Section {
                    TextField("z. B. Elternsprechtag: besprochen, vereinbart …", text: $text, axis: .vertical)
                        .lineLimit(4...12)
                } footer: {
                    Text("Nur, was für Unterricht und Leistung nötig ist. Keine Gesundheitsdaten oder Diagnosen.")
                }
                Section {
                    Toggle("Wiedervorlage", isOn: $follow)
                    if follow {
                        DatePicker("ab", selection: $followDate, displayedComponents: .date)
                            .environment(\.locale, Locale(identifier: "de_DE"))
                    }
                } footer: {
                    Text("Ab diesem Tag steht die Notiz unter „Offen“, bis du sie dort als erledigt markierst.")
                }
                if draft.id != nil {
                    Button("Notiz löschen", role: .destructive) {
                        if let id = draft.id { app.perform { try $0.deletePersonNote(noteId: id) } }
                        dismiss()
                    }
                }
            }
            .navigationTitle(draft.id == nil ? "Gesprächsnotiz" : "Notiz ändern")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") {
                        let saved = app.perform {
                            try $0.savePersonNote(noteId: draft.id, courseId: courseId, personId: personId,
                                                  day: ISODay.string(date), text: text)
                        }
                        if let saved, let id = saved {
                            let day: String? = follow ? ISODay.string(followDate) : nil
                            app.perform { try $0.setNoteFollowUp(noteId: id, day: day) }
                        }
                        app.refreshOpen()
                        if app.message == nil { dismiss() }
                    }
                    .disabled(draft.id == nil && text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .onAppear {
                // nur einmal: nach dem Sichtschutz bleibt Ungesichertes erhalten
                guard !loaded else { return }
                loaded = true
                date = draft.date
                text = draft.text
                follow = draft.followUp != nil
                followDate = draft.followUp ?? Calendar.current.date(byAdding: .day, value: 14, to: .now) ?? .now
            }
        }
        .presentationDetents([.medium, .large])
    }
}
