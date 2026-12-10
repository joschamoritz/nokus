import SwiftUI

// Schnellaktionen an einer Stunde (langer Druck in Tag und Woche): öffnen, entfällt oder
// zurücknehmen, Thema, Thema leer lassen, nichts einzutragen. Eingaben (Grund, Thema) fragt
// ein Dialog ab, der am Elternbild hängt (`lessonPrompts`).

/// Offene Eingabe zu einer Stunde.
struct LessonPrompt: Identifiable {
    enum Kind { case cancel, topic, move }
    let kind: Kind
    let lesson: LessonInfo
    var id: String { "\(kind)-\(lesson.id)" }
}

/// Menüeinträge für eine Stunde.
struct LessonQuickMenu: View {
    let model: AppModel
    let lesson: LessonInfo
    let open: () -> Void
    let ask: (LessonPrompt) -> Void

    private var past: Bool { lesson.date <= ISODay.string(.now) }

    var body: some View {
        Button { open() } label: { Label("Stunde öffnen", systemImage: "list.bullet") }
        if lesson.status == "moved" {
            // verlegt: Einträge stehen in der neuen Stunde
        } else if lesson.status == "cancelled" {
            Button { status("planned", nil) } label: {
                Label("Entfall zurücknehmen", systemImage: "arrow.uturn.backward")
            }
        } else {
            Button(role: .destructive) { ask(LessonPrompt(kind: .cancel, lesson: lesson)) } label: {
                Label("Fällt aus …", systemImage: "xmark.circle")
            }
            Button { ask(LessonPrompt(kind: .move, lesson: lesson)) } label: {
                Label("Verlegen …", systemImage: "calendar.badge.clock")
            }
            if lesson.impressions == 0, lesson.absent == 0, lesson.topic.isEmpty {
                Button(role: .destructive) {
                    model.perform { try $0.deleteLesson(lessonId: lesson.id) }
                    done()
                } label: { Label("Zusatzstunde löschen", systemImage: "trash") }
            }
            if lesson.status != "special" {
                Button { status("special", "Sonderform") } label: {
                    Label("Sonderform (Exkursion, Klausur …)", systemImage: "star")
                }
            } else {
                Button { status("planned", nil) } label: {
                    Label("Normale Stunde", systemImage: "arrow.uturn.backward")
                }
            }
            Button { ask(LessonPrompt(kind: .topic, lesson: lesson)) } label: {
                Label(lesson.topic.isEmpty ? "Thema eintragen …" : "Thema ändern …", systemImage: "text.cursor")
            }
            if lesson.topic.isEmpty, past {
                Button {
                    model.perform { try $0.setNoTopic(lessonId: lesson.id, on: true, today: ISODay.string(.now)) }
                    done()
                } label: { Label("Thema leer lassen", systemImage: "text.badge.minus") }
            }
            if past, lesson.impressions == 0, lesson.absent == 0 {
                Button {
                    model.perform { try $0.setNothingToRecord(lessonId: lesson.id, on: true, today: ISODay.string(.now)) }
                    done()
                } label: { Label("Nichts einzutragen", systemImage: "checkmark.circle") }
            }
        }
    }

    private func status(_ s: String, _ note: String?) {
        model.perform { try $0.setLessonStatus(lessonId: lesson.id, status: s, note: note) }
        done()
    }

    private func done() {
        model.lessonsChanged += 1
        model.refreshOpen()
    }
}

/// Dialoge der Schnellaktionen (Grund für den Entfall, Thema).
struct LessonPrompts: ViewModifier {
    let model: AppModel
    @Binding var prompt: LessonPrompt?
    @State private var text = ""

    func body(content: Content) -> some View {
        content
            .sheet(item: Binding(get: { prompt?.kind == .move ? prompt : nil }, set: { if $0 == nil { prompt = nil } })) { p in
                LessonTimeSheet(model: model, lesson: p.lesson, day: ISODay.date(p.lesson.date) ?? .now)
            }
            .alert(title, isPresented: Binding(get: { prompt != nil && prompt?.kind != .move }, set: { if !$0 { prompt = nil } })) {
                TextField(prompt?.kind == .topic ? "Thema" : "Grund (optional)", text: $text)
                Button(prompt?.kind == .topic ? "Sichern" : "Entfällt") { commit() }
                Button("Abbrechen", role: .cancel) { prompt = nil }
            } message: {
                if let p = prompt {
                    Text("\(p.lesson.courseLabel) · \(ISODay.short(p.lesson.date)) · \(p.lesson.start)–\(p.lesson.end)")
                }
            }
            .onChange(of: prompt?.id) {
                text = prompt?.kind == .topic ? prompt?.lesson.topic ?? "" : ""
            }
    }

    private var title: String {
        prompt?.kind == .topic ? "Thema der Stunde" : "Stunde fällt aus"
    }

    private func commit() {
        guard let p = prompt else { return }
        let t = text.trimmingCharacters(in: .whitespaces)
        switch p.kind {
        case .cancel:
            model.perform { try $0.setLessonStatus(lessonId: p.lesson.id, status: "cancelled", note: t.isEmpty ? nil : t) }
        case .topic:
            model.perform { try $0.setTopic(lessonId: p.lesson.id, topic: t) }
        case .move:
            break
        }
        prompt = nil
        model.lessonsChanged += 1
        model.refreshOpen()
    }
}

/// Zusatzstunde anlegen (`lesson` leer) oder eine Stunde verlegen.
struct LessonTimeSheet: View {
    let model: AppModel
    let lesson: LessonInfo?
    @State var day: Date
    /// WebUntis-Zusatztermin: Zeit und Raum vorbelegen
    var extra: DeviationInfo? = nil
    /// nach dem Anlegen (z. B. den Zusatztermin ausblenden)
    var onSaved: (() -> Void)? = nil
    @State private var courseId = ""
    @State private var start = Date.now
    @State private var end = Date.now
    @State private var periods = ""
    @State private var room = ""
    @State private var note = ""
    @Environment(\.dismiss) private var dismiss

    private var moving: Bool { lesson != nil }

    var body: some View {
        NavigationStack {
            Form {
                if let l = lesson {
                    Section {
                        LabeledContent(l.courseLabel, value: "bisher \(ISODay.short(l.date)), \(l.start)–\(l.end)")
                    }
                } else {
                    Picker("Lerngruppe", selection: $courseId) {
                        ForEach(model.courses, id: \.id) { c in Text(c.label).tag(c.id) }
                    }
                }
                Section {
                    DatePicker("Tag", selection: $day, displayedComponents: .date)
                    DatePicker("Beginn", selection: $start, displayedComponents: .hourAndMinute)
                    DatePicker("Ende", selection: $end, displayedComponents: .hourAndMinute)
                    if !moving {
                        TextField("Stunden (Nr., z. B. 3, 4)", text: $periods)
                            .keyboardType(.numbersAndPunctuation)
                        TextField("Raum", text: $room)
                        TextField("Hinweis (z. B. Nachholstunde)", text: $note)
                    }
                } footer: {
                    Text(moving
                         ? "Fehlen, Eindrücke, Merker und Thema gehen in die Stunde am neuen Termin. Die alte Stunde bleibt als „verlegt“ stehen, damit der Stundenplan sie nicht neu anlegt."
                         : "Für Nachhol-, Vertretungs- oder Zusatzstunden. Ein späterer Stundenplanwechsel lässt sie stehen.")
                }
                if let m = model.message { Text(m).foregroundStyle(Theme.neg) }
            }
            .navigationTitle(moving ? "Stunde verlegen" : "Zusatzstunde")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(moving ? "Verlegen" : "Anlegen", action: save).bold()
                        .disabled(!moving && courseId.isEmpty)
                }
            }
            .onAppear {
                if courseId.isEmpty { courseId = lesson?.courseId ?? model.courses.first?.id ?? "" }
                start = Self.clock(lesson?.start ?? extra?.start ?? "08:00", on: day)
                end = Self.clock(lesson?.end ?? extra?.end ?? "09:30", on: day)
                if let x = extra, room.isEmpty { room = x.room }
            }
        }
    }

    private func save() {
        let s = Self.hm(start)
        let e = Self.hm(end)
        let d = ISODay.string(day)
        let ok: Bool
        if let l = lesson {
            ok = model.perform { try $0.moveLesson(lessonId: l.id, day: d, start: s, end: e) } != nil
        } else {
            let p = periods.split(whereSeparator: { " ,;".contains($0) }).compactMap { UInt32($0) }
            let n = note.trimmingCharacters(in: .whitespaces)
            ok = model.perform {
                try $0.addLesson(courseId: courseId, day: d, start: s, end: e, periods: p, room: room, note: n.isEmpty ? nil : n)
            } != nil
        }
        guard ok else { return }
        onSaved?()
        model.lessonsChanged += 1
        model.refreshOpen()
        dismiss()
    }

    /// Uhrzeit als „09:45“
    private static func hm(_ d: Date) -> String {
        let c = Calendar.current.dateComponents([.hour, .minute], from: d)
        return String(format: "%02d:%02d", c.hour ?? 0, c.minute ?? 0)
    }

    /// „09:45“ als Uhrzeit am Tag `day`.
    private static func clock(_ hm: String, on day: Date) -> Date {
        let parts = hm.split(separator: ":").compactMap { Int($0) }
        guard parts.count >= 2 else { return day }
        return Calendar.current.date(bySettingHour: parts[0], minute: parts[1], second: 0, of: day) ?? day
    }
}

extension View {
    func lessonPrompts(model: AppModel, prompt: Binding<LessonPrompt?>) -> some View {
        modifier(LessonPrompts(model: model, prompt: prompt))
    }
}
