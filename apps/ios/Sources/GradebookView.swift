import Observation
import SwiftUI
import UIKit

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
        loadCollapsed()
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
        // Sek I: Quartalsnote als Gesamtnote, im Halbjahr gibt es nur die Note selbst
        guard isOberstufe else { return part == 0 ? nil : "note_q\(part)" }
        switch part {
        case 1: return "somi_q1"
        case 2: return "somi_q2"
        default: return book?.template == "oberstufe_schriftlich" ? "somi" : nil
        }
    }

    /// Schriftlicher Oberstufenkurs, ganzes Halbjahr: Klausurnote KG für Noten42 (gesetzt, nie berechnet)
    var showsKg: Bool { part == 0 && book?.template == "oberstufe_schriftlich" }

    static let kgKey = "klausur"

    /// Spalten der gesetzten Teilnoten. Im Halbjahr stehen auch die beiden Quartalsnoten
    /// (Rückmeldung vom 21.12.2026); in der Oberstufe zählt ihr Mittel im
    /// Vorschlag (Kern), in der Sek I stehen sie nur zur Übersicht.
    var partKeys: [String] {
        guard part == 0 else { return partKey.map { [$0] } ?? [] }
        let keys: [String] = isOberstufe ? ["somi_q1", "somi_q2"] : ["note_q1", "note_q2"]
        let quarters: [String] = keys.filter { k in
            quartersAvailable || (book?.rows.contains { partGrade($0, key: k) != nil } ?? false)
        }
        // Typ ausschreiben: sonst liest der Compiler die zweite Liste als [String?]
        let whole: [String?] = [partKey, showsKg ? Self.kgKey : nil]
        return quarters + whole.compactMap { $0 }
    }

    func partLabel(for key: String) -> String {
        switch key {
        case Self.kgKey: return "Klausurnote"
        case "somi_q1": return "SoMi \(half == 1 ? 1 : 3). Q."
        case "somi_q2": return "SoMi \(half == 1 ? 2 : 4). Q."
        case "note_q1": return "\(half == 1 ? 1 : 3). Quartal"
        case "note_q2": return "\(half == 1 ? 2 : 4). Quartal"
        default: return "SoMi Hj."
        }
    }

    /// Gesetzte Teilnote; ohne `key` die SoMi-Teilnote der aktuellen Ansicht.
    func partGrade(_ r: GradeRowInfo, key: String? = nil) -> String? {
        guard let k = key ?? partKey else { return nil }
        return r.partGrades.first { $0.part == k }?.value
    }

    /// Vorschlag aus dem Zwischenergebnis „Sonstige Mitarbeit“ bzw. „Klausuren“ (Punkte, gerundet).
    func partProposal(_ r: GradeRowInfo, key: String? = nil) -> String? {
        // Quartalsnote aus der Halbjahresansicht: Der Bereich zeigt hier das ganze Halbjahr
        if part == 0, let key, key.contains("_q") { return nil }
        // Sek I: Vorschlag des ganzen Quartals
        if let key, key.hasPrefix("note_q") { return r.proposal }
        let node = key == Self.kgKey
            ? topNodes.first(where: { $0.label.contains("Klausur") })
            : topNodes.first(where: { $0.label.contains("Sonstige") }) ?? topNodes.last
        guard let node, let disp = nodeValue(r, node)?.display else { return nil }
        let num = disp.replacingOccurrences(of: " P", with: "").replacingOccurrences(of: ",", with: ".")
        return Double(num).map { String(Int($0.rounded())) }
    }

    func setPartGrade(person: String, value: String?, key: String? = nil) -> Bool {
        guard let k = key ?? partKey else { return false }
        let ok = app.perform { try $0.setPartGrade(courseId: course.id, half: half, part: k, personId: person, value: value) } != nil
        if ok { reload() }
        return ok
    }

    func setGrade(person: String, value: String?) {
        app.perform { try $0.setGrade(courseId: course.id, half: half, personId: person, value: value) }
        reload()
    }

    /// Vermerk für dieses Halbjahr: "ungraded" (nicht benotet) oder "oral" (mündlich)
    func setFlag(person: String, kind: String, on: Bool) {
        app.perform { try $0.setGradeFlag(courseId: course.id, half: half, personId: person, kind: kind, on: on) }
        reload()
    }

    /// Bereich „Klausuren“ auf oberster Ebene (Oberstufe)
    var klausurNodeId: String? { topNodes.first { $0.label == "Klausuren" }?.id }

    /// Leistung ist für diese Person nicht fällig: vor dem ersten Tag, nach dem Austritt, bei
    /// „mündlich“ die Klausuren. Rückgabe: Grund, sonst nil.
    func notDue(_ r: GradeRowInfo, _ a: AssessmentInfo) -> String? {
        if let j = r.joined, a.date < j { return "vor dem ersten Tag" }
        if let l = r.left, a.date > l { return "nach dem Austritt" }
        if r.pauses.contains(where: { $0.start <= a.date && a.date <= $0.end }) { return "in einer Pause" }
        if r.oral, a.nodeId == klausurNodeId { return "mündlich" }
        return nil
    }

    /// Klausuren mit ihrer Noten42-Spalte
    func klausurSlots() -> [KlausurSlotInfo] {
        app.perform { try $0.klausurSlots(courseId: course.id, half: half) } ?? []
    }

    func setN42(_ a: AssessmentInfo, slot: UInt8) {
        app.perform { try $0.setAssessmentN42(assessmentId: a.id, slot: slot) }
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

    // Farben (Index der Palette; nil = keine eigene) – ändern keine Rechnung

    func setAssessmentColor(_ a: AssessmentInfo, _ color: Int?) {
        app.perform { try $0.setAssessmentColor(assessmentId: a.id, color: color.map(Int64.init)) }
        reload()
    }

    func setNodeColor(_ n: GradeNodeInfo, _ color: Int?) {
        app.perform { try $0.setNodeColor(nodeId: n.id, color: color.map(Int64.init)) }
        reload()
    }

    /// Farbe eines Bereichs: eigene, sonst die des nächsten darüber
    func nodeColor(_ id: String) -> Int? {
        var cur = book?.nodes.first { $0.id == id }
        var guardCount = 0
        while let n = cur, guardCount < 32 {
            if n.color >= 0 { return Int(n.color) }
            cur = n.parent.flatMap { p in book?.nodes.first { $0.id == p } }
            guardCount += 1
        }
        return nil
    }

    // Eingeklappte Bereiche: nur auf diesem Gerät, je Lerngruppe

    private var collapsedKey: String { "collapsedAreas.\(course.id)" }
    private(set) var collapsed: Set<String> = []

    func loadCollapsed() {
        collapsed = Set(UserDefaults.standard.stringArray(forKey: collapsedKey) ?? [])
    }

    func toggleCollapsed(_ id: String) {
        if collapsed.contains(id) { collapsed.remove(id) } else { collapsed.insert(id) }
        UserDefaults.standard.set(Array(collapsed), forKey: collapsedKey)
    }

    /// Bereiche mit ihren Leistungen (nur Bereiche, die Leistungen haben)
    var groups: [(node: GradeNodeInfo, assessments: [AssessmentInfo])] {
        assessmentNodes.compactMap { n in
            let list = (book?.assessments ?? []).filter { $0.nodeId == n.id }
            return list.isEmpty ? nil : (n, list)
        }
    }

    /// „Sonstige Mitarbeit · Weitere“ für Bereiche unterhalb einer Gruppe
    func path(_ n: GradeNodeInfo) -> String {
        guard let p = n.parent, let parent = book?.nodes.first(where: { $0.id == p }) else { return n.label }
        return "\(parent.label) · \(n.label)"
    }

    func setWeight(_ n: GradeNodeInfo, _ w: Double) {
        app.perform { try $0.setNodeWeight(nodeId: n.id, weight: w) }
        reload()
    }

    func setMethod(_ n: GradeNodeInfo, dropWorst: Bool) {
        app.perform { try $0.setNodeMethod(nodeId: n.id, method: dropWorst ? "mean_drop_worst" : "mean") }
        reload()
    }

    /// Hinweis zu den Gewichten (z. B. Berlin: Klausuranteil nach Zahl der Klausuren)
    func weightsHint() -> String? {
        app.perform { try $0.weightsHint(courseId: course.id, half: half) } ?? nil
    }

    func setCurve(kind: String, dampen: Bool, develop: Bool, minCount: UInt32) {
        app.perform { try $0.setCurve(courseId: course.id, half: half, kind: kind, dampenOutliers: dampen, develop: develop, minCount: minCount) }
        reload()
    }

    func applyTemplate(_ t: String) {
        app.perform { try $0.applyTemplate(courseId: course.id, half: half, template: t) }
        reload()
    }

    /// Ganze Noten ohne Tendenz (nur bei Noten, nicht bei Punkten)
    func setWholeGrades(_ whole: Bool) {
        app.perform { try $0.setWholeGrades(courseId: course.id, half: half, whole: whole) }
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

    /// Wert für die Tabelle: Prozent mit errechneter Note, Punkte auf Wunsch als Note.
    static func cell(_ s: ScoreInfo?, scale: String, asGrades: Bool) -> String {
        guard let s, s.status == "value" else { return score(s) }
        switch scale {
        case "percent":
            return "\(s.raw) %" + (s.percentGrade.map { " · \(Theme.glyph($0))" } ?? "")
        case "points" where asGrades:
            return PointsGrade.display(s.raw)
        default:
            return Theme.glyph(s.raw)
        }
    }
}

/// Oberstufe: Punkte als Note mit Tendenz anzeigen (nur Anzeige; gerechnet wird in Punkten).
enum PointsGrade {
    private static let labels = ["6", "5-", "5", "5+", "4-", "4", "4+", "3-", "3", "3+",
                                 "2-", "2", "2+", "1-", "1", "1+"]

    /// „12“ → „2+“; „12,4 P“ → „2,20“ (Notenwert); alles andere unverändert.
    static func display(_ s: String) -> String {
        let t = s.trimmingCharacters(in: .whitespaces)
        if let p = Int(t), (0...15).contains(p) { return Theme.glyph(labels[p]) }
        if t.hasSuffix("P"), let p = Double(t.dropLast().trimmingCharacters(in: .whitespaces)
            .replacingOccurrences(of: ",", with: ".")) {
            return String(format: "%.2f", (17 - p) / 3).replacingOccurrences(of: ".", with: ",")
        }
        return Theme.glyph(t)
    }
}

// MARK: - Ansicht

/// Notenbuch (Notenbuch.md, Abschnitt 3): Baum links, Tabelle rechts, Namensspalte fest.
struct GradebookView: View {
    @State private var model: GradebookModel
    @State private var entry: EntryTarget?
    @State private var explain: GradeRowInfo?
    @State private var profile: GradeRowInfo?
    @State private var editColumn: AssessmentInfo?
    @State private var editNode: IdentifiedNode?
    @State private var adding = false
    @State private var settings = false
    @State private var importing = false
    @State private var showTree = false
    @State private var exportList = false
    @State private var partEntry: PartTarget?
    @State private var noten42 = false
    /// App-weiter Bildschirmwächter (M3)
    private var monitor: PrivacyMonitor { model.app.privacy }
    @State private var showMembers = false
    @State private var showCodes = false
    @State private var showChecks = false
    @State private var showAbsences = false
    @State private var showYear = false
    @State private var showPeriods = false
    @State private var showClosing = false
    /// Notenbuch (täglich) oder Kursbuch. Ohne Startwert: Mit @State als Makro (SDK 27) gewänne
    /// ein Startwert hier gegen den Wert aus dem init, und „Kursbuch“ öffnete als Notenbuch.
    @State private var page: String
    /// Oberstufe: Punkte als Noten mit Tendenz zeigen
    @AppStorage("pointsAsGrades") private var asGrades = false

    struct EntryTarget: Identifiable {
        let assessment: AssessmentInfo
        var personIndex: Int
        var id: String { assessment.id }
    }

    init(app: AppModel, course: CourseInfo, page: String = "book") {
        _model = State(initialValue: GradebookModel(app: app, course: course))
        _page = State(initialValue: page)
    }

    @Environment(\.horizontalSizeClass) private var sizeClass
    @Namespace private var rotorSpace
    /// iPhone im Hochformat: schmalere Namensspalte, Auswahlen als Menü statt Segmenten
    private var compact: Bool { sizeClass == .compact }

    /// Zeilen und Spalten wachsen mit Dynamic Type, höchstens 1,6-fach; darüber scrollt die
    /// Tabelle seitlich (Barrierefreiheit 19.12., M2)
    @ScaledMetric(relativeTo: .body) private var typeScale: CGFloat = 1
    private var typeK: CGFloat { min(max(typeScale, 1), 1.6) }
    private var rowHeight: CGFloat { 46 * typeK }
    private var nameWidth: CGFloat { (compact ? 140 : 190) * typeK }
    private var colWidth: CGFloat { 76 * typeK }

    /// iPhone: standardmäßig nur Übersicht (Name, Eindrücke, Vorschlag, Note), die Einzelleistungen
    /// auf Wunsch über „Mehr“ oder im Profil (DESIGN.md Responsive < 700; Design-Prüfung iOS 26, A2).
    @AppStorage("gradebookCompactAllColumns") private var compactAllColumns = false
    private var overview: Bool { compact && !compactAllColumns }
    private var impWidth: CGFloat { (overview ? 110 : 170) * typeK }
    private var proposalWidth: CGFloat { (overview ? 80 : 104) * typeK }
    private var noteWidth: CGFloat { (overview ? 60 : 80) * typeK }

    var body: some View {
        VStack(spacing: 0) {
            // iPhone: Das Segment in der Titelleiste verdrängt den Titel, der Kurs steht deshalb hier
            if compact {
                Text(model.course.label)
                    .font(.title3.weight(.semibold)).kerning(-0.2)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal).padding(.top, 6)
                    .accessibilityAddTraits(.isHeader)
            }
            // Zeitraum und Anzeige: Halbjahr, Quartal, Punkte/Noten
            HStack(spacing: 12) {
                Picker("Halbjahr", selection: Binding(get: { model.half }, set: { model.half = $0; model.reload() })) {
                    Text("1. Halbjahr").tag(UInt8(1))
                    Text("2. Halbjahr").tag(UInt8(2))
                }
                // Zeitraum ist ein Filter, kein Ansichtswechsel: auf allen Geräten ein Menü
                // (Design-Prüfung iOS 26, B3; Guardrail 7)
                .pickerStyle(.menu).fixedSize()
                if model.quartersAvailable && page == "book" {
                    Picker("Zeitraum", selection: Binding(get: { model.part }, set: { model.part = $0; model.reload() })) {
                        Text("Halbjahr").tag(UInt8(0))
                        Text("\(model.half == 1 ? 1 : 3). Quartal").tag(UInt8(1))
                        Text("\(model.half == 1 ? 2 : 4). Quartal").tag(UInt8(2))
                    }
                    .pickerStyle(.menu).fixedSize()
                }
                Spacer(minLength: 0)
                // Kursdurchschnitt der gerechneten Werte, nur zur Übersicht (keine Note)
                if page == "book", !(model.app.privacyManual || monitor.screenShared),
                   let b = model.book, let mean = b.meanDisplay {
                    Text("Ø \(mean)")
                        .font(.subheadline.monospacedDigit())
                        .foregroundStyle(Theme.text2)
                        .help("Kursdurchschnitt der gerechneten Werte, \(b.meanN) von \(b.meanOf) mit Wert")
                        .accessibilityLabel(Text("Kursdurchschnitt \(mean), \(b.meanN) von \(b.meanOf) mit Wert"))
                }
                if model.isOberstufe && page == "book" {
                    Picker("Anzeige", selection: $asGrades) {
                        Text("Punkte").tag(false)
                        Text("Noten").tag(true)
                    }
                    .fitPicker(compact: compact)
                }
            }
            .padding(.horizontal).padding(.vertical, 8)
            if page == "book", model.part != 0, let b = model.book {
                Text("Zwischenstand \(ISODay.short(b.start)) – \(ISODay.short(b.end)): nur Eindrücke und Leistungen aus diesem Quartal")
                    .font(.footnote).foregroundStyle(Theme.text2).padding(.bottom, 6)
            }
            if page == "course" {
                CourseBookView(model: model, privacy: model.app.privacyManual || monitor.screenShared)
            } else if model.app.privacyManual || monitor.screenShared {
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
                    Label { Text("Noch keine Personen") } icon: { EmptyStateIcon(fallback: "person.2") }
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
                Picker("Ansicht", selection: $page) {
                    Text("Notenbuch").tag("book")
                    Text("Kursbuch").tag("course")
                }
                .pickerStyle(.segmented)
                .fixedSize()   // keine feste Breite: wächst mit Dynamic Type (Design-Prüfung, B2)
            }
            ToolbarItemGroup(placement: .primaryAction) {
                if page == "book" {
                    Button { adding = true } label: { Label("Leistung", systemImage: "plus") }
                }
                Menu {
                    if compact && page == "book" {
                        Picker("Spalten", selection: $compactAllColumns) {
                            Label("Übersicht", systemImage: "rectangle.split.3x1").tag(false)
                            Label("Alle Leistungen", systemImage: "tablecells").tag(true)
                        }
                        .pickerStyle(.inline)
                    }
                    // Reihenfolge nach Häufigkeit im Schulalltag
                    Section {
                        Button { showAbsences = true } label: { Label("Fehlzeiten …", systemImage: "person.fill.xmark") }
                        Button { showMembers = true } label: { Label("Personen …", systemImage: "person.2") }
                        if model.app.pseudonymsOn {
                            Button { showCodes = true } label: { Label("Dauerkürzel …", systemImage: "number") }
                        }
                        Button { showChecks = true } label: { Label("Häkchen-Listen …", systemImage: "checklist") }
                    }
                    Section("Zum Halbjahresende") {
                        Button { showClosing = true } label: { Label("Abschluss prüfen …", systemImage: "checklist") }
                        Button { exportList = true } label: { Label("Notenliste exportieren …", systemImage: "square.and.arrow.up") }
                        if model.isOberstufe {
                            // Noten42 gibt es nur in NRW
                            if model.book?.nrw ?? false {
                                Button { noten42 = true } label: { Label("Noten42-Datei füllen …", systemImage: "doc.badge.arrow.up") }
                            }
                        } else {
                            Button { showYear = true } label: { Label("Jahresnote …", systemImage: "calendar.badge.checkmark") }
                        }
                    }
                    Section("Einrichten") {
                        Button { showTree = true } label: { Label("Notenbaum und Gewichte …", systemImage: "list.bullet.indent") }
                        Button { settings = true } label: { Label("Kennlinie und Vorlage …", systemImage: "slider.horizontal.3") }
                        Button { importing = true } label: { Label("Namen hinzufügen …", systemImage: "person.badge.plus") }
                        Button { showPeriods = true } label: { Label("Zeiträume dieser Lerngruppe …", systemImage: "calendar") }
                    }
                } label: {
                    Label("Mehr", systemImage: "ellipsis.circle")
                }
            }
        }
        .safeAreaInset(edge: .bottom) {
            // Fehlermeldungen können Namen enthalten: im Sichtschutz nicht zeigen (L3)
            if let m = model.app.message, !model.app.privacyOn {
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
        .sheet(item: Binding(get: { profile.map { IdentifiedRow(row: $0) } }, set: { profile = $0?.row }),
               onDismiss: { model.reload() }) { item in
            PersonProfileView(app: model.app, courseId: model.course.id, personId: item.row.personId,
                              half: model.half, points: model.book?.scale == "points",
                              earlier: item.row.earlier)
        }
        .sheet(item: $editColumn) { a in
            AssessmentEditor(model: model, assessment: a)
        }
        .sheet(item: $editNode) { item in NodeEditor(model: model, node: item.node) }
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
        .sheet(item: $partEntry) { t in
            PartGradeSheet(model: model, personId: t.personId, key: t.key)
        }
        .sheet(isPresented: $showMembers, onDismiss: { model.reload() }) {
            MembersSheet(app: model.app, course: model.course)
        }
        .sheet(isPresented: $showCodes) {
            CourseCodesSheet(app: model.app, course: model.course)
        }
        .sheet(isPresented: $showChecks, onDismiss: { model.app.refreshOpen() }) {
            ChecklistsSheet(app: model.app, course: model.course)
        }
        .sheet(isPresented: $showPeriods, onDismiss: { model.reload() }) {
            CoursePeriodsSheet(app: model.app, course: model.course)
        }
        .sheet(isPresented: $adding) { AddAssessmentSheet(model: model) }
        .sheet(isPresented: $showClosing) {
            ClosingCheckSheet(model: model) { i in
                // Erst nach dem Schließen des Blatts das nächste öffnen
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { go(i.kind) }
            }
        }
        .sheet(isPresented: $settings) { GradebookSettings(model: model) }
        .sheet(isPresented: $importing, onDismiss: { model.reload() }) {
            NamesImportView(model: model.app, course: model.course)
        }
        .onAppear {
            // Aus „Offen“ gekommen: Halbjahr wählen und zur passenden Stelle
            if let t = model.app.closingTarget, t.course == model.course.id {
                model.app.closingTarget = nil
                page = "book"
                model.part = t.part
                model.half = t.half
                model.reload()
                go(t.kind)
            }
            // Store-Bildschirmfoto „So wurde gerechnet“ (nur Simulator): Blatt nach dem Aufbau öffnen
            if ScreenshotMode.explain {
                DispatchQueue.main.asyncAfter(deadline: .now() + 2) { explain = model.book?.rows.first }
            }
        }
    }

    /// Führt zur Stelle, an der ein Punkt der Prüfliste erledigt wird.
    private func go(_ kind: String) {
        switch kind {
        case "absence_open": showAbsences = true
        case "year_grade_missing": showYear = true
        case "noten42_not_filled", "noten42_changed": noten42 = true
        // Fristen stehen unter „Offen“
        case "vermerk": model.app.showOpenRequest += 1
        default: page = "book"
        }
    }

    // MARK: Tabelle

    /// Abwechselnd schattierte Zeilen für die Zuordnung über die ganze Breite.
    private func zebra(_ idx: Int) -> Color {
        idx % 2 == 1 ? Theme.sunk.opacity(0.7) : Color.clear
    }

    /// Hintergrund einer Spalte: nicht zählend grau, sonst leicht in der Farbe der Spalte
    private func tint(_ color: Int?, counts: Bool = true, header: Bool = false) -> Color {
        if !counts { return Theme.sunk }
        guard let c = color else { return header ? Theme.sunk : Color.clear }
        return SubjectPalette.color(c).opacity(header ? 0.22 : 0.10)
    }

    /// Farbbalken oben an einer Kopfzelle
    @ViewBuilder private func colorBar(_ color: Int?) -> some View {
        if let c = color { Rectangle().fill(SubjectPalette.color(c)).frame(height: 3) }
    }

    /// Stelle in der Liste: eine Person (Index in `book.rows`) oder eine gelöschte (ausgegraut).
    private struct Slot: Identifiable {
        let position: Int
        let row: Int?
        var id: Int { position }
    }

    /// Personen und ausgegraute Zeilen in Listenreihenfolge (wie `retention::merge_gaps` im Kern).
    private func slots(_ book: GradeBookInfo) -> [Slot] {
        let gaps = Set(book.gaps.map(Int.init))
        let total = book.rows.count + book.gaps.count
        var next = 0
        return (0..<total).map { pos in
            if next >= book.rows.count || gaps.contains(pos) { return Slot(position: pos, row: nil) }
            next += 1
            return Slot(position: pos, row: next - 1)
        }
    }

    /// Ausgegraute Zeile: hier stand eine Person, deren Daten nach der Löschfrist gelöscht sind.
    private func gapRow(width: CGFloat, number: Int?) -> some View {
        HStack(spacing: 6) {
            if let number {
                Text("\(number)")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(Theme.text3)
                    .frame(width: 22, alignment: .trailing)
                Text("gelöscht").font(.footnote).foregroundStyle(Theme.text3)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, number == nil ? 0 : 8)
        .frame(width: width, height: rowHeight)
        .background(Theme.sunk)
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(number.map { "Platz \($0), Daten gelöscht" } ?? ""))
        .accessibilityHidden(number == nil)
    }

    private func table(_ book: GradeBookInfo) -> some View {
        let groups = model.groups
        let shut = model.collapsed
        let visibleCount = groups.reduce(0) { $0 + (shut.contains($1.node.id) ? 1 : $1.assessments.count) }
        let impNode = book.nodes.first { $0.kind == "impressions" }
        let grades = model.isOberstufe && asGrades
        let points = book.scale == "points"
        // Mit Bereichen ist der Kopf zweizeilig: Bereich (antippen klappt ein), darunter die Leistungen
        let groupHeight: CGFloat = groups.isEmpty ? 0 : 28 * typeK
        let headHeight: CGFloat = 44 * typeK + groupHeight
        // Gerechnet wird in Punkten; in der Notenansicht nur anders angezeigt
        let shown: (String) -> String = { grades ? PointsGrade.display($0) : Theme.glyph($0) }
        // Natürliche Breite der rechten Spalten; reicht der Platz, wird alles gleichmäßig gestreckt
        let natural = (impNode != nil ? impWidth : 0)
            + (overview ? 0 : CGFloat(visibleCount) * colWidth + 44 * typeK + CGFloat(model.topNodes.count) * 96 * typeK)
            + proposalWidth
            + CGFloat(model.partKeys.count) * 90 * typeK + (model.part == 0 ? noteWidth : 0)
        return GeometryReader { geo in
            let k = max(1, (geo.size.width - nameWidth - 1) / natural)
            ScrollView(.vertical) {
                HStack(alignment: .top, spacing: 0) {
                    // feste Namensspalte
                    VStack(spacing: 0) {
                        headerCell("Name", width: nameWidth, alignment: .leading, height: headHeight)
                        ForEach(slots(book)) { slot in
                          if let idx = slot.row {
                            let r = book.rows[idx]
                            // Name antippen öffnet das Personenprofil
                            Button { profile = r } label: {
                                HStack(spacing: 6) {
                                    Text("\(slot.position + 1)")
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(Theme.text3)
                                        .frame(width: 22, alignment: .trailing)
                                    Text("\(r.lastName), \(r.firstName)")
                                        .font(.body).lineLimit(1)
                                        .foregroundStyle(r.ungraded ? Theme.text3 : Color.primary)
                                    // Im Halbjahr ausgetreten: bleibt bis Notenschluss, erkennbar markiert
                                    if let left = r.left {
                                        Text("bis \(ISODay.short(left))" + (r.movedTo.map { " → \($0)" } ?? ""))
                                            .font(.caption)
                                            .foregroundStyle(Theme.text3)
                                            .lineLimit(1)
                                            .accessibilityLabel(Text("ausgetreten am \(ISODay.short(left))"))
                                    }
                                    if r.ungraded { FlagCapsule(text: "nicht benotet") }
                                    if r.oral { FlagCapsule(text: "mündlich") }
                                    // Kurswechsel: Noten der alten Lerngruppe stehen im Profil
                                    ForEach(r.earlier, id: \.courseId) { e in
                                        FlagCapsule(text: "vorher \(e.courseLabel.split(separator: " ").first.map(String.init) ?? e.courseLabel)")
                                    }
                                }
                                .frame(width: nameWidth - 16, height: rowHeight, alignment: .leading)
                                    .padding(.horizontal, 8)
                                    .contentShape(Rectangle())
                            }
                            .foregroundStyle(.primary)
                            .accessibilityHint(Text("Öffnet das Profil"))
                            .accessibilityRotorEntry(id: r.personId, in: rotorSpace)
                            .background(zebra(slot.position))
                            .overlay(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
                          } else {
                            gapRow(width: nameWidth, number: slot.position + 1)
                          }
                        }
                    }
                    .background(Color(uiColor: .systemBackground))
                    Divider()
                    ScrollView(.horizontal) {
                        VStack(spacing: 0) {
                            // Kopfzeile
                            HStack(alignment: .top, spacing: 0) {
                                if impNode != nil { headerCell("Eindrücke", width: impWidth * k, height: headHeight) }
                                if !overview {
                                ForEach(groups, id: \.node.id) { g in
                                    let isShut = shut.contains(g.node.id)
                                    let areaColor = model.nodeColor(g.node.id)
                                    VStack(spacing: 0) {
                                        // Bereich: antippen klappt ein und aus, langes Drücken wählt die Farbe
                                        Button { model.toggleCollapsed(g.node.id) } label: {
                                            HStack(spacing: 4) {
                                                Image(systemName: isShut ? "chevron.right" : "chevron.down").font(.caption2.bold())
                                                Text(g.node.label.uppercased()).font(.caption2.weight(.semibold)).tracking(0.4)
                                                if isShut { Text("(\(g.assessments.count))").font(.caption2) }
                                            }
                                            .lineLimit(1).minimumScaleFactor(0.7)
                                            // text-2 statt text-3: auf der Bereichsfarbe hatte text-3 nur 3,7:1 (M10)
                                            .foregroundStyle(Theme.text2)
                                            .frame(width: colWidth * k * CGFloat(isShut ? 1 : g.assessments.count), height: groupHeight)
                                            .background(tint(areaColor, header: true))
                                            .overlay(alignment: .top) { colorBar(areaColor) }
                                            .overlay(alignment: .bottom) { Rectangle().fill(Theme.lineStrong).frame(height: 1) }
                                            .contentShape(Rectangle())
                                        }
                                        .accessibilityLabel(Text("\(model.path(g.node)), \(isShut ? "eingeklappt" : "aufgeklappt")"))
                                        .accessibilityHint(Text(isShut ? "Klappt die Leistungen auf" : "Zeigt nur den Wert des Bereichs"))
                                        .contextMenu {
                                            Button { editNode = IdentifiedNode(node: g.node) } label: {
                                                Label("Farbe und Gewicht …", systemImage: "paintpalette")
                                            }
                                        }
                                        HStack(spacing: 0) {
                                            if isShut {
                                                Text("Ø").font(.footnote.weight(.semibold)).foregroundStyle(Theme.text2)
                                                    .frame(width: colWidth * k, height: 44 * typeK)
                                                    .background(tint(areaColor, header: true))
                                                    .accessibilityLabel(Text("Durchschnitt \(g.node.label)"))
                                                    .accessibilityAddTraits(.isHeader)
                                            } else {
                                                ForEach(g.assessments, id: \.id) { a in
                                                    let c = a.shownColor >= 0 ? Int(a.shownColor) : nil
                                                    Button { editColumn = a } label: {
                                                        Text(a.label).font(.footnote.weight(.semibold))
                                                            .strikethrough(!a.counts).lineLimit(1).minimumScaleFactor(0.8)
                                                            .padding(.horizontal, 4)
                                                            .frame(width: colWidth * k, height: 44 * typeK)
                                                            .background(tint(c, counts: a.counts, header: true))
                                                            .overlay(alignment: .top) { colorBar(c) }
                                                    }
                                                    .foregroundStyle(.primary)
                                                    // Durchgestrichen sagt VoiceOver nicht (M13)
                                                    .accessibilityValue(Text(a.counts ? "" : "zählt nicht"))
                                                    .accessibilityHint(Text("Leistung bearbeiten"))
                                                    .accessibilityAddTraits(.isHeader)
                                                }
                                            }
                                        }
                                    }
                                }
                                // Leistung direkt in der Kopfzeile anlegen
                                Button { adding = true } label: {
                                    Image(systemName: "plus.circle").font(.title3)
                                        .frame(width: 44 * typeK * k, height: headHeight)
                                }
                                .accessibilityLabel(Text("Leistung hinzufügen"))
                                ForEach(model.topNodes, id: \.id) { n in headerCell("Σ \(n.label)", width: 96 * typeK * k, height: headHeight) }
                                }
                                headerCell("Vorschlag", width: proposalWidth * k, height: headHeight)
                                ForEach(model.partKeys, id: \.self) { key in
                                    headerCell(model.partLabel(for: key), width: 90 * typeK * k, height: headHeight)
                                        .accessibilityLabel(Text("Teilnote \(model.partLabel(for: key))"))
                                }
                                if model.part == 0 { headerCell("Note", width: noteWidth * k, height: headHeight) }
                            }
                            .background(Theme.sunk)
                            ForEach(slots(book)) { slot in
                              if let idx = slot.row {
                                let r = book.rows[idx]
                                // VoiceOver: jede Zelle nennt Person und Spalte (Barrierefreiheit 19.12., H5)
                                let who = "\(r.lastName), \(r.firstName)"
                                HStack(spacing: 0) {
                                    if impNode != nil {
                                        HStack(spacing: 6) {
                                            DotTrack(history: r.impressions, maxDots: overview ? 7 : 12).frame(width: overview ? 56 : 96, height: 26)
                                            GradeStack(grade: r.impressionGrade.map(shown), detail: r.impressionDisplay)
                                            if r.impressionsBelowThreshold {
                                                Text("!").font(.footnote.bold()).foregroundStyle(Theme.late)
                                            }
                                        }
                                        .frame(width: impWidth * k, height: rowHeight)
                                        .accessibilityElement(children: .ignore)
                                        .accessibilityLabel(Text("\(who), Eindrücke"))
                                        .accessibilityValue(Text(impressionsSpoken(r, grades: grades)))
                                    }
                                    if !overview {
                                    ForEach(groups, id: \.node.id) { g in
                                        if shut.contains(g.node.id) {
                                            // eingeklappt: nur der Wert des Bereichs
                                            let v = model.nodeValue(r, g.node)
                                            Button { explain = r } label: {
                                                GradeStack(grade: v?.grade.map(shown), detail: v?.display)
                                                    .frame(width: colWidth * k, height: rowHeight)
                                                    .background(tint(model.nodeColor(g.node.id)))
                                            }
                                            .accessibilityLabel(Text("\(who), \(g.node.label)"))
                                            .accessibilityValue(Text(v?.grade.map { spokenGrade($0, grades: grades) } ?? "kein Wert"))
                                            .accessibilityHint(Text("Zeigt den Rechenweg"))
                                        } else {
                                            ForEach(g.assessments, id: \.id) { a in
                                                let s = model.score(r, a)
                                                let nd = model.notDue(r, a)
                                                Button { entry = EntryTarget(assessment: a, personIndex: idx) } label: {
                                                    Text(GradeLabels.cell(s, scale: a.scale, asGrades: grades))
                                                        .font(s?.status == "value" ? .body.monospacedDigit().weight(.medium) : .caption)
                                                        .foregroundStyle(s?.status == "value" && nd == nil ? Color.primary : Theme.text3)
                                                        .lineLimit(1).minimumScaleFactor(0.8)
                                                        .frame(width: colWidth * k, height: rowHeight)
                                                        .background(nd != nil ? AnyShapeStyle(Theme.sunk) : AnyShapeStyle(tint(a.shownColor >= 0 ? Int(a.shownColor) : nil, counts: a.counts)))
                                                }
                                                .foregroundStyle(.primary)
                                                .accessibilityLabel(Text("\(who), \(a.label)"))
                                                .accessibilityValue(Text(cellSpoken(s, a, grades: grades)))
                                                .accessibilityHint(nd.map { Text("\($0), nicht fällig") } ?? Text("Wert eintragen"))
                                            }
                                        }
                                    }
                                    Color.clear.frame(width: 44 * typeK * k, height: rowHeight)
                                        .accessibilityHidden(true)
                                    ForEach(model.topNodes, id: \.id) { n in
                                        let v = model.nodeValue(r, n)
                                        Button { explain = r } label: {
                                            GradeStack(grade: v?.grade.map(shown), detail: v?.display)
                                                .frame(width: 96 * typeK * k, height: rowHeight)
                                        }
                                        .accessibilityLabel(Text("\(who), Summe \(n.label)"))
                                        .accessibilityValue(Text(v?.grade.map { spokenGrade($0, grades: grades) } ?? "kein Wert"))
                                        .accessibilityHint(Text("Zeigt den Rechenweg"))
                                    }
                                    }
                                    Button { explain = r } label: {
                                        HStack(spacing: 3) {
                                            GradeStack(
                                                // Vorschlag mit ≈ in text-2, die Note daneben fett: Die Note
                                                // hat Vorrang (DESIGN.md Guardrail 13; Design-Prüfung, C1)
                                                grade: r.proposal.map { p in
                                                    let main = points ? shown(p) : Theme.glyph(p)
                                                    return "≈ " + (r.proposalAlternative.map { "\(main) / \(points ? shown($0) : Theme.glyph($0))" } ?? main)
                                                },
                                                detail: r.totalDisplay,
                                                tint: Theme.text2)
                                            if r.uncertain { Text("!").bold().foregroundStyle(Theme.late) }
                                        }
                                        .frame(width: proposalWidth * k, height: rowHeight)
                                    }
                                    .accessibilityIdentifier("gradebook.proposal")
                                    .accessibilityLabel(Text("\(who), Vorschlag"))
                                    .accessibilityValue(Text(proposalSpoken(r, grades: grades)))
                                    .accessibilityHint(Text("Zeigt den Rechenweg und setzt die Note"))
                                    ForEach(model.partKeys, id: \.self) { key in
                                        Button { partEntry = PartTarget(personId: r.personId, key: key) } label: {
                                            Text(model.partGrade(r, key: key).map(shown) ?? "")
                                                .font(.body.monospacedDigit().bold())
                                                .frame(width: 56, height: 32)
                                                .overlay(RoundedRectangle(cornerRadius: 6).stroke(
                                                    model.partGrade(r, key: key) == nil ? Theme.lineInfo : Color.clear,
                                                    style: StrokeStyle(lineWidth: 1, dash: [3, 3])))
                                                .frame(width: 90 * typeK * k, height: rowHeight)
                                        }
                                        .foregroundStyle(.primary)
                                        .accessibilityLabel(Text("\(who), \(model.partLabel(for: key))"))
                                        .accessibilityValue(Text(model.partGrade(r, key: key).map { spokenGrade($0, grades: grades) } ?? "leer"))
                                    }
                                    if model.part == 0 {
                                        Button { explain = r } label: {
                                            Text(r.setGrade.map { points ? shown($0) : Theme.glyph($0) } ?? "")
                                                .font(.body.monospacedDigit().bold())
                                                .frame(width: 56, height: 32)
                                                .overlay(RoundedRectangle(cornerRadius: 6).stroke(
                                                    r.setGrade == nil ? Theme.lineInfo : Color.clear,
                                                    style: StrokeStyle(lineWidth: 1, dash: [3, 3])))
                                                .frame(width: noteWidth * k, height: rowHeight)
                                        }
                                        .foregroundStyle(.primary)
                                        .accessibilityLabel(Text("\(who), Note"))
                                        .accessibilityValue(Text(r.setGrade.map { spokenGrade($0, grades: grades) } ?? "nicht gesetzt"))
                                        .accessibilityHint(Text("Zeigt den Rechenweg und setzt die Note"))
                                    }
                                }
                                .accessibilityElement(children: .contain)
                                .accessibilityLabel(Text(who))
                                .background(zebra(slot.position))
                                .overlay(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
                              } else {
                                gapRow(width: natural * k, number: nil)
                              }
                            }
                        }
                    }
                }
            }
            // VoiceOver: Rotor „Personen“ springt direkt zu einem Namen (H5)
            .accessibilityRotor(Text("Personen")) {
                ForEach(book.rows, id: \.personId) { r in
                    AccessibilityRotorEntry(Text("\(r.lastName), \(r.firstName)"), id: r.personId, in: rotorSpace)
                }
            }
        }
    }

    private func headerCell(_ text: String, width: CGFloat, alignment: Alignment = .center, height: CGFloat = 44) -> some View {
        Text(text).font(.footnote.weight(.semibold)).foregroundStyle(Theme.text2).lineLimit(1)
            .frame(width: width - 16, height: height, alignment: alignment)
            .padding(.horizontal, 8)
            .background(Theme.sunk)
            .accessibilityAddTraits(.isHeader)
    }

    // MARK: VoiceOver-Texte (nur Anzeige, keine Rechnung)

    /// Note zum Vorlesen; in der Notenansicht der Oberstufe wie angezeigt („2 plus“ statt „12“).
    private func spokenGrade(_ value: String, grades: Bool) -> String {
        Theme.spoken(grades ? PointsGrade.display(value) : value)
    }

    private func cellSpoken(_ s: ScoreInfo?, _ a: AssessmentInfo, grades: Bool) -> String {
        guard s != nil else { return a.counts ? "leer" : "leer, zählt nicht" }
        let v = Theme.spoken(GradeLabels.cell(s, scale: a.scale, asGrades: grades))
        return a.counts ? v : "\(v), zählt nicht"
    }

    private func impressionsSpoken(_ r: GradeRowInfo, grades: Bool) -> String {
        var parts = [DotTrack.summary(r.impressions)]
        if let g = r.impressionGrade { parts.append("ergibt \(spokenGrade(g, grades: grades))") }
        if r.impressionsBelowThreshold { parts.append("zu wenige Eindrücke") }
        return parts.joined(separator: ", ")
    }

    private func proposalSpoken(_ r: GradeRowInfo, grades: Bool) -> String {
        guard let p = r.proposal else { return "keiner" }
        var text = "ungefähr \(spokenGrade(p, grades: grades))"
        if let alt = r.proposalAlternative { text += " oder \(spokenGrade(alt, grades: grades))" }
        if r.uncertain { text += ", unsicher" }
        return text
    }
}

/// Gerechneter Wert im Notenbuch: oben die Note groß, darunter klein der genaue Wert.
/// Eingetragene Noten stehen ohne Unterzeile; so sieht jede Spalte gleich aus.
struct GradeStack: View {
    let grade: String?
    let detail: String?
    var tint: Color = .primary

    var body: some View {
        VStack(spacing: 0) {
            Text(grade ?? "–")
                .font(.body.monospacedDigit().weight(.semibold))
                .foregroundStyle(grade == nil ? Theme.text3 : tint)
            if grade != nil, let d = detail {
                Text(d).font(.caption2.monospacedDigit()).foregroundStyle(Theme.text3)
            }
        }
        .lineLimit(1).minimumScaleFactor(0.7)
        .accessibilityElement(children: .combine)
    }
}

private struct IdentifiedRow: Identifiable {
    let row: GradeRowInfo
    var id: String { row.personId }
}

/// Teilnote, die gerade gesetzt wird: Person und Teil („somi…“ oder „klausur“).
private struct PartTarget: Identifiable {
    let personId: String
    let key: String
    var id: String { personId + key }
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
    @State private var loaded = false
    @Environment(\.dismiss) private var dismiss

    private var rows: [GradeRowInfo] { model.book?.rows ?? [] }
    private var row: GradeRowInfo? { rows.indices.contains(target.personIndex) ? rows[target.personIndex] : nil }
    private var scale: String { target.assessment.scale }
    /// Punkte und Noten über das Tastenfeld; nur Prozentwerte werden getippt
    private var hasKeypad: Bool { scale == "points" || scale == "grades_tendency" || scale == "grades" }

    // Name und bisheriger Wert hinter dem Sichtschutz, auch wenn die Freigabe erst bei offenem Blatt beginnt
    // (Audit F-47523617d8)
    var body: some View { content.privacyGuarded(model.app, "Die Noteneingabe") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            VStack(spacing: 16) {
                if let r = row {
                    Text("\(r.firstName) \(r.lastName)").font(.title2.weight(.semibold))
                    Text("Bisher: \(GradeLabels.score(model.score(r, target.assessment)).isEmpty ? "–" : GradeLabels.score(model.score(r, target.assessment)))")
                        .foregroundStyle(.secondary)
                    if hasKeypad {
                        // Antippen sichert und geht weiter; ein Textfeld holte nur die Tastatur dazu
                        GradeKeypad(points: scale == "points", whole: scale == "grades", selected: raw) { raw = $0; save() }
                    } else {
                        TextField(scale == "percent" ? "Prozent" : "Wert", text: $raw)
                            .keyboardType(.decimalPad)
                            .font(.title.monospacedDigit())
                            .multilineTextAlignment(.center)
                            .textFieldStyle(.roundedBorder)
                            .frame(maxWidth: 240)
                            .onSubmit(save)
                    }
                    HStack {
                        Button("Nachschreiben") { saveStatus("makeup_pending") }.buttonStyle(.bordered)
                        Button("Befreit") { saveStatus("exempt") }.buttonStyle(.bordered)
                        Button("Leeren", role: .destructive) { raw = ""; save() }.buttonStyle(.bordered)
                    }
                    HStack {
                        Button { move(-1) } label: { Label("Zurück", systemImage: "chevron.left") }
                            .disabled(target.personIndex == 0)
                        Spacer()
                        if hasKeypad {
                            Button("Weiter ohne Eintrag") { move(1) }.buttonStyle(.bordered)
                        } else {
                            Button("Sichern und weiter", action: save).buttonStyle(.borderedProminent)
                        }
                    }
                    .padding(.top, 8)
                }
                Spacer()
            }
            .padding()
            .navigationTitle(target.assessment.label)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
            // Nur beim ersten Erscheinen laden: Der Sichtschutz tauscht den Inhalt aus, beim
            // Zurückkehren bliebe sonst die getippte Eingabe nicht stehen (L5). Weiter/Zurück lädt selbst.
            .onAppear {
                guard !loaded else { return }
                loaded = true
                loadCurrent()
            }
        }
        .presentationDetents([.large])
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
        // VoiceOver: für wen jetzt eingetragen wird (M14). Im Sichtschutz ist das Blatt verdeckt
        // und die Ansage unterbleibt; bei AirPlay könnte der Ton über den Raum laufen.
        if UIAccessibility.isVoiceOverRunning, !model.app.privacyOn, let r = row {
            let before = GradeLabels.score(model.score(r, target.assessment))
            AccessibilityNotification.Announcement(
                "\(r.firstName) \(r.lastName), bisher \(before.isEmpty ? "leer" : Theme.spoken(before))").post()
        }
    }
}

// MARK: - Rechenweg und Note

/// Eine Zeile des Rechenwegs. Führende Leerzeichen aus dem Kern werden zur Einrückung des
/// ganzen Absatzes (nicht nur der ersten Zeile); Fließtext mit tabellarischen Ziffern statt
/// Festbreite, damit am iPhone weniger umbricht. „Ø 1,67“, „→ Ø“ und „50 %“ bleiben zusammen.
struct ExplanationLine: View {
    let line: String

    var body: some View {
        let depth = line.prefix { $0 == " " }.count
        let text = line.drop { $0 == " " }
            .replacingOccurrences(of: "Ø ", with: "Ø\u{00A0}")
            .replacingOccurrences(of: " %", with: "\u{00A0}%")
            .replacingOccurrences(of: " → ", with: "\u{00A0}→ ")
        Text(text)
            .font(.callout.monospacedDigit())
            .padding(.leading, CGFloat(depth) * 8)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct ExplanationSheet: View {
    let model: GradebookModel
    let personId: String
    @State private var grade = ""
    @State private var loaded = false
    @Environment(\.dismiss) private var dismiss

    private var row: GradeRowInfo? { model.book?.rows.first { $0.personId == personId } }

    // Rechenweg, Vorschlag und Note hinter dem Sichtschutz; schließt auch „Löschung zurückstellen …“
    // ein, das in diesem Stapel liegt (Audit F-5d6b5f6c40)
    var body: some View { content.privacyGuarded(model.app, "Der Rechenweg") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                if let r = row {
                    BreakdownSection(row: r)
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
                        GradeKeypad(points: model.book?.scale == "points", whole: model.book?.scale == "grades", selected: grade) { grade = $0 }
                            .padding(.vertical, 4)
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
                        Toggle("Nicht benotet (Gast, Austausch)", isOn: Binding(
                            get: { r.ungraded },
                            set: { model.setFlag(person: personId, kind: "ungraded", on: $0) }))
                        if model.book?.scale == "points", model.klausurNodeId != nil {
                            Toggle("Mündlich (ohne Klausuren)", isOn: Binding(
                                get: { r.oral },
                                set: { model.setFlag(person: personId, kind: "oral", on: $0) }))
                        }
                    } header: {
                        Text("Im \(model.half). Halbjahr")
                    } footer: {
                        Text("Nicht benotet: fehlt in Prüfliste und Noten42, bleibt in Anwesenheit und Sitzplan. Mündlich: Klausuren entfallen, der Vorschlag rechnet nur mit der Sonstigen Mitarbeit.")
                    }
                    Section {
                        PersonReportButton(app: model.app, courseId: model.course.id, personId: personId)
                        NavigationLink("Löschung zurückstellen …") {
                            RetentionHoldEditor(app: model.app, personId: personId, name: "\(r.firstName) \(r.lastName)")
                        }
                    } footer: {
                        Text("Alles, was NoKuS zu dieser Person in der Lerngruppe gespeichert hat – für Auskunftsanfragen von Eltern oder Schülerinnen und Schülern.")
                    }
                    // Normhinweis nach dem Land des Schuljahres; ungeprüfte Länder ohne Hinweis
                    let land = LandNames.code(model.app.schoolYear?.land ?? "NW")
                    let oberstufe = model.book?.template == "oberstufe_schriftlich" || model.book?.template == "oberstufe_muendlich"
                    if land == "NI" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "vogo-7-3", summary: "Schriftliche Arbeiten, Facharbeit und Mitarbeit werden unter Berücksichtigung der Leistungsentwicklung zu einer Bewertung zusammengefasst.")
                            } else {
                                NormHint(land: land, normId: "absz-3-4", summary: "Die Fachlehrkraft setzt die Bewertung in ihrem Fach fest.")
                            }
                        }
                    } else if land == "BY" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "gso-29-2", summary: "Die Endpunktzahl ergibt sich aus der Schulaufgabe und dem Durchschnitt der kleinen Leistungsnachweise.")
                            } else {
                                NormHint(land: land, normId: "bayeug-52-3", summary: "Die Lehrkraft bewertet die gesamten Leistungen in pädagogischer Verantwortung.")
                            }
                        }
                    } else if land == "BW" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "agvo-6-1", summary: "In der Qualifikationsphase gibt es nur ganze Noten und volle Punkte.")
                            } else {
                                NormHint(land: land, normId: "nvo-7-2", summary: "Die Note ist eine pädagogisch-fachliche Gesamtwertung der Leistungen im Beurteilungszeitraum.")
                            }
                        }
                    } else if land == "HE" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "oavo-9-2", summary: "Die im Unterricht kontinuierlich erbrachten Leistungen sind mindestens so bedeutsam wie die Leistungsnachweise.")
                            } else {
                                NormHint(land: land, normId: "vogsv-32-3", summary: "Schriftliche Arbeiten machen in Fächern mit Klassenarbeiten die Hälfte, sonst etwa ein Drittel der Grundlagen aus.")
                            }
                        }
                    } else if land == "RP" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "uescho-53-3", summary: "Die Noten der gymnasialen Oberstufe werden in Punkte umgerechnet (1 = 15/14/13 bis 6 = 0).")
                            } else {
                                NormHint(land: land, normId: "uescho-61-2", summary: "Die Zeugnisnote ist der Durchschnitt der Gesamtnoten für Klassenarbeiten und für andere Leistungsnachweise; eine einzelne Klassenarbeit zählt geringer.")
                            }
                        }
                    } else if land == "SL" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "gosvo-26-2", summary: "Die Kursnote darf nicht allein aus den Kursarbeiten hergeleitet werden und kann nicht schematisch errechnet werden.")
                            } else {
                                NormHint(land: land, normId: "erlass-3-4-5", summary: "Gesamtnote der sonstigen Leistungen und große Leistungsnachweise zählen etwa gleich; in Geschichte ab Klasse 8 ein großer Leistungsnachweis je Halbjahr.")
                            }
                        }
                    } else if land == "SN" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "sogya-25-2", summary: "In den Jahrgangsstufen 11 und 12 werden alle Leistungen mit Punkten bewertet; die Gewichtung beschließt die Fachkonferenz.")
                            } else {
                                NormHint(land: land, normId: "sogya-24-6", summary: "Die Gewichtung von Klassenarbeiten und sonstigen Leistungen beschließt die Fachkonferenz; du gibst sie zu Beginn des Schuljahres nachweislich bekannt.")
                            }
                        }
                    } else if land == "SH" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "oapvo-11-3", summary: "In der Oberstufe geben die Unterrichtsbeiträge den Ausschlag; informiere über ihre Bewertung und deren Kriterien.")
                            } else {
                                NormHint(land: land, normId: "erlass-ln-2", summary: "Zwei Bereiche: Leistungsnachweise und Unterrichtsbeiträge; die Unterrichtsbeiträge zählen stärker (Fachanforderungen, Allgemeiner Teil), ein festes Verhältnis gibt es nicht. Tests bis 20 Minuten zählen zu den Unterrichtsbeiträgen. In der Einführungsphase (Jahrgang 11) geben die Unterrichtsbeiträge den Ausschlag (§ 11 Abs. 3 OAPVO).")
                            }
                        }
                    } else if land == "TH" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "schulo-74-11", summary: "Die Klausur zählt zu einem Drittel, die sonstigen Leistungen zu zwei Dritteln; kaufmännisch gerundet, ohne Zwischenrundung. Im vierten Kurshalbjahr gibt es Klausuren nur in den schriftlichen Prüfungsfächern.")
                            } else {
                                NormHint(land: land, normId: "schulo-58-1", summary: "Art, Zahl und Gewichtung der Leistungsnachweise legt die Fachkonferenz fest; ein festes Verhältnis gibt es nicht. Die Klasse 10 ist Einführungsphase und wird mit Noten bewertet.")
                            }
                        }
                    } else if land == "BB" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "gostv-11-1", summary: "Klausuren zählen zu einem Drittel; ein Anderer Leistungsnachweis oder eine mündliche Leistungsfeststellung ebenfalls zu je einem Drittel. Trage sie unter „Weitere“ ein.")
                            } else {
                                NormHint(land: land, normId: "vv-lb-5-6", summary: model.book?.template == "deutsch_sek1"
                                    ? "In der Sek I gehen schriftliche Arbeiten mit 25 Prozent ein, auch in Jahrgangsstufe 10; der Anteil ist gesperrt."
                                    : "Fächer wie Geschichte schreiben am Gymnasium erst in Jahrgangsstufe 10 Arbeiten; sie gehen dann mit 25 Prozent ein. Einen Teil „Schriftlich“ legst du dafür selbst an.")
                            }
                        }
                    } else if land == "BE" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "vogo-15-4", summary: "Die Klausuren zählen in der Regel zu einem Drittel (Grundkurs, eine Klausur) bzw. zur Hälfte (Leistungskurs, zwei Klausuren); der Rest ist der allgemeine Teil. Die Klausur im vierten Kurshalbjahr zählt immer ein Drittel.")
                            } else {
                                NormHint(land: land, normId: "seki-20-4", summary: "In Fächern mit Klassenarbeiten gehen die schriftlichen Leistungen etwa zur Hälfte ein; der Anteil ist nicht gesperrt. Geschichte schreibt in der Sek I keine Klassenarbeiten. Die Jahrgangsstufe 10 ist zugleich Einführungsphase und wird mit Noten bewertet.")
                            }
                        }
                    } else if land == "HH" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "apoah-10-1", summary: "Die Note ist eine pädagogisch-fachliche Gesamtbewertung aus Klausuren und laufender Unterrichtsarbeit; ein festes Verhältnis gibt es nicht. Die Anteile erläuterst du zu Beginn jedes Halbjahres.")
                            } else {
                                NormHint(land: land, normId: "apo-2-1", summary: "Bewertet werden schriftliche, mündliche und praktische Einzelleistungen nach ihren Anteilen an der Gesamtleistung; ein festes Verhältnis gibt es nicht, der Anteil ist nicht gesperrt. Die Jahrgangsstufe 10 ist Einführung in die Oberstufe und wird mit Noten bewertet.")
                            }
                        }
                    } else if land == "HB" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "gyovo-12", summary: "Herangezogen werden Klausuren, weitere schriftliche, mündliche und praktische Leistungen; ein festes Verhältnis gibt es nicht. Ab der Einführungsphase (Jahrgangsstufe 10) wird in Punkten bewertet, jedes Halbjahr gesondert.")
                            } else {
                                NormHint(land: land, normId: "zeugnisvo-3-3", summary: "Grundlage sind Beobachtungen im Unterricht und mündliche, schriftliche und praktische Leistungskontrollen; ein festes Verhältnis gibt es nicht, die Grundsätze stehen im Gesamtkonzept der Schule (§ 4 Abs. 1 GymVO). Der Anteil ist nicht gesperrt.")
                            }
                        }
                    } else if land == "MV" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "apvo-22-1", summary: "In der Qualifikationsphase gehen Klausuren in der Regel mit 50 Prozent ein, im Grundkurs mit nur einer Klausur in der Regel mit 40 Prozent. Der Anteil ist nicht gesperrt.")
                            } else if model.course.label.hasPrefix("10") {
                                NormHint(land: land, normId: "apvo-21-4", summary: "In der Einführungsphase hängt der Klausuranteil von der Zahl der Klausuren im Schuljahr ab: drei oder mehr 50 Prozent, zwei 40 Prozent, eine ein Drittel. Der Anteil ist nicht gesperrt.")
                            } else {
                                NormHint(land: land, normId: "leistbewvo-14-5", summary: "In den Jahrgangsstufen 7 bis 9 gehen Klassenarbeiten in Deutsch, Mathematik und den Fremdsprachen mit 50 Prozent ein, in den übrigen Fächern mit einem Drittel.")
                            }
                        }
                    } else if land == "ST" {
                        Section {
                            if oberstufe {
                                NormHint(land: land, normId: "rderl-lb-4-1-11", summary: "In der Qualifikationsphase geht jede Klausur mit 40 Prozent in die Kurshalbjahresbewertung ein, im Sport mit 20 Prozent. Der Anteil ist gesperrt.")
                            } else {
                                NormHint(land: land, normId: "rderl-lb-4-1-10", summary: "In den Schuljahrgängen 5 bis 10 gehen Klassenarbeiten mit 25 bis 40 Prozent ein; den Anteil beschließt die Fachkonferenz. Der Anteil ist nicht gesperrt.")
                            }
                        }
                    } else if land == "NW" {
                        Section {
                            if oberstufe {
                                NormHint(normId: "gost-13-1", summary: "Die Kursabschlussnote ist nicht rein rechnerisch zu bilden; die Gesamtentwicklung im Kurshalbjahr ist zu berücksichtigen.")
                            } else if model.course.label.uppercased().hasPrefix("EF") {
                                NormHint(normId: "gost-9-2", summary: "Die Fachlehrkraft entscheidet über die Note in ihrem Fach.")
                            } else {
                                NormHint(normId: "vv21-1-2", summary: "Die Fachlehrkraft entscheidet über die Note in ihrem Fach.")
                            }
                        }
                    }
                }
            }
            .navigationTitle(row.map { "\($0.firstName) \($0.lastName)" } ?? "")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
            .onAppear {
                // nur einmal: nach dem Sichtschutz bleibt die Eingabe erhalten
                guard !loaded else { return }
                loaded = true
                grade = row?.setGrade ?? ""
            }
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
    /// Schlüssel dieser Lerngruppe für Prozent (Vorschau unter „Skala“)
    @State private var key: CourseGradingKeyInfo?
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
                    Text("Ganze Noten (ohne Tendenz)").tag("grades")
                    Text("Punkte 0–15").tag("points")
                    Text("Prozent (Notenschlüssel)").tag("percent")
                }
                if scale == "percent", let key, !key.steps.isEmpty {
                    Section {
                        GradingKeyBand(steps: key.steps)
                            .padding(.vertical, 4)
                    } header: {
                        Text(key.points ? "Umrechnung in Punkte" : "Umrechnung in Noten")
                    } footer: {
                        Text(key.label)
                    }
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
                key = model.app.perform { try $0.courseGradingKey(courseId: model.course.id) }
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
    @State private var color: Int?
    @State private var confirmDelete = false
    @State private var n42: UInt8 = 0
    @State private var n42Was: UInt8 = 0
    @State private var n42Now: UInt8?
    @Environment(\.dismiss) private var dismiss

    /// Oberstufe, Bereich „Klausuren“: Spalte im Noten42-Export wählbar
    private var isKlausur: Bool {
        model.book?.scale == "points" && assessment.nodeId == model.klausurNodeId
    }

    var body: some View {
        NavigationStack {
            Form {
                TextField("Name", text: $label)
                DatePicker("Datum", selection: $day, displayedComponents: .date)
                Toggle("Zählt", isOn: $counts)
                LabeledContent("Skala", value: GradeLabels.scale(assessment.scale))
                if isKlausur {
                    Section {
                        Picker("Spalte in Noten42", selection: $n42) {
                            Text("nach Datum").tag(UInt8(0))
                            Text("K1").tag(UInt8(1))
                            Text("K2").tag(UInt8(2))
                            Text("keine").tag(UInt8(3))
                        }
                    } footer: {
                        Text(n42Now.map { "Zurzeit K\($0). " } ?? "Wird zurzeit nicht geschrieben. ")
                            + Text("„keine“ z. B. für eine eigene Nachschreibklausur – trag die Werte dann besser in der Originalklausur ein.")
                    }
                }
                Section {
                    PaletteRow(selection: $color)
                } header: {
                    Text("Farbe der Spalte")
                } footer: {
                    Text("Ohne eigene Farbe gilt die des Bereichs. Farben ändern keine Rechnung.")
                }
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
                        let before = assessment.color >= 0 ? Int(assessment.color) : nil
                        if color != before { model.setAssessmentColor(assessment, color) }
                        if isKlausur, n42 != n42Was { model.setN42(assessment, slot: n42) }
                        dismiss()
                    }
                }
            }
            .confirmationDialog("„\(assessment.label)“ mit allen Werten löschen?", isPresented: $confirmDelete, titleVisibility: .visible) {
                Button("Löschen", role: .destructive) {
                    model.deleteAssessment(assessment)
                    dismiss()
                }
            } message: {
                Text("Sie bleibt 30 Tage im Papierkorb (Einstellungen) und lässt sich dort wiederherstellen.")
            }
            .onAppear {
                label = assessment.label
                day = ISODay.date(assessment.date) ?? .now
                counts = assessment.counts
                color = assessment.color >= 0 ? Int(assessment.color) : nil
                if isKlausur, let s = model.klausurSlots().first(where: { $0.assessmentId == assessment.id }) {
                    n42 = s.chosen
                    n42Was = s.chosen
                    n42Now = s.slot
                }
            }
        }
    }
}

struct NodeEditor: View {
    let model: GradebookModel
    let node: GradeNodeInfo
    @State private var weight: Double = 0
    @State private var dropWorst = false
    @State private var color: Int?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                if node.locked {
                    Section {
                        LabeledContent("Gewicht", value: GradeLabels.weight(node.weight))
                        let lockedLand = LandNames.code(model.app.schoolYear?.land ?? "NW")
                        if lockedLand == "BY" {
                            NormHint(land: "BY", normId: "gso-29-2", summary: "Schulaufgabe und kleine Leistungsnachweise zählen je zur Hälfte. Das Verhältnis 50 : 50 ist deshalb fest.")
                        } else if lockedLand == "MV" {
                            NormHint(land: "MV", normId: "leistbewvo-14-5", summary: "In den Jahrgangsstufen 7 bis 9 gehen in Deutsch die Klassenarbeiten mit 50 Prozent ein. Der Anteil ist deshalb fest.")
                        } else if lockedLand == "ST" {
                            NormHint(land: "ST", normId: "rderl-lb-4-1-11", summary: "In der Qualifikationsphase geht jede Klausur mit 40 Prozent ein. Der Anteil ist deshalb fest.")
                        } else if lockedLand == "TH" {
                            NormHint(land: "TH", normId: "schulo-74-11", summary: "Die Klausur zählt zu einem Drittel, die sonstigen Leistungen zu zwei Dritteln. Der Anteil ist deshalb fest.")
                        } else if lockedLand == "BB" {
                            if model.isOberstufe {
                                NormHint(land: "BB", normId: "gostv-11-1", summary: "Klausuren gehen zu einem Drittel in die Kursabschlussnote ein. Der Anteil ist deshalb fest.")
                            } else {
                                NormHint(land: "BB", normId: "vv-lb-5-6", summary: "Schriftliche Arbeiten gehen in der Sek I mit 25 Prozent ein. Der Anteil ist deshalb fest.")
                            }
                        } else {
                            NormHint(normId: "gost-13-1", summary: "Klausuren und sonstige Mitarbeit sind gleichwertig. Das Verhältnis 50 : 50 ist deshalb fest.")
                        }
                    }
                } else {
                    Section {
                        Stepper(GradeLabels.weight(weight), value: $weight, in: 0...100, step: 5)
                        Slider(value: $weight, in: 0...100, step: 5)
                    } header: {
                        Text("Gewicht")
                    }
                    siblingsSection
                }
                if node.kind == "assessments" {
                    Toggle("Schlechteste Leistung zählt nicht", isOn: $dropWorst)
                }
                if node.kind != "impressions" {
                    Section {
                        PaletteRow(selection: $color)
                    } header: {
                        Text("Farbe des Bereichs")
                    } footer: {
                        Text("Alle Leistungen darin bekommen die Farbe, solange sie keine eigene haben. Farben ändern keine Rechnung.")
                    }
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
                        let before = node.color >= 0 ? Int(node.color) : nil
                        if node.kind != "impressions", color != before { model.setNodeColor(node, color) }
                        dismiss()
                    }
                }
            }
            .onAppear {
                weight = node.weight
                dropWorst = node.method == "mean_drop_worst"
                color = node.color >= 0 ? Int(node.color) : nil
            }
        }
    }

    /// Die Teile derselben Ebene mit ihren Gewichten; der bearbeitete Teil zeigt den Wert des Reglers.
    private var siblingsSection: some View {
        let siblings = model.children(of: node.parent)
        let total = siblings.reduce(0.0) { $0 + ($1.id == node.id ? weight : $1.weight) }
        let complete = abs(total - 100) < 0.05
        return Section {
            ForEach(siblings, id: \.id) { s in
                let current = s.id == node.id
                HStack(spacing: 8) {
                    Text(s.label)
                        .fontWeight(current ? .semibold : .regular)
                    Spacer(minLength: 8)
                    if s.locked { Image(systemName: "lock.fill").font(.caption2).foregroundStyle(Theme.text3) }
                    Text(GradeLabels.weight(current ? weight : s.weight))
                        .font(.body.monospacedDigit())
                        .fontWeight(current ? .semibold : .regular)
                        .foregroundStyle(current ? Color.primary : Theme.text2)
                }
                .accessibilityElement(children: .combine)
            }
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    Text("Zusammen")
                    Spacer(minLength: 8)
                    StatusPill(text: GradeLabels.weight(total), kind: complete ? .pos : .late)
                }
                if !complete {
                    Text("wird anteilig hochgerechnet")
                        .font(.footnote)
                        .foregroundStyle(Theme.text3)
                }
            }
            .accessibilityElement(children: .combine)
        } header: {
            Text("Diese Ebene")
        } footer: {
            Text("Die Gewichte einer Ebene sollten zusammen 100 % ergeben.")
        }
    }
}

/// Farbwahl aus der Palette der Fächerfarben; „Keine“ = nil
struct PaletteRow: View {
    @Binding var selection: Int?

    var body: some View {
        // Raster statt Reihe: neun Felder à 44 pt passen am iPhone nicht in eine Zeile
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 44, maximum: 48), spacing: 2)], alignment: .leading, spacing: 2) {
            ForEach(SubjectPalette.colors.indices, id: \.self) { i in
                Button { selection = i } label: {
                    Circle().fill(SubjectPalette.color(i))
                        .frame(width: 28, height: 28)
                        .overlay(Circle().stroke(Color.primary, lineWidth: selection == i ? 2 : 0).padding(-4))
                        // Trefffläche 44 pt um den 28-pt-Kreis (N3)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(Text(SubjectPalette.colors[i].name))
                .accessibilityAddTraits(selection == i ? .isSelected : [])
            }
            Button { selection = nil } label: {
                Image(systemName: "nosign")
                    .frame(width: 28, height: 28)
                    .foregroundStyle(Theme.text3)
                    .overlay(Circle().stroke(Color.primary, lineWidth: selection == nil ? 2 : 0).padding(-4))
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(Text("Keine Farbe"))
            .accessibilityAddTraits(selection == nil ? .isSelected : [])
        }
        .padding(.vertical, 6)
    }
}

private struct GradebookSettings: View {
    let model: GradebookModel
    @State private var kind = "linear"
    @State private var dampen = true
    @State private var develop = false
    @State private var minCount: UInt32 = 4
    @State private var template = ""
    @State private var whole = false
    @State private var hint: String?
    @Environment(\.dismiss) private var dismiss

    private var pointsTemplate: Bool { template.hasPrefix("oberstufe") }

    var body: some View {
        NavigationStack {
            Form {
                if let hint {
                    Section {
                        Text(hint)
                            .font(.footnote)
                            .foregroundStyle(Theme.text3)
                    } header: {
                        Text("Gewichte")
                    }
                }
                Section {
                    Picker("Kennlinie", selection: $kind) {
                        Text("linear").tag("linear")
                        Text("wie TeacherTool").tag("teachertool")
                    }
                    CurveStepsRow(steps: curveValues(kind: kind))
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
                if !pointsTemplate {
                    Section {
                        Toggle("Ganze Noten ohne Tendenz", isOn: $whole)
                    } header: {
                        Text("Noten")
                    } footer: {
                        Text("Vorschlag, Tastenfeld und neue Leistungen dann nur mit 1 bis 6, ohne + und −. Eingetragene Leistungen behalten ihre Werte.")
                    }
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
                        if !pointsTemplate, let b = model.book, whole != (b.scale == "grades") {
                            model.setWholeGrades(whole)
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
                    whole = b.scale == "grades"
                }
                hint = model.weightsHint()
            }
        }
    }
}

/// Kennlinie auf einen Blick: fünf Spalten, oben das Zeichen (++/+ in `pos`, o in `text2`,
/// −/−− in `neg`), darunter die Note, die es zählt.
private struct CurveStepsRow: View {
    let steps: [CurveStepInfo]

    var body: some View {
        HStack(spacing: 0) {
            ForEach(steps, id: \.symbol) { s in
                VStack(spacing: 2) {
                    Text(Theme.glyph(s.symbol))
                        .font(.body.weight(.semibold).monospaced())
                        .foregroundStyle(color(s.symbol))
                    Text(Theme.glyph(s.grade))
                        .font(.footnote.monospacedDigit())
                        .foregroundStyle(Theme.text2)
                }
                .frame(maxWidth: .infinity)
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(steps.map { "\(Theme.glyph($0.symbol)) zählt \(Theme.glyph($0.grade))" }
            .joined(separator: ", "))
    }

    private func color(_ symbol: String) -> Color {
        switch Theme.level(symbol) {
        case 1...: Theme.pos
        case ..<0: Theme.neg
        default: Theme.text2
        }
    }
}

// MARK: - Kursbuch

/// Kursbuch: alle Stunden der Lerngruppe im Halbjahr nacheinander – Datum, Thema, Entfall,
/// erfasste Eindrücke, Fehlende, Arbeiten. Antippen öffnet die Stunde.
private struct CourseBookView: View {
    let model: GradebookModel
    /// Sichtschutz oder Bildschirmfreigabe: leere Seite ohne Marke
    var privacy = false
    @State private var lessons: [LessonInfo] = []

    private var today: String { ISODay.string(.now) }

    var body: some View {
        ScrollViewReader { proxy in
            List {
                ForEach(Array(lessons.enumerated()), id: \.element.id) { i, l in
                    NavigationLink {
                        CourseBookLessonPager(app: model.app, lessons: lessons, index: i)
                    } label: {
                        row(l)
                    }
                    .id(l.id)
                }
            }
            .listStyle(.plain)
            .overlay {
                if lessons.isEmpty {
                    ContentUnavailableView {
                        Label { Text("Keine Stunden in diesem Halbjahr") } icon: {
                            EmptyStateIcon(fallback: "book.closed", hidden: privacy)
                        }
                    } description: {
                        Text("Stunden entstehen aus dem Stundenplan. Fehlt die Lerngruppe dort, trag sie unter Einstellungen › Stundenplan ein.")
                    }
                }
            }
            .task(id: model.half) {
                refresh()
                // zur nächsten anstehenden Stunde springen
                if let next = lessons.first(where: { $0.date >= today }) {
                    proxy.scrollTo(next.id, anchor: .center)
                }
            }
        }
    }

    private func row(_ l: LessonInfo) -> some View {
        let future = l.date > today
        return HStack(alignment: .firstTextBaseline, spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(ISODay.short(l.date)).font(.subheadline.monospacedDigit().weight(.semibold))
                Text(Labels.periods(l.periods)).font(.caption.monospacedDigit()).foregroundStyle(Theme.text3)
            }
            .frame(width: 92, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                if l.status == "cancelled" {
                    Text([Labels.status(l.status), l.statusNote].compactMap { $0 }.joined(separator: " · "))
                        .foregroundStyle(Theme.neg)
                } else if l.topic.isEmpty {
                    Text(future ? "noch ohne Thema" : "ohne Thema").foregroundStyle(Theme.text3)
                } else {
                    Text(l.topic).lineLimit(2)
                }
            }
            .strikethrough(l.status == "cancelled")
            Spacer()
            LessonMarkers(lesson: l, hidden: privacy)   // Zahlen im Sichtschutz verbergen (Audit F-93139fe746)
        }
        // Künftige Stunden in text-2 statt mit 60 % Deckkraft (die gab text-3 nur 2,4:1, M11)
        .foregroundStyle(future ? Theme.text2 : Color.primary)
        .accessibilityValue(Text(future ? "kommt noch" : ""))
        .padding(.vertical, 2)
    }

    private func refresh() {
        guard let b = model.book else { return }
        lessons = model.app.perform {
            try $0.courseLessons(courseId: model.course.id, start: b.start, end: b.end)
        } ?? []
    }
}

/// Stunde aus dem Kursbuch: mit ‹ › zur vorigen und nächsten Stunde derselben Liste
/// (auch entfallene, wie im Kursbuch), ohne zurück zur Liste zu müssen.
private struct CourseBookLessonPager: View {
    let app: AppModel
    let lessons: [LessonInfo]
    @State var index: Int

    var body: some View {
        LessonView(app: app, lessonId: lessons[index].id)
            .id(lessons[index].id)
            .toolbar {
                ToolbarItemGroup(placement: .topBarTrailing) {
                    Button { index -= 1 } label: {
                        Label("Vorige Stunde", systemImage: "chevron.left")
                    }
                    .disabled(index == 0)
                    Button { index += 1 } label: {
                        Label("Nächste Stunde", systemImage: "chevron.right")
                    }
                    .disabled(index >= lessons.count - 1)
                }
            }
    }
}

extension View {
    /// Segmente mit fester Breite auf dem iPad, auf dem iPhone ein kompaktes Menü
    @ViewBuilder
    func fitPicker(compact: Bool) -> some View {
        if compact {
            self.pickerStyle(.menu).fixedSize()
        } else {
            self.pickerStyle(.segmented).fixedSize()
        }
    }
}

/// Kleine neutrale Kapsel am Namen („nicht benotet“, „mündlich“), DESIGN.md: Vermerk am Namen.
struct FlagCapsule: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.caption2)
            .foregroundStyle(Theme.text2)
            .padding(.horizontal, 6).padding(.vertical, 1)
            .overlay(Capsule().stroke(Theme.line))
            .lineLimit(1)
    }
}
