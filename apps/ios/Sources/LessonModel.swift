import Foundation
import Observation
import UIKit

/// Zustand einer geöffneten Stunde: Auswahl, Modus, Rückgängig-Stapel, Sichtschutz.
@MainActor
@Observable
final class LessonModel {
    enum Mode: Equatable {
        /// Person antippen, dann Wert
        case person
        /// Wert wählen, dann beliebig viele Personen antippen
        case stamp
        /// Schnellmarkierung HA/Material
        case mark(String)
    }

    enum Layout: String, CaseIterable {
        case list = "Liste"
        case seats = "Sitzplan"
    }

    let app: AppModel
    let lessonId: String

    private(set) var roster: RosterInfo?
    private(set) var seatLayout: SeatLayoutInfo?
    var selected: String?
    var mode: Mode = .person
    var stampValue: String?
    var layout: Layout = .list
    /// Nach der Eingabe zur nächsten anwesenden Person ohne Eintrag springen (entschieden 24.11.)
    var autoAdvance = true
    /// Sichtschutz manuell
    var privacyManual: Bool {
        get { app.privacyManual }
        set { app.privacyManual = newValue }
    }
    /// Im Sichtschutz bleibt die ausgewählte Person sichtbar (entschieden 24.11.)
    var showSelectedInPrivacy = true
    /// Sichtschutz in der Ansicht an (manuell oder geteilter Bildschirm); setzt `LessonView`.
    /// Hinweise nennen dann keine Namen (Audit F-7c48d02812).
    var privacyActive = false
    var rearranging = false
    var rearrangeSource: String?

    /// Rückgängig-Stapel. Der Text entsteht erst beim Anzeigen (`undoText`): Person und Wert stehen
    /// getrennt, damit „Rückgängig: …“ nach dem Einschalten des Sichtschutzes keinen Namen nennt (M1).
    private(set) var undoStack: [(token: String, label: String, personId: String?, value: String?)] = []
    private(set) var toast: String?
    /// Zähler für die Haptik (DESIGN.md, Haptik): gespeichert → `.selection`, abgewiesen → `.warning`
    private(set) var saved = 0
    private(set) var rejected = 0

    init(app: AppModel, lessonId: String) {
        self.app = app
        self.lessonId = lessonId
        reload()
    }

    func reload() {
        roster = app.perform { try $0.roster(lessonId: lessonId) }
        if let c = roster?.lesson.courseId {
            seatLayout = app.perform { try $0.seatLayout(courseId: c) }
        }
    }

    var entries: [RosterEntryInfo] { roster?.entries ?? [] }

    var isMarkMode: Bool {
        if case .mark = mode { return true }
        return false
    }

    func entry(_ id: String?) -> RosterEntryInfo? {
        guard let id else { return nil }
        return entries.first { $0.personId == id }
    }

    var presentCount: Int { entries.filter { $0.attendance != "absent" }.count }
    var absentCount: Int { entries.filter { $0.attendance == "absent" }.count }
    var lateCount: Int { entries.filter { $0.attendance == "late" }.count }
    var impressionCount: Int { entries.filter { $0.impression != nil }.count }

    // MARK: Eingaben

    func tapPerson(_ id: String) {
        if rearranging {
            rearrangeTap(id)
            return
        }
        switch mode {
        case .person:
            selected = (selected == id) ? nil : id
        case .stamp:
            guard let v = stampValue else {
                show("Erst einen Wert für den Stempel wählen")
                return
            }
            setImpression(v, for: id)
        case .mark(let kind):
            guard let e = entry(id), e.attendance != "absent" else { return }
            push(app.perform { try $0.toggleMark(lessonId: lessonId, personId: id, kind: kind) },
                 label: kind == "homework_missing" ? "HA fehlt" : "Material fehlt")
            reload()
        }
    }

    func tapValue(_ value: String) {
        switch mode {
        case .stamp:
            stampValue = (stampValue == value) ? nil : value
        case .mark:
            mode = .person
            tapValue(value)
        case .person:
            guard let id = selected else {
                show("Erst eine Person antippen")
                return
            }
            setImpression(value, for: id)
            if autoAdvance {
                selected = app.perform {
                    try $0.nextPerson(lessonId: lessonId, afterPersonId: id, seatOrder: layout == .seats)
                } ?? nil
                // VoiceOver: wohin weitergesprungen wurde, in derselben Ansage (N1). Im Sichtschutz
                // ohne Namen (siehe `undoSpoken`).
                if let next = selected, let e = entry(next) {
                    announce("\(lastSpoken), weiter mit \(privacyActive ? "der nächsten Person" : e.firstName)")
                }
            }
        }
    }

    func clearImpression() {
        guard let id = selected else { return }
        push(app.perform { try $0.setImpression(lessonId: lessonId, personId: id, value: nil, comment: nil) },
             label: "Eindruck entfernt")
        reload()
    }

    func setComment(_ text: String) {
        guard let id = selected, let e = entry(id) else { return }
        guard let value = e.impression else {
            show("Ein Kommentar gehört zu einem Eindruck – erst einen Wert setzen")
            return
        }
        push(app.perform { try $0.setImpression(lessonId: lessonId, personId: id, value: value, comment: text) },
             label: "Kommentar")
        reload()
    }

    private func setImpression(_ value: String, for id: String) {
        guard let e = entry(id) else { return }
        if e.attendance == "absent" {
            show(nameHidden(id) ? "Fehlt – kein Eindruck" : "\(e.firstName) fehlt – kein Eindruck",
                 spoken: privacyActive ? "Fehlt – kein Eindruck" : nil)
            return
        }
        // Im Sichtschutz weder Name noch Wert: beides zusammen ordnet einer Person einen Eindruck zu
        push(app.perform { try $0.setImpression(lessonId: lessonId, personId: id, value: value, comment: nil) },
             label: "Eindruck gespeichert", personId: id, value: value)
        reload()
    }

    /// Text eines Rückgängig-Eintrags, gebaut zum Zeitpunkt der Anzeige: Name und Wert nur ohne
    /// Sichtschutz (bzw. für die sichtbar bleibende ausgewählte Person), sonst der neutrale Text.
    private func undoText(_ label: String, personId: String?, value: String?) -> String {
        guard let personId, let value, !nameHidden(personId), let e = entry(personId) else { return label }
        return "\(Theme.glyph(value)) für \(e.firstName)"
    }

    /// Sichtschutz geht an (aus `LessonView`): Hinweis mit Namen sofort weg, offene Rückfrage
    /// mit Namen im Titel schließen (M1, L4).
    func privacyStarted() {
        toast = nil
        confirmAbsent = nil
    }

    /// Wie die Liste: Im Sichtschutz bleibt nur die ausgewählte Person sichtbar, wenn gewünscht.
    private func nameHidden(_ id: String) -> Bool {
        privacyActive && !(showSelectedInPrivacy && selected == id)
    }

    /// Person, die auf „fehlt“ wechseln soll, aber schon einen Eindruck hat (Rückfrage in der Ansicht).
    var confirmAbsent: String?
    /// Person, deren Verspätungsminuten gerade eingestellt werden.
    var lateEditor: String?

    func tapAttendance(_ id: String) {
        // anwesend → fehlt: Ein Eindruck verträgt sich nicht mit Fehlen → erst fragen statt still scheitern
        if let e = entry(id), e.attendance == "present", e.impression != nil {
            confirmAbsent = id
            return
        }
        push(app.perform { try $0.cycleAttendance(lessonId: lessonId, personId: id, lateMinutes: lateMinutesNow()) },
             label: "Anwesenheit")
        reload()
    }

    /// Eindruck entfernen und als fehlend eintragen (zwei Schritte, beide rückgängig zu machen).
    func markAbsentRemovingImpression() {
        guard let id = confirmAbsent else { return }
        confirmAbsent = nil
        push(app.perform { try $0.setImpression(lessonId: lessonId, personId: id, value: nil, comment: nil) },
             label: "Eindruck entfernt")
        push(app.perform { try $0.cycleAttendance(lessonId: lessonId, personId: id, lateMinutes: 0) },
             label: "fehlt")
        reload()
    }

    /// Verspätung in Minuten setzen (macht die Person zu „verspätet“).
    func setLateMinutes(_ id: String, _ minutes: Int) {
        push(app.perform { try $0.setLateMinutes(lessonId: lessonId, personId: id, minutes: UInt32(minutes)) },
             label: "verspätet \(minutes)′")
        reload()
    }

    /// Minuten seit Stundenbeginn, falls die Stunde heute läuft; sonst 5 als Vorschlag
    /// (nachträglich änderbar über langen Druck auf die Anwesenheit).
    private func lateMinutesNow() -> UInt32 {
        guard let l = roster?.lesson, l.date == ISODay.string(.now) else { return 5 }
        let parts = l.start.split(separator: ":").compactMap { Int($0) }
        guard parts.count == 2 else { return 5 }
        let cal = Calendar.current
        let now = cal.dateComponents([.hour, .minute], from: .now)
        let diff = ((now.hour ?? 0) * 60 + (now.minute ?? 0)) - (parts[0] * 60 + parts[1])
        return diff > 0 && diff < 90 ? UInt32(diff) : 5
    }

    /// Entschuldigt-Status eines Fehlens ("yes", "no", "open").
    func setExcused(_ person: String, _ state: String) {
        if app.perform({ try $0.setExcused(lessonId: lessonId, personId: person, excused: state) }) != nil {
            show("Fehlen: \(ExcusedLabels.text(state))")
        }
    }

    func undo() {
        guard let last = undoStack.popLast() else { return }
        app.perform { try $0.undo(token: last.token) }
        show("Rückgängig: \(undoText(last.label, personId: last.personId, value: last.value))",
             spoken: "Rückgängig: \(undoSpoken(last.label, personId: last.personId, value: last.value))")
        reload()
    }

    private func push(_ token: String?, label: String, personId: String? = nil, value: String? = nil) {
        guard let token else {
            // Fehler aus dem Kern sichtbar machen (vorher scheiterte z. B. „fehlt“ still)
            // Im Sichtschutz ohne Kerntext, der einen Namen enthalten kann (L3)
            if let m = app.message { show(privacyActive ? "Nicht gespeichert" : m) }
            rejected += 1
            return
        }
        saved += 1
        undoStack.append((token, label, personId, value))
        show(undoText(label, personId: personId, value: value),
             spoken: undoSpoken(label, personId: personId, value: value))
    }

    /// Zuletzt angesagter Text (VoiceOver), damit das Weiterspringen ihn ergänzen kann.
    private var lastSpoken = ""

    /// Hinweis über der Werteleiste. VoiceOver bekommt ihn als Ansage (Barrierefreiheit 19.12., H4);
    /// mit VoiceOver bleibt er länger stehen, damit „Rückgängig“ erreichbar ist. `spoken` ersetzt
    /// Glyphen durch Wörter („plus plus“). Im Sichtschutz ist der Text schon ohne Namen.
    private func show(_ text: String, spoken: String? = nil) {
        toast = text
        lastSpoken = spoken ?? text
        announce(lastSpoken)
        let current = text
        let seconds: Double = UIAccessibility.isVoiceOverRunning ? 10 : 3
        Task { @MainActor in
            try? await Task.sleep(for: .seconds(seconds))
            if self.toast == current { self.toast = nil }
        }
    }

    private func announce(_ text: String) {
        guard UIAccessibility.isVoiceOverRunning else { return }
        UIAccessibility.post(notification: .announcement, argument: text)
    }

    /// Wie `undoText`, aber zum Vorlesen: „Eindruck plus für Ada“. Im Sichtschutz nie Name oder
    /// Wert, auch nicht für die sichtbar bleibende Person: Bei AirPlay kann der Ton über den
    /// Raum laufen (Guardrail 14).
    private func undoSpoken(_ label: String, personId: String?, value: String?) -> String {
        guard !privacyActive, let personId, let value, let e = entry(personId) else { return label }
        return "Eindruck \(Theme.spoken(value)) für \(e.firstName)"
    }

    // MARK: Sitzplan

    func toggleRearrange() {
        rearranging.toggle()
        rearrangeSource = nil
        if rearranging { show("Umsetzen: erst Person, dann Zielplatz antippen") }
    }

    private func rearrangeTap(_ id: String) {
        if let source = rearrangeSource, let target = entry(id) {
            moveSeat(source, col: target.seatCol, row: target.seatRow)
        } else {
            rearrangeSource = id
        }
    }

    func moveSeat(_ person: String, col: UInt32, row: UInt32) {
        guard let course = roster?.lesson.courseId, let day = roster?.lesson.date else { return }
        app.perform { try $0.moveSeat(courseId: course, personId: person, col: col, row: row, on: day) }
        rearrangeSource = nil
        reload()
    }

    func saveSeatLayout(_ layout: SeatLayoutInfo) {
        guard let c = roster?.lesson.courseId else { return }
        app.perform { try $0.setSeatLayout(courseId: c, layout: layout) }
        reload()
    }

    func tapEmptySeat(col: UInt32, row: UInt32) {
        guard rearranging, let source = rearrangeSource else { return }
        moveSeat(source, col: col, row: row)
    }

    // MARK: Stunde

    func setStatus(_ status: String, note: String? = nil) {
        app.perform { try $0.setLessonStatus(lessonId: lessonId, status: status, note: note) }
        reload()
    }
}
