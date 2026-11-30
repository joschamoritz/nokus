import Observation
import SwiftUI

/// Zustand eines geöffneten Notenbuchs (Lerngruppe + Halbjahr).
@MainActor
@Observable
final class GradebookModel {
    let app: AppModel
    let course: CourseInfo
    var half: UInt8
    /// 0 = Halbjahr, 1/2 = Quartal darin
    var part: UInt8 = 0
    private(set) var book: GradeBookInfo?
    private(set) var periods: PeriodsInfo?

    var quartersAvailable: Bool { periods?.q1End != nil }

    init(app: AppModel, course: CourseInfo) {
        self.app = app
        self.course = course
        half = 1
        reload()
        // Nach dem Ende des 1. Halbjahres gleich das 2. zeigen
        if let b = book, ISODay.string(.now) > b.end {
            half = 2
            reload()
        }
    }

    func reload() {
        periods = app.perform { try $0.periods(courseId: course.id) }
        if !quartersAvailable { part = 0 }
        book = app.perform { try $0.gradebook(courseId: course.id, half: half, part: part, today: ISODay.string(.now)) }
    }

    // Abgeleitete Strukturen

    var topNodes: [GradeNodeInfo] { children(of: nil) }

    func children(of parent: String?) -> [GradeNodeInfo] {
        (book?.nodes ?? []).filter { $0.parent == parent }.sorted { $0.position < $1.position }
    }

    /// Leistungsbereiche in Baumreihenfolge
    var assessmentNodes: [GradeNodeInfo] {
        func walk(_ p: String?) -> [GradeNodeInfo] {
            children(of: p).flatMap { n in n.kind == "group" ? walk(n.id) : (n.kind == "assessments" ? [n] : []) }
        }
        return walk(nil)
    }

    /// Spalten: Leistungen gruppiert nach Bereich
    var columns: [(node: GradeNodeInfo, assessment: AssessmentInfo)] {
        assessmentNodes.flatMap { n in
            (book?.assessments ?? []).filter { $0.nodeId == n.id }.map { (n, $0) }
        }
    }

    func score(_ row: GradeRowInfo, _ a: AssessmentInfo) -> ScoreInfo? {
        row.scores.first { $0.assessmentId == a.id }
    }

    func nodeValue(_ row: GradeRowInfo, _ node: GradeNodeInfo) -> NodeValueInfo? {
        row.nodeValues.first { $0.nodeId == node.id }
    }

    // Aktionen

    func setScore(_ a: AssessmentInfo, person: String, raw: String, status: String = "value") -> Bool {
        let ok = app.perform { try $0.setScore(assessmentId: a.id, personId: person, raw: raw, status: status) } != nil
        if ok { reload() }
        return ok
    }

    /// Oberstufe: SoMi-Teilnote für Noten42 (So1/So2/SoG)
    var isOberstufe: Bool { book?.template.hasPrefix("oberstufe") ?? false }

    /// Teilnote der aktuellen Ansicht; im Zusatzkurs ist die Halbjahres-SoMi die Kursnote (keine eigene Spalte).
    var partKey: String? {
        guard isOberstufe else { return nil }
        switch part {
        case 1: return "somi_q1"
        case 2: return "somi_q2"
        default: return book?.template == "oberstufe_schriftlich" ? "somi" : nil
        }
    }

    var partTitle: String {
        switch part {
        case 1: return "SoMi \(half == 1 ? 1 : 3). Q."
        case 2: return "SoMi \(half == 1 ? 2 : 4). Q."
        default: return "SoMi Hj."
        }
    }

    func partGrade(_ r: GradeRowInfo) -> String? {
        guard let k = partKey else { return nil }
        return r.partGrades.first { $0.part == k }?.value
    }

    /// Vorschlag für die SoMi-Teilnote aus dem Zwischenergebnis „Sonstige Mitarbeit“ (Punkte, gerundet).
    func partProposal(_ r: GradeRowInfo) -> String? {
        guard let node = topNodes.first(where: { $0.label.contains("Sonstige") }) ?? topNodes.last,
              let disp = nodeValue(r, node)?.display else { return nil }
        let num = disp.replacingOccurrences(of: " P", with: "").replacingOccurrences(of: ",", with: ".")
        return Double(num).map { String(Int($0.rounded())) }
    }

    func setPartGrade(person: String, value: String?) -> Bool {
        guard let k = partKey else { return false }
        let ok = app.perform { try $0.setPartGrade(courseId: course.id, half: half, part: k, personId: person, value: value) } != nil
        if ok { reload() }
        return ok
    }

    func setGrade(person: String, value: String?) {
        app.perform { try $0.setGrade(courseId: course.id, half: half, personId: person, value: value) }
        reload()
    }

    func addAssessment(node: String, label: String, day: Date, scale: String) -> String? {
        let id = app.perform { try $0.addAssessment(nodeId: node, label: label, day: ISODay.string(day), scale: scale) }
        reload()
        return id
    }

    func updateAssessment(_ a: AssessmentInfo, label: String, day: Date, counts: Bool) {
        app.perform { try $0.updateAssessment(assessmentId: a.id, label: label, day: ISODay.string(day), counts: counts) }
        reload()
    }

    func deleteAssessment(_ a: AssessmentInfo) {
        app.perform { try $0.deleteAssessment(assessmentId: a.id) }
        reload()
    }

    func setWeight(_ n: GradeNodeInfo, _ w: Double) {
        app.perform { try $0.setNodeWeight(nodeId: n.id, weight: w) }
        reload()
    }

    func setMethod(_ n: GradeNodeInfo, dropWorst: Bool) {
        app.perform { try $0.setNodeMethod(nodeId: n.id, method: dropWorst ? "mean_drop_worst" : "mean") }
        reload()
    }

    func setCurve(kind: String, dampen: Bool, develop: Bool, minCount: UInt32) {
        app.perform { try $0.setCurve(courseId: course.id, half: half, kind: kind, dampenOutliers: dampen, develop: develop, minCount: minCount) }
        reload()
    }

    func applyTemplate(_ t: String) {
        app.perform { try $0.applyTemplate(courseId: course.id, half: half, template: t) }
        reload()
    }
}

enum GradeLabels {
    static func template(_ t: String) -> String {
        switch t {
        case "deutsch_sek1": "Deutsch Sek I"
        case "geschichte_sek1": "Geschichte Sek I"
        case "oberstufe_schriftlich": "Oberstufe schriftlich"
        case "oberstufe_muendlich": "Oberstufe mündlich / Zusatzkurs"
        default: t
        }
    }
    static func scale(_ s: String) -> String {
        switch s {
        case "points": "Punkte 0–15"
        case "percent": "Prozent (Notenschlüssel)"
        default: "Noten mit Tendenz"
        }
    }
    static func weight(_ w: Double) -> String {
        w.rounded() == w ? "\(Int(w)) %" : String(format: "%.1f %%", w).replacingOccurrences(of: ".", with: ",")
    }
    static func score(_ s: ScoreInfo?) -> String {
        guard let s else { return "" }
        switch s.status {
        case "makeup_pending": return "nachschr."
        case "exempt": return "befreit"
        default: return Theme.glyph(s.raw)
        }
    }
}

// MARK: - Ansicht

/// Notenbuch (Notenbuch.md, Abschnitt 3): Baum links, Tabelle rechts, Namensspalte fest.
struct GradebookView: View {
    @State private var model: GradebookModel
    @State private var entry: EntryTarget?
    @State private var explain: GradeRowInfo?
    @State private var editColumn: AssessmentInfo?
    @State private var adding = false
    @State private var settings = false
    @State private var importing = false
    @State private var showTree = false
    @State private var exportList = false
    @State private var partEntry: GradeRowInfo?
    @State private var noten42 = false
    @State private var monitor = PrivacyMonitor()
    @State private var showMembers = false
    @State private var showAbsences = false
    @State private var showYear = false
    @State private var showPeriods = false

    struct EntryTarget: Identifiable {
        let assessment: AssessmentInfo
        var personIndex: Int
        var id: String { assessment.id }
    }

    init(app: AppModel, course: CourseInfo) {
        _model = State(initialValue: GradebookModel(app: app, course: course))
    }

    private let rowHeight: CGFloat = 46
    private let nameWidth: CGFloat = 190
    private let colWidth: CGFloat = 76

    var body: some View {
        VStack(spacing: 0) {
            if model.quartersAvailable {
                Picker("Zeitraum", selection: Binding(get: { model.part }, set: { model.part = $0; model.reload() })) {
                    Text("\(model.half == 1 ? 1 : 3). Quartal").tag(UInt8(1))
                    Text("\(model.half == 1 ? 2 : 4). Quartal").tag(UInt8(2))
                    Text("Halbjahr").tag(UInt8(0))
                }
                .pickerStyle(.segmented)
                .frame(maxWidth: 420)
                .padding(.vertical, 8)
                if model.part != 0, let b = model.book {
                    Text("Zwischenstand \(ISODay.short(b.start)) – \(ISODay.short(b.end)): nur Eindrücke und Leistungen aus diesem Quartal")
                        .font(.footnote).foregroundStyle(Theme.text2).padding(.bottom, 6)
                }
            }
            if model.app.privacyManual || monitor.screenShared {
                ContentUnavailableView {
                    Label("Sichtschutz an", systemImage: "eye.slash")
                } description: {
                    Text(monitor.screenShared ? "Der Bildschirm wird geteilt. Das Notenbuch bleibt verborgen." : "Das Notenbuch ist verborgen.")
                } actions: {
                    if model.app.privacyManual && !monitor.screenShared {
                        Button("Sichtschutz beenden") { model.app.privacyManual = false }.buttonStyle(.borderedProminent)
                    }
                }
            } else if let book = model.book, !book.rows.isEmpty {
                table(book)
            } else {
                ContentUnavailableView {
                    Label("Noch keine Personen", systemImage: "person.2")
                } description: {
                    Text("Füge die Namensliste ein oder lies sie aus Noten42 oder einem Screenshot.")
                } actions: {
                    Button("Namen hinzufügen") { importing = true }.buttonStyle(.borderedProminent)
                }
            }
        }
        .navigationTitle(model.course.label)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                Picker("Halbjahr", selection: Binding(get: { model.half }, set: { model.half = $0; model.reload() })) {
                    Text("1. Halbjahr").tag(UInt8(1))
                    Text("2. Halbjahr").tag(UInt8(2))
                }
                .pickerStyle(.segmented)
                .frame(width: 260)
            }
            ToolbarItemGroup(placement: .primaryAction) {
                Button { adding = true } label: { Label("Leistung", systemImage: "plus") }
                Menu {
                    Section("Notenbuch") {
                        Button { showTree = true } label: { Label("Notenbaum und Gewichte …", systemImage: "list.bullet.indent") }
                        Button { settings = true } label: { Label("Kennlinie und Vorlage …", systemImage: "slider.horizontal.3") }
                        Button { exportList = true } label: { Label("Notenliste exportieren …", systemImage: "square.and.arrow.up") }
                        if model.isOberstufe {
                            Button { noten42 = true } label: { Label("Noten42-Datei füllen …", systemImage: "doc.badge.arrow.up") }
                        }
                    }
                    Section("Lerngruppe") {
                        Button { showMembers = true } label: { Label("Personen …", systemImage: "person.2") }
                        Button { showAbsences = true } label: { Label("Fehlzeiten …", systemImage: "person.fill.xmark") }
                        if !model.isOberstufe {
                            Button { showYear = true } label: { Label("Jahresnote …", systemImage: "calendar.badge.checkmark") }
                        }
                        Button { importing = true } label: { Label("Namen hinzufügen …", systemImage: "person.badge.plus") }
                        Button { showPeriods = true } label: { Label("Zeiträume dieser Lerngruppe …", systemImage: "calendar") }
                    }
                } label: {
                    Label("Kurseinstellungen", systemImage: "ellipsis.circle")
                }
            }
        }
        .safeAreaInset(edge: .bottom) {
            if let m = model.app.message {
                Text(m).font(.callout).foregroundStyle(Theme.neg)
                    .padding().frame(maxWidth: .infinity, alignment: .leading).background(.bar)
            }
        }
        .sheet(item: $entry) { target in
            ScoreEntrySheet(model: model, target: target)
        }
        .sheet(item: Binding(get: { explain.map { IdentifiedRow(row: $0) } }, set: { explain = $0?.row })) { item in
            ExplanationSheet(model: model, personId: item.row.personId)
        }
        .sheet(item: $editColumn) { a in
            AssessmentEditor(model: model, assessment: a)
        }
        .sheet(isPresented: $showTree) { TreeSheet(model: model) }
        .sheet(isPresented: $showYear) { YearGradeSheet(app: model.app, course: model.course) }
        .sheet(isPresented: $showAbsences) {
            if let b = model.book {
                AbsencesSheet(app: model.app, course: model.course, start: b.start, end: b.end,
                              title: "\(model.course.label) · \(ISODay.short(b.start)) – \(ISODay.short(b.end))")
            }
        }
        .sheet(isPresented: $exportList) { GradeListExportSheet(model: model) }
        .sheet(isPresented: $noten42) { Noten42ExportSheet(model: model) }
        .sheet(item: Binding(get: { partEntry.map { IdentifiedRow(row: $0) } }, set: { partEntry = $0?.row })) { box in
            PartGradeSheet(model: model, personId: box.row.personId)
        }
        .sheet(isPresented: $showMembers, onDismiss: { model.reload() }) {
            MembersSheet(app: model.app, course: model.course)
        }
        .sheet(isPresented: $showPeriods, onDismiss: { model.reload() }) {
            CoursePeriodsSheet(app: model.app, course: model.course)
        }
        .sheet(isPresented: $adding) { AddAssessmentSheet(model: model) }
        .sheet(isPresented: $settings) { GradebookSettings(model: model) }
        .sheet(isPresented: $importing, onDismiss: { model.reload() }) {
            NamesImportView(model: model.app, course: model.course)
        }
    }

    // MARK: Tabelle

    private func table(_ book: GradeBookInfo) -> some View {
        let cols = model.columns
        let impNode = book.nodes.first { $0.kind == "impressions" }
        return ScrollView(.vertical) {
            HStack(alignment: .top, spacing: 0) {
                // feste Namensspalte
                VStack(spacing: 0) {
                    headerCell("Name", width: nameWidth, alignment: .leading)
                    ForEach(book.rows, id: \.personId) { r in
                        Text("\(r.lastName), \(r.firstName)")
                            .font(.body).lineLimit(1)
                            .frame(width: nameWidth - 16, height: rowHeight, alignment: .leading)
                            .padding(.horizontal, 8)
                            .overlay(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
                    }
                }
                .background(Color(uiColor: .systemBackground))
                Divider()
                ScrollView(.horizontal) {
                    VStack(spacing: 0) {
                        // Kopfzeile
                        HStack(spacing: 0) {
                            if impNode != nil { headerCell("Eindrücke", width: 170) }
                            ForEach(cols, id: \.assessment.id) { c in
                                Button { editColumn = c.assessment } label: {
                                    VStack(spacing: 1) {
                                        Text(c.assessment.label).font(.footnote.weight(.semibold))
                                            .strikethrough(!c.assessment.counts).lineLimit(1)
                                        Text(c.node.label).font(.caption2).foregroundStyle(Theme.text3).lineLimit(1)
                                    }
                                    .frame(width: colWidth, height: 44)
                                }
                                .foregroundStyle(.primary)
                            }
                            ForEach(model.topNodes, id: \.id) { n in headerCell("Σ \(n.label)", width: 96) }
                            headerCell("Vorschlag", width: 104)
                            if model.partKey != nil { headerCell(model.partTitle, width: 90) }
                            if model.part == 0 { headerCell("Note", width: 80) }
                        }
                        .background(Theme.sunk)
                        ForEach(Array(book.rows.enumerated()), id: \.element.personId) { idx, r in
                            HStack(spacing: 0) {
                                if impNode != nil {
                                    HStack(spacing: 6) {
                                        DotTrack(history: r.impressions, maxDots: 12).frame(width: 96, height: 26)
                                        Text(r.impressionDisplay ?? "–").font(.footnote.monospacedDigit())
                                            .foregroundStyle(Theme.text2)
                                        if r.impressionsBelowThreshold {
                                            Text("!").font(.footnote.bold()).foregroundStyle(Theme.late)
                                        }
                                    }
                                    .frame(width: 170, height: rowHeight)
                                }
                                ForEach(cols, id: \.assessment.id) { c in
                                    let s = model.score(r, c.assessment)
                                    Button { entry = EntryTarget(assessment: c.assessment, personIndex: idx) } label: {
                                        Text(GradeLabels.score(s))
                                            .font(s?.status == "value" ? .body.monospacedDigit().weight(.medium) : .caption)
                                            .foregroundStyle(s?.status == "value" ? Color.primary : Theme.text3)
                                            .frame(width: colWidth, height: rowHeight)
                                            .background(c.assessment.counts ? Color.clear : Theme.sunk)
                                    }
                                    .foregroundStyle(.primary)
                                }
                                ForEach(model.topNodes, id: \.id) { n in
                                    let v = model.nodeValue(r, n)
                                    Button { explain = r } label: {
                                        Text(v?.display ?? "–").font(.footnote.monospacedDigit())
                                            .foregroundStyle(Theme.text2)
                                            .frame(width: 96, height: rowHeight)
                                    }
                                }
                                Button { explain = r } label: {
                                    HStack(spacing: 2) {
                                        Text(r.proposal.map { "≈ \(Theme.glyph($0))" } ?? "–")
                                        if let alt = r.proposalAlternative { Text("/ \(Theme.glyph(alt))") }
                                        if r.uncertain { Text("!").bold().foregroundStyle(Theme.late) }
                                    }
                                    .font(.callout.monospacedDigit())
                                    .foregroundStyle(Theme.text2)
                                    .frame(width: 104, height: rowHeight)
                                }
                                if model.partKey != nil {
                                    Button { partEntry = r } label: {
                                        Text(model.partGrade(r) ?? "")
                                            .font(.body.monospacedDigit().bold())
                                            .frame(width: 56, height: 32)
                                            .overlay(RoundedRectangle(cornerRadius: 6).stroke(
                                                model.partGrade(r) == nil ? Theme.lineStrong : Color.clear,
                                                style: StrokeStyle(lineWidth: 1, dash: [3, 3])))
                                            .frame(width: 90, height: rowHeight)
                                    }
                                    .foregroundStyle(.primary)
                                }
                                if model.part == 0 {
                                Button { explain = r } label: {
                                    Text(r.setGrade.map(Theme.glyph) ?? "")
                                        .font(.body.monospacedDigit().bold())
                                        .frame(width: 56, height: 32)
                                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(
                                            r.setGrade == nil ? Theme.lineStrong : Color.clear,
                                            style: StrokeStyle(lineWidth: 1, dash: [3, 3])))
                                        .frame(width: 80, height: rowHeight)
                                }
                                .foregroundStyle(.primary)
                                }
                            }
                            .overlay(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
                        }
                    }
                }
            }
        }
    }

    private func headerCell(_ text: String, width: CGFloat, alignment: Alignment = .center) -> some View {
        Text(text).font(.footnote.weight(.semibold)).foregroundStyle(Theme.text2).lineLimit(1)
            .frame(width: width - 16, height: 44, alignment: alignment)
            .padding(.horizontal, 8)
            .background(Theme.sunk)
    }
}

private struct IdentifiedRow: Identifiable {
    let row: GradeRowInfo
    var id: String { row.personId }
}

private struct IdentifiedNode: Identifiable {
    let node: GradeNodeInfo
    var id: String { node.id }
}

extension AssessmentInfo: Identifiable {}

// MARK: - Werte eingeben

/// Eingabe für eine Leistung, Person für Person (Ziffernblock der Skala, „Weiter“).
private struct ScoreEntrySheet: View {
    let model: GradebookModel
    @State var target: GradebookView.EntryTarget
    @State private var raw = ""
    @Environment(\.dismiss) private var dismiss

    private var rows: [GradeRowInfo] { model.book?.rows ?? [] }
    private var row: GradeRowInfo? { rows.indices.contains(target.personIndex) ? rows[target.personIndex] : nil }
    private var scale: String { target.assessment.scale }

    var body: some View {
        NavigationStack {
            VStack(spacing: 16) {
                if let r = row {
                    Text("\(r.firstName) \(r.lastName)").font(.title2.weight(.semibold))
                    Text("Bisher: \(GradeLabels.score(model.score(r, target.assessment)).isEmpty ? "–" : GradeLabels.score(model.score(r, target.assessment)))")
                        .foregroundStyle(.secondary)
                    TextField(scale == "points" ? "Punkte" : scale == "percent" ? "Prozent" : "Note, z. B. 2-", text: $raw)
                        .font(.title.monospacedDigit())
                        .multilineTextAlignment(.center)
                        .textFieldStyle(.roundedBorder)
                        .frame(maxWidth: 240)
                        .onSubmit(save)
                    keypad
                    HStack {
                        Button("Nachschreiben") { saveStatus("makeup_pending") }.buttonStyle(.bordered)
                        Button("Befreit") { saveStatus("exempt") }.buttonStyle(.bordered)
                        Button("Leeren", role: .destructive) { raw = ""; save() }.buttonStyle(.bordered)
                    }
                    HStack {
                        Button { move(-1) } label: { Label("Zurück", systemImage: "chevron.left") }
                            .disabled(target.personIndex == 0)
                        Spacer()
                        Button("Sichern und weiter", action: save).buttonStyle(.borderedProminent)
                    }
                    .padding(.top, 8)
                }
                Spacer()
            }
            .padding()
            .navigationTitle(target.assessment.label)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
            .onAppear(perform: loadCurrent)
        }
        .presentationDetents([.large])
    }

    @ViewBuilder private var keypad: some View {
        if scale == "points" {
            LazyVGrid(columns: Array(repeating: GridItem(.fixed(64)), count: 4), spacing: 8) {
                ForEach((0...15).reversed(), id: \.self) { p in
                    Button("\(p)") { raw = "\(p)"; save() }
                        .font(.title3.monospacedDigit()).frame(width: 64, height: 48)
                        .background(Theme.sunk, in: RoundedRectangle(cornerRadius: 8))
                }
            }
        } else if scale == "grades_tendency" {
            VStack(spacing: 8) {
                ForEach(1...6, id: \.self) { n in
                    HStack(spacing: 8) {
                        ForEach(n == 6 ? ["6"] : ["\(n)+", "\(n)", "\(n)-"], id: \.self) { g in
                            Button(Theme.glyph(g)) { raw = g; save() }
                                .font(.title3.monospacedDigit()).frame(width: 64, height: 44)
                                .background(Theme.sunk, in: RoundedRectangle(cornerRadius: 8))
                        }
                    }
                }
            }
        }
    }

    private func loadCurrent() {
        guard let r = row else { return }
        let s = model.score(r, target.assessment)
        raw = s?.status == "value" ? (s?.raw ?? "") : ""
    }

    private func save() {
        guard let r = row else { return }
        if model.setScore(target.assessment, person: r.personId, raw: raw) { move(1) }
    }

    private func saveStatus(_ status: String) {
        guard let r = row else { return }
        if model.setScore(target.assessment, person: r.personId, raw: "", status: status) { move(1) }
    }

    private func move(_ d: Int) {
        let next = target.personIndex + d
        if next >= rows.count { dismiss(); return }
        target.personIndex = max(0, next)
        loadCurrent()
    }
}

// MARK: - Rechenweg und Note

private struct ExplanationSheet: View {
    let model: GradebookModel
    let personId: String
    @State private var grade = ""
    @Environment(\.dismiss) private var dismiss

    private var row: GradeRowInfo? { model.book?.rows.first { $0.personId == personId } }

    var body: some View {
        NavigationStack {
            Form {
                if let r = row {
                    Section("So wurde gerechnet") {
                        ForEach(Array(r.explanation.enumerated()), id: \.offset) { _, line in
                            Text(line.replacingOccurrences(of: "-", with: "\u{2212}"))
                                .font(.callout.monospaced())
                        }
                        if let t = r.totalDisplay { LabeledContent("Ergebnis", value: t) }
                    }
                    Section {
                        if let p = r.proposal {
                            HStack {
                                Text("Vorschlag").foregroundStyle(.secondary)
                                Spacer()
                                Button(Theme.glyph(p)) { grade = p }.buttonStyle(.bordered)
                                if let alt = r.proposalAlternative {
                                    Button(Theme.glyph(alt)) { grade = alt }.buttonStyle(.bordered)
                                }
                            }
                            if r.proposalAlternative != nil {
                                Text("Grenzfall – du entscheidest.").font(.footnote).foregroundStyle(Theme.late)
                            }
                            if r.uncertain {
                                Text("Zu wenige Eindrücke – der Vorschlag ist unsicher.").font(.footnote).foregroundStyle(Theme.late)
                            }
                        }
                        TextField(model.book?.scale == "points" ? "Punkte" : "Note, z. B. 2-", text: $grade)
                            .font(.title3.monospacedDigit())
                        HStack {
                            Button("Note setzen") {
                                model.setGrade(person: personId, value: grade)
                                if model.app.message == nil { dismiss() }
                            }
                            .buttonStyle(.borderedProminent)
                            .disabled(grade.trimmingCharacters(in: .whitespaces).isEmpty)
                            if r.setGrade != nil {
                                Button("Note entfernen", role: .destructive) {
                                    model.setGrade(person: personId, value: nil)
                                    grade = ""
                                }
                            }
                        }
                    } header: {
                        Text("Note")
                    } footer: {
                        Text("Die Note setzt du. NoKuS speichert nur die gesetzte Note, nie den Vorschlag.")
                    }
                    Section {
                        PersonReportButton(app: model.app, courseId: model.course.id, personId: personId)
                    } footer: {
                        Text("Alles, was NoKuS zu dieser Person in der Lerngruppe gespeichert hat – für Auskunftsanfragen von Eltern oder Schülerinnen und Schülern.")
                    }
                    Section {
                        if model.book?.template == "oberstufe_schriftlich" || model.book?.template == "oberstufe_muendlich" {
                            NormHint(normId: "gost-13-1", summary: "Die Kursabschlussnote ist nicht rein rechnerisch zu bilden; die Gesamtentwicklung im Kurshalbjahr ist zu berücksichtigen.")
                        } else if model.course.label.uppercased().hasPrefix("EF") {
                            NormHint(normId: "gost-9-2", summary: "Die Fachlehrkraft entscheidet über die Note in ihrem Fach.")
                        } else {
                            NormHint(normId: "vv21-1-2", summary: "Die Fachlehrkraft entscheidet über die Note in ihrem Fach.")
                        }
                    }
                }
            }
            .navigationTitle(row.map { "\($0.firstName) \($0.lastName)" } ?? "")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
            .onAppear { grade = row?.setGrade ?? "" }
        }
    }
}

// MARK: - Spalten und Bereiche bearbeiten

private struct AddAssessmentSheet: View {
    let model: GradebookModel
    @State private var node = ""
    @State private var label = ""
    @State private var day = Date.now
    @State private var scale = "grades_tendency"
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Picker("Bereich", selection: $node) {
                    ForEach(model.assessmentNodes, id: \.id) { n in Text(n.label).tag(n.id) }
                }
                TextField("Name, z. B. KA 1, SÜ 2, Referat", text: $label)
                DatePicker("Datum", selection: $day, displayedComponents: .date)
                Picker("Skala", selection: $scale) {
                    Text("Noten mit Tendenz").tag("grades_tendency")
                    Text("Punkte 0–15").tag("points")
                    Text("Prozent (Notenschlüssel)").tag("percent")
                }
                if scale == "percent" {
                    Text("Prozent werden über den Notenschlüssel der Fachkonferenz Deutsch Sek I umgerechnet (Bestehensgrenze 45 %).")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Neue Leistung")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Anlegen") {
                        if model.addAssessment(node: node, label: label, day: day, scale: scale) != nil { dismiss() }
                    }
                    .disabled(node.isEmpty || label.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
            .onAppear {
                node = model.assessmentNodes.first?.id ?? ""
                scale = model.book?.scale ?? "grades_tendency"
            }
        }
    }
}

private struct AssessmentEditor: View {
    let model: GradebookModel
    let assessment: AssessmentInfo
    @State private var label = ""
    @State private var day = Date.now
    @State private var counts = true
    @State private var confirmDelete = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                TextField("Name", text: $label)
                DatePicker("Datum", selection: $day, displayedComponents: .date)
                Toggle("Zählt", isOn: $counts)
                LabeledContent("Skala", value: GradeLabels.scale(assessment.scale))
                StatsSection(app: model.app, assessmentId: assessment.id)
                Section {
                    Button("Leistung löschen …", role: .destructive) { confirmDelete = true }
                }
            }
            .navigationTitle(assessment.label)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") {
                        model.updateAssessment(assessment, label: label, day: day, counts: counts)
                        dismiss()
                    }
                }
            }
            .confirmationDialog("„\(assessment.label)“ mit allen Werten löschen?", isPresented: $confirmDelete, titleVisibility: .visible) {
                Button("Löschen", role: .destructive) {
                    model.deleteAssessment(assessment)
                    dismiss()
                }
            }
            .onAppear {
                label = assessment.label
                day = ISODay.date(assessment.date) ?? .now
                counts = assessment.counts
            }
        }
    }
}

struct NodeEditor: View {
    let model: GradebookModel
    let node: GradeNodeInfo
    @State private var weight: Double = 0
    @State private var dropWorst = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                if node.locked {
                    Section {
                        LabeledContent("Gewicht", value: GradeLabels.weight(node.weight))
                        NormHint(normId: "gost-13-1", summary: "Klausuren und sonstige Mitarbeit sind gleichwertig. Das Verhältnis 50 : 50 ist deshalb fest.")
                    }
                } else {
                    Section {
                        Stepper(GradeLabels.weight(weight), value: $weight, in: 0...100, step: 5)
                        Slider(value: $weight, in: 0...100, step: 5)
                    } header: {
                        Text("Gewicht")
                    } footer: {
                        Text("Die Gewichte einer Ebene sollten zusammen 100 % ergeben; sonst rechnet NoKuS anteilig.")
                    }
                }
                if node.kind == "assessments" {
                    Toggle("Schlechteste Leistung zählt nicht", isOn: $dropWorst)
                }
            }
            .navigationTitle(node.label)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") {
                        if !node.locked, weight != node.weight { model.setWeight(node, weight) }
                        if node.kind == "assessments", dropWorst != (node.method == "mean_drop_worst") {
                            model.setMethod(node, dropWorst: dropWorst)
                        }
                        dismiss()
                    }
                }
            }
            .onAppear {
                weight = node.weight
                dropWorst = node.method == "mean_drop_worst"
            }
        }
    }
}

private struct GradebookSettings: View {
    let model: GradebookModel
    @State private var kind = "linear"
    @State private var dampen = true
    @State private var develop = false
    @State private var minCount: UInt32 = 4
    @State private var template = ""
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Picker("Kennlinie", selection: $kind) {
                        Text("linear (++ = 1 … −− = 5)").tag("linear")
                        Text("wie TeacherTool").tag("teachertool")
                    }
                    Toggle("Ausreißer abfedern (ab 8 Eindrücken)", isOn: $dampen)
                    Toggle("Entwicklung berücksichtigen", isOn: $develop)
                    Stepper("Unsicher unter \(minCount) Eindrücken", value: $minCount, in: 1...12)
                } header: {
                    Text("Eindrücke")
                } footer: {
                    Text("Ausreißer abfedern: Der beste und der schlechteste Eindruck zählen nicht. Entwicklung: spätere Eindrücke zählen stärker.")
                }
                Section {
                    Picker("Vorlage", selection: $template) {
                        ForEach(["deutsch_sek1", "geschichte_sek1", "oberstufe_schriftlich", "oberstufe_muendlich"], id: \.self) {
                            Text(GradeLabels.template($0)).tag($0)
                        }
                    }
                    .disabled(!(model.book?.assessments.isEmpty ?? true))
                } header: {
                    Text("Notenbaum")
                } footer: {
                    Text(model.book?.assessments.isEmpty ?? true
                         ? "Die Vorlage legt Bereiche und Gewichte an. Gewichte änderst du danach im Baum."
                         : "Die Vorlage lässt sich nur ändern, solange es keine Leistungen gibt.")
                }
            }
            .navigationTitle("Notenbuch · \(model.half). Halbjahr")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") {
                        model.setCurve(kind: kind, dampen: dampen, develop: develop, minCount: minCount)
                        if let b = model.book, template != b.template, b.assessments.isEmpty {
                            model.applyTemplate(template)
                        }
                        dismiss()
                    }
                }
            }
            .onAppear {
                if let b = model.book {
                    kind = b.curve.kind == "teachertool" ? "teachertool" : "linear"
                    dampen = b.curve.dampenOutliers
                    develop = b.curve.develop
                    minCount = b.curve.minCount
                    template = b.template
                }
            }
        }
    }
}
