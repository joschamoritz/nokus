import SwiftUI

/// Häkchen-Listen einer Lerngruppe: eine Liste wählen, Personen antippen. Keine Noten; mit Frist
/// stehen danach alle ohne Häkchen unter „Offen“.
struct ChecklistsSheet: View {
    let app: AppModel
    let course: CourseInfo
    @State private var board: CheckBoardInfo?
    @State private var selected: String?
    @State private var editing: ListDraft?
    /// App-weiter Bildschirmwächter (M3)
    private var monitor: PrivacyMonitor { app.privacy }
    @Environment(\.dismiss) private var dismiss

    struct ListDraft: Identifiable {
        var id: String?
        var label: String
        var hasDue: Bool
        var due: Date
    }

    private var index: Int? {
        guard let b = board, let s = selected else { return nil }
        return b.lists.firstIndex { $0.id == s }
    }

    var body: some View {
        NavigationStack {
            Group {
                if app.privacyManual || monitor.screenShared {
                    ContentUnavailableView("Sichtschutz an", systemImage: "eye.slash",
                                           description: Text("Die Häkchen-Listen sind verborgen."))
                } else if let b = board {
                    content(b)
                } else {
                    ProgressView()
                }
            }
            .navigationTitle("Häkchen · \(course.label)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } }
                ToolbarItem(placement: .primaryAction) {
                    Button {
                        editing = ListDraft(id: nil, label: "", hasDue: false,
                                            due: Calendar.current.date(byAdding: .day, value: 7, to: .now) ?? .now)
                    } label: { Label("Neue Liste", systemImage: "plus") }
                }
            }
            .sheet(item: $editing) { draft in
                ChecklistEditSheet(app: app, courseId: course.id, draft: draft) { id in
                    if let id { selected = id }
                    load()
                }
            }
        }
        .onAppear(perform: load)
    }

    @ViewBuilder
    private func content(_ b: CheckBoardInfo) -> some View {
        if b.lists.isEmpty {
            ContentUnavailableView {
                Label { Text("Noch keine Liste") } icon: { EmptyStateIcon(fallback: "checklist") }
            } description: {
                Text("Zum Beispiel für Einverständniserklärungen, Exkursionsgeld oder die Lektüre. Häkchen sind keine Noten und fließen in nichts ein.")
            } actions: {
                Button("Liste anlegen") {
                    editing = ListDraft(id: nil, label: "", hasDue: false, due: .now)
                }
                .buttonStyle(.borderedProminent)
            }
        } else if let i = index {
            let list = b.lists[i]
            List {
                Section {
                    Picker("Liste", selection: Binding(get: { selected ?? "" }, set: { selected = $0 })) {
                        ForEach(b.lists, id: \.id) { l in
                            Text("\(l.label) (\(l.done)/\(l.total))").tag(l.id)
                        }
                    }
                    HStack(alignment: .center, spacing: 12) {
                        VStack(alignment: .leading, spacing: 4) {
                            ProgressStrip(done: Int(list.done), total: Int(list.total))
                            Text("\(list.done) von \(list.total) abgehakt")
                                .font(.footnote.monospacedDigit()).foregroundStyle(Theme.text2)
                        }
                        if !list.due.isEmpty {
                            Spacer(minLength: 8)
                            let pill = duePill(list.due)
                            StatusPill(text: pill.text, kind: pill.kind)
                                .accessibilityLabel("Frist: \(pill.text)")
                        }
                    }
                    .accessibilityElement(children: .combine)
                    HStack {
                        Button("Ändern …") {
                            editing = ListDraft(id: list.id, label: list.label, hasDue: !list.due.isEmpty,
                                                due: ISODay.date(list.due) ?? .now)
                        }
                        Spacer()
                        if list.done < list.total {
                            Button("Alle abhaken") {
                                app.perform { try $0.checkAll(checklistId: list.id, today: ISODay.string(.now)) }
                                load()
                            }
                        }
                    }
                    .buttonStyle(.borderless)
                }
                Section {
                    // Ohne Häkchen zuerst, dann abgehakte; innerhalb beider Gruppen die Reihenfolge der Lerngruppe.
                    // Die Nummer bleibt die Position in der Lerngruppe.
                    ForEach(ordered(b.rows, i), id: \.element.personId) { idx, r in
                        let mark = r.marks[i]
                        Button {
                            app.perform {
                                try $0.setCheck(checklistId: list.id, personId: r.personId, on: mark.isEmpty,
                                                today: ISODay.string(.now))
                            }
                            load()
                        } label: {
                            HStack {
                                Text("\(idx + 1)").monospacedDigit().foregroundStyle(Theme.text3)
                                    .frame(minWidth: 24, alignment: .trailing)
                                Text("\(r.lastName), \(r.firstName)")
                                    .foregroundStyle(mark.isEmpty ? Color.primary : Theme.text2)
                                Spacer()
                                if !mark.isEmpty {
                                    Text(ISODay.short(mark)).font(.caption).foregroundStyle(.secondary)
                                }
                                Image(systemName: mark.isEmpty ? "circle" : "checkmark.circle.fill")
                                    .foregroundStyle(mark.isEmpty ? Color.secondary : Color.accentColor)
                                    .imageScale(.large)
                                    .accessibilityHidden(true)
                            }
                        }
                        .foregroundStyle(.primary)
                        .accessibilityValue(mark.isEmpty ? "nicht abgehakt" : "abgehakt am \(ISODay.short(mark))")
                    }
                } footer: {
                    Text("Antippen setzt oder entfernt das Häkchen. Mit Frist stehen danach alle ohne Häkchen unter „Offen“. Häkchen sind Personendaten: Sie stehen in der Auskunft und werden mit der Löschfrist gelöscht.")
                }
            }
        }
    }

    private func ordered(_ rows: [CheckRowInfo], _ i: Int) -> [(offset: Int, element: CheckRowInfo)] {
        let all = rows.enumerated().map { (offset: $0.offset, element: $0.element) }
        return all.filter { $0.element.marks[i].isEmpty } + all.filter { !$0.element.marks[i].isEmpty }
    }

    private var berlin: Calendar {
        var c = Calendar(identifier: .gregorian)
        c.timeZone = TimeZone(identifier: "Europe/Berlin") ?? .current
        return c
    }

    /// Frist als Pill: überfällig `neg`, ≤ 3 Tage `late`, sonst neutral „bis 18.12.“
    private func duePill(_ due: String) -> (text: String, kind: StatusPill.Kind) {
        guard let d = ISODay.date(due), let today = ISODay.date(ISODay.string(.now)),
              let n = berlin.dateComponents([.day], from: today, to: d).day else {
            return ("bis \(ISODay.short(due))", .neutral)
        }
        if n < 0 {
            return (n == -1 ? "seit 1 Tag überfällig" : "seit \(-n) Tagen überfällig", .neg)
        }
        if n == 0 { return ("heute", .late) }
        if n <= 3 { return (n == 1 ? "noch 1 Tag" : "noch \(n) Tage", .late) }
        return ("bis \(ISODay.short(due))", .neutral)
    }

    private func load() {
        board = app.perform { try $0.checkBoard(courseId: course.id, today: ISODay.string(.now)) }
        if let b = board, !b.lists.contains(where: { $0.id == selected }) {
            selected = b.lists.first?.id
        }
    }
}

/// Liste anlegen oder ändern (Titel, Frist, Löschen).
private struct ChecklistEditSheet: View {
    let app: AppModel
    let courseId: String
    let draft: ChecklistsSheet.ListDraft
    let done: (String?) -> Void
    @State private var label = ""
    @State private var hasDue = false
    @State private var due = Date.now
    @State private var confirmDelete = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                TextField("z. B. Einverständnis zurück", text: $label)
                Section {
                    Toggle("Frist", isOn: $hasDue)
                    if hasDue {
                        DatePicker("bis", selection: $due, displayedComponents: .date)
                            .environment(\.locale, Locale(identifier: "de_DE"))
                    }
                } footer: {
                    Text("Nach der Frist stehen alle ohne Häkchen unter „Offen“.")
                }
                if draft.id != nil {
                    Button("Liste löschen", role: .destructive) { confirmDelete = true }
                }
            }
            .navigationTitle(draft.id == nil ? "Neue Liste" : "Liste ändern")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") {
                        let day: String? = hasDue ? ISODay.string(due) : nil
                        if let id = draft.id {
                            if app.perform({ try $0.updateChecklist(checklistId: id, label: label, due: day) }) != nil {
                                done(id)
                                dismiss()
                            }
                        } else if let id = app.perform({ try $0.addChecklist(courseId: courseId, label: label, due: day) }) {
                            done(id)
                            dismiss()
                        }
                    }
                    .disabled(label.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
            .confirmationDialog("„\(draft.label)“ mit allen Häkchen löschen?", isPresented: $confirmDelete, titleVisibility: .visible) {
                Button("Löschen", role: .destructive) {
                    if let id = draft.id { app.perform { try $0.deleteChecklist(checklistId: id) } }
                    done(nil)
                    dismiss()
                }
            }
            .onAppear {
                label = draft.label
                hasDue = draft.hasDue
                due = draft.due
            }
        }
        .presentationDetents([.medium])
    }
}
