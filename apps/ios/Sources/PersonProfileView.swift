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
    @State private var monitor = PrivacyMonitor()
    @Environment(\.dismiss) private var dismiss

    private static let values = ["++", "+", "o", "-", "--"]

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
            .navigationTitle(profile.map { "\($0.firstName) \($0.lastName)" } ?? "")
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
                GradeChart(points: p.gradePoints, areas: p.areas, total: p.total, shown: grade)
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
                        }
                    } else {
                        Button { editing = i } label: {
                            HStack(alignment: .firstTextBaseline) {
                                Text(ISODay.short(i.date)).frame(width: 96, alignment: .leading)
                                Text(Theme.glyph(i.value)).font(.body.monospaced().bold()).frame(width: 36)
                                Text(i.comment).foregroundStyle(.secondary).lineLimit(2)
                                Spacer()
                                Image(systemName: "chevron.right").font(.caption).foregroundStyle(Theme.text3)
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
                ForEach(Array(p.scores.enumerated()), id: \.offset) { _, s in
                    HStack {
                        VStack(alignment: .leading) {
                            Text(s.title)
                            Text("\(ISODay.short(s.date)) · \(s.detail)").font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Text(s.value == "nachschreiben" || s.value == "befreit" ? s.value : Theme.glyph(s.value))
                            .font(.body.monospacedDigit().bold())
                    }
                }
            }
            if !p.absences.isEmpty {
                Section("Fehlzeiten") {
                    ForEach(Array(p.absences.enumerated()), id: \.offset) { _, a in
                        HStack {
                            Text("\(ISODay.short(a.date)) · \(a.start) · \(a.periods) Std.")
                            Spacer()
                            Text(ExcusedLabels.text(a.excused)).foregroundStyle(.secondary)
                        }
                    }
                }
            }
            if !p.marks.isEmpty {
                Section("HA und Material") {
                    ForEach(Array(p.marks.enumerated()), id: \.offset) { _, m in
                        LabeledContent(ISODay.short(m.date), value: MarkLabels.text(m.kind))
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
        return Grid(alignment: .leading, horizontalSpacing: 24, verticalSpacing: 10) {
            GridRow {
                fact("Vorschlag", p.proposal.map { "\(grade($0))\(p.proposalAlternative.map { " / \(grade($0))" } ?? "")" } ?? "–",
                     sub: p.total?.display)
                fact("Note", p.setGrade.map(grade) ?? "–")
                fact("Eindrücke", p.impressions.isEmpty ? "keine" : "\(p.impressions.count)",
                     sub: dist.isEmpty ? nil : dist.joined(separator: " "))
            }
            GridRow {
                fact("Fehlzeiten", p.absenceTotal == 0 ? "keine" : "\(p.absenceTotal) Std.",
                     sub: p.absenceTotal == 0 ? nil
                        : "entsch. \(p.absenceExcused) · unentsch. \(p.absenceUnexcused)\(p.absenceOpen > 0 ? " · offen \(p.absenceOpen)" : "")")
                fact("HA fehlt", "\(hw)")
                fact("Material fehlt", "\(mat)")
            }
            if let code {
                GridRow {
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
    @Environment(\.dismiss) private var dismiss

    var body: some View {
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
    @Environment(\.dismiss) private var dismiss

    var body: some View {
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
                date = draft.date
                text = draft.text
                follow = draft.followUp != nil
                followDate = draft.followUp ?? Calendar.current.date(byAdding: .day, value: 14, to: .now) ?? .now
            }
        }
        .presentationDetents([.medium, .large])
    }
}
