import SwiftUI

// Schnellaktionen an einer Stunde (langer Druck in Tag und Woche): öffnen, entfällt oder
// zurücknehmen, Thema, Thema leer lassen, nichts einzutragen. Eingaben (Grund, Thema) fragt
// ein Dialog ab, der am Elternbild hängt (`lessonPrompts`).

/// Offene Eingabe zu einer Stunde.
struct LessonPrompt: Identifiable {
    enum Kind { case cancel, topic }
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
        if lesson.status == "cancelled" {
            Button { status("planned", nil) } label: {
                Label("Entfall zurücknehmen", systemImage: "arrow.uturn.backward")
            }
        } else {
            Button(role: .destructive) { ask(LessonPrompt(kind: .cancel, lesson: lesson)) } label: {
                Label("Fällt aus …", systemImage: "xmark.circle")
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
            .alert(title, isPresented: Binding(get: { prompt != nil }, set: { if !$0 { prompt = nil } })) {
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
        }
        prompt = nil
        model.lessonsChanged += 1
        model.refreshOpen()
    }
}

extension View {
    func lessonPrompts(model: AppModel, prompt: Binding<LessonPrompt?>) -> some View {
        modifier(LessonPrompts(model: model, prompt: prompt))
    }
}
