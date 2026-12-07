import SwiftUI

// Abschluss-Prüfliste (20 Konzept/Abschluss-Prüfliste.md): „Offen“ in der Seitenleiste ab drei
// Wochen vor dem Notenschluss, „Abschluss prüfen …“ jederzeit im Notenbuch. Die Liste kommt aus
// dem Kern (closingOverview / closingCheck), hier wird nur angezeigt.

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

/// „Offen“ in der Seitenleiste: alle Lerngruppen, deren Notenschluss naht.
struct ClosingListView: View {
    @Bindable var model: AppModel
    let onOpen: (ClosingCourseInfo, ClosingItemInfo) -> Void
    @State private var monitor = PrivacyMonitor()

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
            } else if model.closing.isEmpty {
                ContentUnavailableView("Nichts offen", systemImage: "checkmark.circle")
            } else {
                List {
                    ForEach(model.closing, id: \.courseId) { c in
                        ClosingSections(app: model, course: c, showTitle: true,
                                        onOpen: { onOpen(c, $0) }, changed: { model.refreshClosing() })
                    }
                    Section {
                    } footer: {
                        Text("NoKuS prüft nur und setzt nichts selbst. Die Liste erscheint drei Wochen vor dem Notenschluss und verschwindet mit dem Halbjahresende.")
                    }
                }
            }
        }
        .navigationTitle("Offen")
        .onAppear {
            monitor.refresh()
            model.refreshClosing()
        }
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
        model.app.refreshClosing()
    }
}
