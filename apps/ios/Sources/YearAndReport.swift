import SwiftUI

// MARK: - Jahresnote (Sek I, EF)

/// Jahresnote: Regler „Anteil 2. Halbjahr“ (1/2 bis 2/3, einmal festlegen), Vorschlag je Person,
/// Jahresnote setzen. Die Norm steht im Wortlaut daneben.
struct YearGradeSheet: View {
    let app: AppModel
    let course: CourseInfo
    @State private var overview: YearOverviewInfo?
    @State private var share: Double = 0.6
    @State private var editing: YearRowInfo?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            PrivacyGuard(app: app, what: "Die Jahresnotenliste") {
            Form {
                if let o = overview {
                    if !o.applicable {
                        Text("In der Qualifikationsphase gilt das Halbjahresprinzip (§ 13 Abs. 1 APO-GOSt): jedes Kurshalbjahr hat seine eigene Note, eine Jahresnote gibt es nicht.")
                    } else {
                        Section {
                            Text(o.normTitle).font(.footnote.weight(.semibold))
                            Text(o.normText).font(.footnote)
                            if o.usesShare {
                                Text("Die Gewichtung ist deine pädagogische Entscheidung. Die Vorschrift nennt kein Verhältnis.")
                                    .font(.footnote.weight(.medium))
                            } else {
                                Text("Vorschlag aus allen Leistungen beider Halbjahre. Tippe eine Zeile an, um die Rechnung zu sehen.")
                                    .font(.footnote.weight(.medium))
                            }
                        }
                        if o.usesShare {
                        Section {
                            HStack {
                                Text("Anteil 2. Halbjahr")
                                Spacer()
                                Text("\(Int((share * 100).rounded())) %").monospacedDigit().bold()
                            }
                            shareBar
                            Slider(value: $share, in: o.minShare...(2.0 / 3.0))
                            Button(o.share == nil ? "Anteil festlegen" : "Anteil ändern") {
                                app.perform { try $0.setYearShare(courseId: course.id, share: share, today: ISODay.string(.now)) }
                                refresh()
                            }
                            .bold()
                            if let on = o.shareSetOn, let s = o.share {
                                Text("Festgelegt: \(Int((s * 100).rounded())) % am \(ISODay.short(on)). Der Rest ist die gesetzte Halbjahresnote, nicht ihr Vorschlag.")
                                    .font(.footnote).foregroundStyle(.secondary)
                            }
                        } footer: {
                            Text(o.minShare > 0.5
                                 ? "Das 2. Halbjahr muss stärker zählen, deshalb mindestens \(Int((o.minShare * 100).rounded())) %; über 2/3 würde das 1. Halbjahr kaum noch berücksichtigt (eigene Auslegung als Leitplanke)."
                                 : "Unter 1/2 wäre das 2. Halbjahr nicht mehr Grundlage, über 2/3 würde das 1. Halbjahr kaum noch berücksichtigt (eigene Auslegung als Leitplanke).")
                        }
                        }
                        Section {
                            ForEach(o.rows, id: \.personId) { r in
                                Button { editing = r } label: { YearRowView(row: r) }
                            }
                        } header: {
                            Text("Jahresnoten")
                        } footer: {
                            if o.rows.contains(where: { !$0.half2IsSet && $0.half2 != nil }) {
                                Text("≈ beim 2. Halbjahr: noch keine gesetzte Note, es zählt der Vorschlag.")
                            }
                        }
                    }
                }
                if let m = app.message { Text(m).foregroundStyle(Theme.neg) }
            }
            }
            .navigationTitle("Jahresnote · \(course.label)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
            .onAppear(perform: refresh)
            .sheet(item: Binding(get: { editing.map { YearRowBox(row: $0) } }, set: { editing = $0?.row }), onDismiss: refresh) { box in
                YearGradeEditor(app: app, course: course, row: box.row,
                                share: overview.flatMap { $0.usesShare ? $0.share : nil })
            }
        }
    }

    /// Anteile der Halbjahre am Regler: 1. Hj. heller, 2. Hj. volle Akzentfarbe
    private var shareBar: some View {
        let p2 = Int((share * 100).rounded())
        let p1 = 100 - p2
        return VStack(alignment: .leading, spacing: 6) {
            SegmentBar(parts: [.init(value: Double(p1), color: Tone.accent(2)),
                               .init(value: Double(p2), color: Tone.accent(0))])
            HStack {
                Text("1. Hj.")
                Spacer()
                Text("2. Hj.")
            }
            .font(.footnote)
            .foregroundStyle(Theme.text2)
            Text("\(Pct.text(Double(p1))) · \(Pct.text(Double(p2)))")
                .font(.footnote.monospacedDigit())
                .foregroundStyle(Theme.text3)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("1. Halbjahr \(Pct.text(Double(p1))), 2. Halbjahr \(Pct.text(Double(p2)))")
    }

    private func refresh() {
        overview = app.perform { try $0.yearOverview(courseId: course.id, today: ISODay.string(.now)) }
        if let s = overview?.share { share = s }
        if let m = overview?.minShare, share < m { share = m }
    }
}

private struct YearRowBox: Identifiable {
    let row: YearRowInfo
    var id: String { row.personId }
}

/// Eine Zeile der Jahresnotenliste in festen Spalten:
/// Name | 1. Hj. → 2. Hj. | ≈ Vorschlag | Jahresnote (leer: gestrichelter Platz)
private struct YearRowView: View {
    let row: YearRowInfo

    var body: some View {
        HStack(spacing: 10) {
            Text("\(row.lastName), \(row.firstName)")
                .foregroundStyle(.primary)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 4) {
                glyph(row.half1, proposal: false)
                    .frame(minWidth: 30, alignment: .trailing)
                Image(systemName: "arrow.right")
                    .font(.caption2)
                    .foregroundStyle(Theme.text3)
                    .accessibilityHidden(true)
                glyph(row.half2, proposal: !row.half2IsSet)
                    .frame(minWidth: 44, alignment: .leading)
            }
            .font(.callout.monospaced())
            Group {
                if let p = row.proposal {
                    Text("≈ " + Theme.glyph(p)).foregroundStyle(Theme.text3)
                } else {
                    Text("–").foregroundStyle(Theme.text3)
                }
            }
            .font(.callout.monospaced())
            .frame(minWidth: 44, alignment: .leading)
            Group {
                if let y = row.yearGrade {
                    Text(Theme.glyph(y))
                        .font(.body.monospaced().weight(.semibold))
                        .foregroundStyle(.primary)
                } else {
                    RoundedRectangle(cornerRadius: 5)
                        .strokeBorder(Theme.lineStrong, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                        .frame(width: 34, height: 22)
                }
            }
            .frame(minWidth: 40, alignment: .trailing)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilityText)
    }

    /// `proposal`: 2. Halbjahr noch ohne gesetzte Note, es zählt der Vorschlag → „≈ 2+“ wie überall
    @ViewBuilder private func glyph(_ v: String?, proposal: Bool) -> some View {
        if let v {
            Text((proposal ? "≈\u{00A0}" : "") + Theme.glyph(v))
                .foregroundStyle(proposal ? Theme.text3 : Theme.text2)
        } else {
            Text("–").foregroundStyle(Theme.text3)
        }
    }

    private var accessibilityText: String {
        var parts = ["\(row.firstName) \(row.lastName)",
                     "1. Halbjahr \(row.half1.map(Theme.spoken) ?? "keine Note")",
                     "2. Halbjahr \(row.half2.map(Theme.spoken) ?? "keine Note")" + (row.half2IsSet || row.half2 == nil ? "" : ", Vorschlag")]
        if let p = row.proposal { parts.append("Vorschlag \(Theme.spoken(p))") }
        parts.append(row.yearGrade.map { "Jahresnote \(Theme.spoken($0))" } ?? "Jahresnote noch nicht gesetzt")
        return parts.joined(separator: ", ")
    }
}

private struct YearGradeEditor: View {
    let app: AppModel
    let course: CourseInfo
    let row: YearRowInfo
    /// festgelegter Anteil 2. Halbjahr (0…1), nil ohne Regler oder noch nicht festgelegt
    let share: Double?
    @State private var value = ""
    @State private var showFormula = false
    @State private var loaded = false
    @Environment(\.dismiss) private var dismiss

    // Liegt über der Jahresnotenliste, außerhalb von deren Schutz (Audit X-b759ed9384)
    var body: some View { content.privacyGuarded(app, "Die Jahresnote") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                Section("So wurde gerechnet") {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text("Vorschlag").font(.subheadline).foregroundStyle(Theme.text3)
                        Spacer()
                        Text(row.proposal.map(Theme.glyph) ?? "–")
                            .font(.title2.monospaced().weight(.semibold))
                        if let alt = row.proposalAlternative {
                            Text("/ " + Theme.glyph(alt))
                                .font(.body.monospaced())
                                .foregroundStyle(Theme.text2)
                        }
                    }
                    .accessibilityElement(children: .combine)
                    halfRow("1. Halbjahr", weight: share.map { Double(100 - Int(($0 * 100).rounded())) }, value: row.half1, tone: 2)
                    halfRow("2. Halbjahr", weight: share.map { Double(Int(($0 * 100).rounded())) }, value: row.half2, tone: 0)
                    if let s = share {
                        let p2 = Int((s * 100).rounded())
                        VStack(alignment: .leading, spacing: 6) {
                            SegmentBar(parts: [.init(value: Double(100 - p2), color: Tone.accent(2)),
                                               .init(value: Double(p2), color: Tone.accent(0))])
                            Text("So viel zählt jedes Halbjahr an der Jahresnote")
                                .font(.footnote).foregroundStyle(Theme.text3)
                        }
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel("1. Halbjahr \(Pct.text(Double(100 - p2))), 2. Halbjahr \(Pct.text(Double(p2)))")
                    }
                    if !row.half2IsSet {
                        Text("2. Halbjahr: noch keine gesetzte Note, es zählt der Vorschlag.")
                            .font(.footnote).foregroundStyle(Theme.text2)
                    }
                    if !row.explanation.isEmpty {
                        DisclosureGroup("Rechnung zeigen", isExpanded: $showFormula) {
                            ForEach(row.explanation, id: \.self) { ExplanationLine(line: $0) }
                        }
                    }
                }
                Section {
                    if let p = row.proposal {
                        HStack {
                            Text("Vorschlag").foregroundStyle(.secondary)
                            Spacer()
                            Button(Theme.glyph(p)) { value = p }.buttonStyle(.bordered)
                                .accessibilityLabel("Vorschlag \(Theme.spoken(p)) übernehmen")
                            if let alt = row.proposalAlternative {
                                Button(Theme.glyph(alt)) { value = alt }.buttonStyle(.bordered)
                                    .accessibilityLabel("Alternative \(Theme.spoken(alt)) übernehmen")
                            }
                        }
                    }
                    GradeKeypad(points: false, selected: value) { value = $0 }
                        .padding(.vertical, 4)
                    Button("Jahresnote setzen") {
                        if app.perform({ try $0.setYearGrade(courseId: course.id, personId: row.personId, value: value) }) != nil { dismiss() }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(value.isEmpty)
                    if row.yearGrade != nil {
                        Button("Entfernen", role: .destructive) {
                            if app.perform({ try $0.setYearGrade(courseId: course.id, personId: row.personId, value: nil) }) != nil { dismiss() }
                        }
                    }
                    if let m = app.message { Text(m).foregroundStyle(Theme.neg) }
                } footer: {
                    Text("Die Note setzt du (VV 21.1.2 APO-S I). Gespeichert wird nur die gesetzte Jahresnote.")
                }
            }
            .navigationTitle("\(row.firstName) \(row.lastName)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } } }
            .onAppear {
                // nur einmal: nach dem Sichtschutz bleibt die Eingabe erhalten
                guard !loaded else { return }
                loaded = true
                value = row.yearGrade ?? ""
            }
        }
    }

    /// Halbjahreszeile wie im Rechenweg: Tonquadrat, Name, Gewicht (in Prozent), Note
    private func halfRow(_ label: String, weight: Double?, value: String?, tone: Int) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if weight != nil {
                    RoundedRectangle(cornerRadius: 2)
                        .fill(Tone.accent(tone))
                        .frame(width: 8, height: 8)
                        .alignmentGuide(.firstTextBaseline) { $0[.bottom] }
                }
                Text(label)
            }
            Spacer(minLength: 8)
            if let w = weight {
                Text(Pct.text(w))
                    .font(.subheadline.monospacedDigit())
                    .foregroundStyle(Theme.text3)
            }
            Group {
                if let v = value {
                    Text(Theme.glyph(v)).monospaced()
                } else {
                    Text("–").foregroundStyle(Theme.text3)
                }
            }
            .frame(minWidth: 40, alignment: .trailing)
        }
        .accessibilityElement(children: .combine)
    }
}

// MARK: - Auskunft je Person

/// Auskunft je Person als PDF (§ 120 Abs. 9 SchulG, Art. 15 DSGVO).
enum PersonReportPDF {
    @MainActor
    static func make(_ r: PersonReportInfo) -> URL? {
        var lines: [(String, Bool)] = [] // (Text, fett)
        func add(_ s: String, bold: Bool = false) { lines.append((s, bold)) }
        add("Mitglied der Lerngruppe seit \(ISODay.short(r.memberFrom))\(r.memberTo.map { " bis \(ISODay.short($0))" } ?? "")"
            + r.pauses.map { ", nicht dabei vom \(ISODay.short($0.start)) bis \(ISODay.short($0.end))" }.joined())
        if let y = r.yearGrade { add("Jahresnote: \(Theme.glyph(y))", bold: true) }
        for w in r.warnings { add(w) }
        for h in r.halves {
            add("")
            add("\(h.half). Halbjahr (\(ISODay.short(h.start)) – \(ISODay.short(h.end)))", bold: true)
            if let g = h.setGrade { add("Gesetzte Note: \(Theme.glyph(g))") }
            for p in h.partGrades { add("\(partName(p.part, half: h.half)): \(Theme.glyph(p.value))") }
            if let f = h.feedbackGiven { add("Rückmeldung zum Leistungsstand gegeben am \(ISODay.short(f))") }
            add("Leistungen:", bold: true)
            if h.scores.isEmpty { add("  keine") }
            for s in h.scores { add("  \(ISODay.short(s.date))  \(s.title) (\(s.detail)): \(Theme.glyph(s.value))") }
            add("Eindrücke aus dem Unterricht (\(h.impressions.count)):", bold: true)
            if h.impressions.isEmpty { add("  keine") }
            for i in h.impressions {
                add("  \(ISODay.short(i.date))  \(Theme.glyph(i.value))\(i.detail.isEmpty ? "" : " – \(i.detail)")")
            }
            add("Fehlzeiten: \(h.absenceTotal) Stunden (entschuldigt \(h.absenceExcused), unentschuldigt \(h.absenceUnexcused), offen \(h.absenceOpen))", bold: true)
            for a in h.absences {
                add("  \(ISODay.short(a.date)) \(a.start)  \(a.periods) Std.  \(ExcusedLabels.text(a.excused))")
            }
        }
        if !r.notes.isEmpty {
            add("")
            add("Gesprächsnotizen:", bold: true)
            for n in r.notes {
                add("  \(ISODay.short(n.date))\(n.fromCourse.isEmpty ? "" : " (aus \(n.fromCourse))")  \(n.text)")
            }
        }
        if !r.checks.isEmpty {
            add("")
            add("Häkchen:", bold: true)
            for c in r.checks { add("  \(c)") }
        }
        if !r.extra.isEmpty {
            add("")
            add("Weitere gespeicherte Angaben:", bold: true)
            for e in r.extra { add("  \(e)") }
        }
        let perPage = 46
        let chunks = stride(from: 0, to: max(lines.count, 1), by: perPage).map {
            Array(lines[$0..<min($0 + perPage, lines.count)])
        }
        let title = "\(r.firstName) \(r.lastName) · \(r.courseLabel)"
        let pages = chunks.enumerated().map { i, chunk in
            ReportPage(title: title, lines: chunk, page: i + 1, pages: chunks.count)
        }
        // Ohne Namen im Dateinamen (C-Punkt, zweite Runde): Dateinamen landen in Mail-Betreffzeilen,
        // Dateien-Verläufen und Cloud-Listen; der Name steht im Dokument selbst
        return Export.pdf(name: "Auskunft \(r.courseLabel) \(ISODay.string(.now)).pdf", size: Export.a4, pages: pages)
    }

    static func partName(_ p: String, half: UInt8) -> String {
        switch p {
        case "note_q1": "Quartalsnote \(half == 1 ? 1 : 3). Quartal"
        case "note_q2": "Quartalsnote \(half == 1 ? 2 : 4). Quartal"
        case "somi_q1": "Teilnote SoMi \(half == 1 ? 1 : 3). Quartal"
        case "somi_q2": "Teilnote SoMi \(half == 1 ? 2 : 4). Quartal"
        case "klausur": "Teilnote Klausuren (KG)"
        default: "Teilnote SoMi Halbjahr"
        }
    }
}

private struct ReportPage: View {
    let title: String
    let lines: [(String, Bool)]
    let page: Int
    let pages: Int

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            if page == 1 {
                Text("Auskunft über gespeicherte Daten").font(.system(size: 18, weight: .bold))
                Text(title).font(.system(size: 13))
                Text("nach § 120 Abs. 9 SchulG NRW und Art. 15 DSGVO · Stand \(Date.now.formatted(date: .numeric, time: .omitted))")
                    .font(.system(size: 9)).foregroundStyle(.gray)
                    .padding(.bottom, 8)
            } else {
                Text(title).font(.system(size: 10, weight: .semibold)).padding(.bottom, 6)
            }
            ForEach(Array(lines.enumerated()), id: \.offset) { _, l in
                Text(l.0).font(.system(size: 10, weight: l.1 ? .semibold : .regular)).lineLimit(2)
            }
            Spacer()
            HStack(spacing: 6) {
                PDFMark()
                Text("Erstellt mit NoKuS. Eindrücke sind Beobachtungen der Lehrkraft, keine Noten.")
                Spacer()
                Text("Seite \(page) von \(pages)")
            }
            .font(.system(size: 8)).foregroundStyle(.gray)
        }
        .foregroundStyle(.black)
        .padding(40)
    }
}

/// Knopf für die Auskunft (erzeugt das PDF und bietet es zum Teilen an).
struct PersonReportButton: View {
    let app: AppModel
    let courseId: String
    let personId: String
    @State private var file: URL?

    var body: some View {
        Group {
            // Im Sichtschutz nicht teilen: Mail und Dateien zeigen eine Vorschau mit Namen und
            // Noten (wie die Notenliste, Sicherheitsprüfung 14.12.2026, M4)
            if app.privacyOn {
                Label("Teilen ist während des Sichtschutzes aus", systemImage: "eye.slash")
                    .foregroundStyle(.secondary)
            } else if let file {
                ShareLink(item: file, preview: Export.preview(file)) { Label("Auskunft teilen", systemImage: "square.and.arrow.up") }
            } else {
                Button {
                    if let r = app.perform({ try $0.personReport(courseId: courseId, personId: personId) }) {
                        file = PersonReportPDF.make(r)
                    }
                } label: {
                    Label("Auskunft als PDF (§ 120 Abs. 9 SchulG)", systemImage: "doc.text")
                }
            }
        }
        .onDisappear { if let file { try? FileManager.default.removeItem(at: file) } }
    }
}
