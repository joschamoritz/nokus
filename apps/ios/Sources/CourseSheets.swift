import SwiftUI

// MARK: - Notenbaum und Gewichte

/// Notenbaum einer Lerngruppe (aus dem Kursmenü): Gewichte und Rechenart je Bereich.
struct TreeSheet: View {
    let model: GradebookModel
    @State private var editNode: GradeNodeInfo?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let layout = TreeLayout(model: model)
        NavigationStack {
            List {
                Section {
                    if layout.leaves.count >= 2 { shareRow(layout) }
                    ForEach(layout.entries) { e in
                        switch e {
                        case let .node(n, depth, leaf, share):
                            nodeRow(n, depth: depth, leaf: leaf, share: share)
                        case let .sum(_, total, depth):
                            sumRow(total: total, depth: depth)
                        }
                    }
                } header: {
                    Text(model.book.map { "\(GradeLabels.template($0.template)) · \(GradeLabels.scale($0.scale))" } ?? "")
                } footer: {
                    Text("Antippen: Gewicht und Rechenart. Leere Bereiche fallen aus der Rechnung, ihr Gewicht wird anteilig verteilt.")
                }
            }
            .navigationTitle("Notenbaum · \(model.half). Halbjahr")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
            .sheet(item: Binding(get: { editNode.map { NodeBox(node: $0) } }, set: { editNode = $0?.node })) { box in
                NodeEditor(model: model, node: box.node)
            }
        }
    }

    /// Breite der beiden Zahlenspalten (eigenes Gewicht, Anteil an der Note)
    private static let weightColumn: CGFloat = 52
    private static let shareColumn: CGFloat = 64

    /// Oben: Balken mit dem tatsächlichen Anteil jedes Teils an der Note, darunter Unterschrift und Spaltenköpfe
    private func shareRow(_ layout: TreeLayout) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            SegmentBar(parts: layout.leaves.enumerated().map { i, l in
                SegmentBar.Part(value: l.share, color: Tone.accent(i))
            })
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text("So viel zählt jeder Teil an der Note")
                    .accessibilityLabel(Text("So viel zählt jeder Teil an der Note: "
                        + layout.leaves.map { "\($0.label) \(TreeLayout.percent($0.share))" }.joined(separator: ", ")))
                Spacer(minLength: 8)
                Text("Gewicht")
                    .frame(minWidth: Self.weightColumn, alignment: .trailing)
                    .accessibilityHidden(true)
                Text("an der Note")
                    .frame(minWidth: Self.shareColumn, alignment: .trailing)
                    .accessibilityHidden(true)
            }
            .font(.footnote)
            .foregroundStyle(Theme.text3)
        }
        .padding(.vertical, 4)
    }

    private func nodeRow(_ n: GradeNodeInfo, depth: Int, leaf: Int?, share: Double?) -> some View {
        let dropWorst = n.method == "mean_drop_worst"
        return Button { editNode = n } label: {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                RoundedRectangle(cornerRadius: 2)
                    .fill(leaf.map { Tone.accent($0) } ?? Color.clear)
                    .frame(width: 8, height: 8)
                    .alignmentGuide(.firstTextBaseline) { d in d[.bottom] }
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(n.label)
                            .fontWeight(depth == 0 ? .semibold : .regular)
                        if dropWorst {
                            Image(systemName: "arrow.down.to.line").font(.caption).foregroundStyle(Theme.text3)
                        }
                    }
                    if dropWorst {
                        Text("schlechteste zählt nicht")
                            .font(.footnote)
                            .foregroundStyle(Theme.text3)
                    }
                }
                Spacer(minLength: 8)
                if n.locked { Image(systemName: "lock.fill").font(.caption2).foregroundStyle(Theme.text3) }
                Text(TreeLayout.percent(n.weight))
                    .font(.callout.monospaced())
                    .foregroundStyle(Theme.text3)
                    .frame(minWidth: Self.weightColumn, alignment: .trailing)
                Text(share.map { TreeLayout.percent($0) } ?? "")
                    .font(.body.monospaced())
                    .frame(minWidth: Self.shareColumn, alignment: .trailing)
            }
            .padding(.leading, CGFloat(depth) * 16)
        }
        .foregroundStyle(.primary)
        .accessibilityLabel(Text(rowLabel(n, share: share, dropWorst: dropWorst)))
    }

    private func rowLabel(_ n: GradeNodeInfo, share: Double?, dropWorst: Bool) -> String {
        var parts = [n.label, "Gewicht \(TreeLayout.percent(n.weight))"]
        if let share { parts.append("zählt \(TreeLayout.percent(share)) an der Note") }
        if dropWorst { parts.append("schlechteste zählt nicht") }
        if n.locked { parts.append("durch Vorschrift festgelegt") }
        return parts.joined(separator: ", ")
    }

    /// Nach dem letzten Teil einer Ebene, nur wenn die Gewichte nicht 100 % ergeben
    private func sumRow(total: Double, depth: Int) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            StatusPill(text: "ergibt \(TreeLayout.percent(total))", kind: .late)
            Text(total > 0 ? "wird anteilig auf 100\u{00A0}% hochgerechnet" : "Gewichte prüfen")
                .font(.footnote)
                .foregroundStyle(Theme.text3)
        }
        .padding(.leading, CGFloat(depth) * 16 + 16)
        .accessibilityElement(children: .combine)
    }
}

/// Zeilen des Notenbaums in Baumreihenfolge mit dem tatsächlichen Anteil jedes Endteils an der Note.
/// Anteil = Produkt aus Gewicht / Summe der Geschwister entlang des Pfads; eine Ebene mit Summe 0 gibt 0.
private enum TreeEntry: Identifiable {
    case node(GradeNodeInfo, depth: Int, leaf: Int?, share: Double?)
    case sum(parent: String, total: Double, depth: Int)

    var id: String {
        switch self {
        case let .node(n, _, _, _): "n-\(n.id)"
        case let .sum(parent, _, _): "s-\(parent)"
        }
    }
}

private struct TreeLayout {
    struct Leaf {
        let label: String
        let share: Double
    }
    private(set) var entries: [TreeEntry] = []
    private(set) var leaves: [Leaf] = []

    @MainActor init(model: GradebookModel) {
        walk(model, parent: nil, depth: 0, factor: 1)
    }

    @MainActor private mutating func walk(_ model: GradebookModel, parent: String?, depth: Int, factor: Double) {
        let kids = model.children(of: parent)
        guard !kids.isEmpty else { return }
        let sum = kids.reduce(0.0) { $0 + $1.weight }
        for k in kids {
            let part = sum > 0 ? factor * k.weight / sum : 0
            // höchstens drei Ebenen, wie bisher angezeigt
            let grand = depth < 2 ? model.children(of: k.id) : []
            if grand.isEmpty {
                entries.append(.node(k, depth: depth, leaf: leaves.count, share: part * 100))
                leaves.append(Leaf(label: k.label, share: part * 100))
            } else {
                entries.append(.node(k, depth: depth, leaf: nil, share: nil))
                walk(model, parent: k.id, depth: depth + 1, factor: part)
            }
        }
        if abs(sum - 100) > 0.05 {
            entries.append(.sum(parent: parent ?? "root", total: sum, depth: depth))
        }
    }

    /// „50 %“, „12,5 %“: eine Nachkommastelle nur, wenn nötig; geschütztes Leerzeichen
    static func percent(_ v: Double) -> String {
        let r = (v * 10).rounded() / 10
        if r == r.rounded() { return "\(Int(r))\u{00A0}%" }
        return String(format: "%.1f", r).replacingOccurrences(of: ".", with: ",") + "\u{00A0}%"
    }
}

private struct NodeBox: Identifiable {
    let node: GradeNodeInfo
    var id: String { node.id }
}

// MARK: - Personen

/// Personen einer Lerngruppe: ergänzen, umbenennen, austragen (bleiben in früheren Stunden sichtbar).
struct MembersSheet: View {
    let app: AppModel
    let course: CourseInfo
    @State private var people: [MembershipInfo] = []
    @State private var newLast = ""
    @State private var newFirst = ""
    @State private var editing: MembershipInfo?
    @State private var deleting: MembershipInfo?
    @State private var blocked: (p: MembershipInfo, count: Int64)?
    @State private var renaming = false
    @State private var newLabel = ""
    /// B8: Folgen des neuen Namens für Stufe und Notenschlüssel, vor dem Umbenennen bestätigen
    @State private var renameEffects: [String]?
    @State private var deletingCourse = false
    @State private var courseBlocked: Int64?
    @State private var transferring = false
    @Environment(\.dismiss) private var dismiss

    var body: some View { content.privacyGuarded(app, "Die Personenliste") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                Section {
                    ForEach(Array(people.filter { $0.validTo == nil }.enumerated()), id: \.element.personId) { i, p in
                        Button { editing = p } label: {
                            HStack(spacing: 8) {
                                Text("\(i + 1)").font(.callout.monospacedDigit()).foregroundStyle(Theme.text3)
                                    .frame(width: 26, alignment: .trailing)
                                Text("\(p.lastName), \(p.firstName)").foregroundStyle(.primary)
                            }
                        }
                        .swipeActions(edge: .trailing) {
                            Button("Löschen", role: .destructive) { askDelete(p) }
                        }
                    }
                } header: {
                    Text("\(people.filter { $0.validTo == nil }.count) Personen")
                } footer: {
                    Text("Nach links wischen löscht eine Person ohne Einträge, z. B. einen falsch eingelesenen Namen. Wer schon Einträge hat, wird ausgetragen (antippen).")
                }
                let left = people.filter { $0.validTo != nil }
                if !left.isEmpty {
                    Section("Ausgetragen") {
                        ForEach(left, id: \.personId) { p in
                            Button { editing = p } label: {
                                LabeledContent("\(p.lastName), \(p.firstName)", value: "bis \(ISODay.short(p.validTo ?? ""))")
                                    .foregroundStyle(Theme.text2)
                            }
                            .swipeActions(edge: .trailing) {
                                Button("Löschen", role: .destructive) { askDelete(p) }
                            }
                        }
                    }
                }
                if app.courses.contains(where: { $0.id != course.id }) && people.contains(where: { $0.validTo == nil }) {
                    Section {
                        Button("In andere Lerngruppe wechseln …") { transferring = true }
                    } footer: {
                        Text("Kurswechsel, Teilung, Zusammenlegung: Es bleibt dieselbe Person. Ihre Noten bleiben hier und stehen im neuen Notenbuch unter „vorher“.")
                    }
                }
                Section {
                    TextField("Nachname", text: $newLast)
                    TextField("Vorname", text: $newFirst)
                    Button("Aufnehmen") {
                        let n = app.perform {
                            try $0.addPerson(courseId: course.id, lastName: newLast, firstName: newFirst, validFrom: ISODay.string(.now))
                        }
                        if n != nil { newLast = ""; newFirst = ""; refresh() }
                    }
                    .disabled(newLast.trimmingCharacters(in: .whitespaces).isEmpty || newFirst.trimmingCharacters(in: .whitespaces).isEmpty)
                } header: {
                    Text("Person ergänzen")
                } footer: {
                    Text("Ab heute in der Lerngruppe. Ganze Listen fügst du über „Namen hinzufügen“ ein.")
                }
                if !app.isDemo {
                    Section {
                        Button("Umbenennen …") { newLabel = course.label; renaming = true }
                        Button("Lerngruppe löschen …", role: .destructive) {
                            let n = app.perform { try $0.courseEntryCount(courseId: course.id) } ?? 0
                            if n > 0 { courseBlocked = n } else { deletingCourse = true }
                        }
                    } header: {
                        Text("Lerngruppe")
                    } footer: {
                        Text("Löschen geht nur, solange in der Lerngruppe nichts eingetragen ist, z. B. wenn sie aus Versehen beim Stundenplan entstanden ist. Umbenennen geht immer.")
                    }
                }
                if let m = app.message { Text(m).foregroundStyle(Theme.neg) }
            }
            .navigationTitle("Personen · \(course.label)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
            .onAppear(perform: refresh)
            .sheet(item: Binding(get: { editing.map { PersonBox(p: $0) } }, set: { editing = $0?.p }), onDismiss: refresh) { box in
                PersonEditor(app: app, course: course, person: box.p)
            }
            .sheet(isPresented: $transferring, onDismiss: refresh) {
                TransferSheet(app: app, course: course, people: people.filter { $0.validTo == nil })
            }
            .confirmationDialog(deleting.map { "\($0.firstName) \($0.lastName) löschen?" } ?? "",
                                isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
                                titleVisibility: .visible) {
                Button("Löschen", role: .destructive) {
                    if let p = deleting,
                       app.perform({ try $0.deletePerson(courseId: course.id, personId: p.personId) }) != nil {
                        refresh()
                    }
                    deleting = nil
                }
            } message: {
                Text("Die Person hat noch keine Einträge und verschwindet ganz aus \(course.label).")
            }
            .alert(blocked.map { "\($0.p.firstName) \($0.p.lastName) hat schon Einträge" } ?? "",
                   isPresented: Binding(get: { blocked != nil }, set: { if !$0 { blocked = nil } })) {
                Button("Austragen …") { editing = blocked?.p; blocked = nil }
                Button("Abbrechen", role: .cancel) { blocked = nil }
            } message: {
                Text("\(blocked?.count ?? 0) Einträge (Anwesenheit, Eindrücke, Noten …). Beim Austragen bleiben sie erhalten; die Person erscheint ab dem letzten Tag nicht mehr.")
            }
            .alert("Lerngruppe umbenennen", isPresented: $renaming) {
                TextField("Name", text: $newLabel)
                Button("Sichern") {
                    let fx = app.perform { try $0.renameEffects(courseId: course.id, label: newLabel) } ?? []
                    if fx.isEmpty {
                        rename()
                    } else {
                        renameEffects = fx
                    }
                }
                Button("Abbrechen", role: .cancel) {}
            }
            .alert("Rechnung ändert sich", isPresented: Binding(get: { renameEffects != nil }, set: { if !$0 { renameEffects = nil } })) {
                Button("Trotzdem umbenennen") { rename(); renameEffects = nil }
                Button("Abbrechen", role: .cancel) { renameEffects = nil }
            } message: {
                Text((renameEffects ?? []).joined(separator: "\n"))
            }
            .confirmationDialog("\(course.label) löschen?", isPresented: $deletingCourse, titleVisibility: .visible) {
                Button("Löschen", role: .destructive) {
                    if app.perform({ try $0.deleteCourse(courseId: course.id) }) != nil {
                        dismiss()
                        app.reload()
                    }
                }
            } message: {
                Text("Stunden, Stundenplan-Termine und Namensliste dieser Lerngruppe werden entfernt.")
            }
            .alert("In \(course.label) ist schon etwas eingetragen",
                   isPresented: Binding(get: { courseBlocked != nil }, set: { if !$0 { courseBlocked = nil } })) {
                Button("OK", role: .cancel) { courseBlocked = nil }
            } message: {
                Text("\(courseBlocked ?? 0) Einträge (Leistungen, Noten, Anwesenheit, Themen …). Gelöscht werden kann nur eine leere Lerngruppe; umbenennen geht immer.")
            }
        }
    }

    private func rename() {
        if app.perform({ try $0.renameCourse(courseId: course.id, label: newLabel) }) != nil {
            app.reload()
        }
    }

    /// Löschen nur ohne Einträge, sonst Austragen anbieten.
    private func askDelete(_ p: MembershipInfo) {
        let n = app.perform { try $0.personEntryCount(courseId: course.id, personId: p.personId) } ?? 0
        if n > 0 { blocked = (p, n) } else { deleting = p }
    }

    private func refresh() {
        people = app.perform { try $0.memberships(courseId: course.id) } ?? []
    }
}

/// Kurswechsel, Teilung, Zusammenlegung: ausgewählte Personen wechseln ab einem Tag in eine
/// andere Lerngruppe desselben Schuljahres und bleiben dieselbe Person.
private struct TransferSheet: View {
    let app: AppModel
    let course: CourseInfo
    let people: [MembershipInfo]
    @State private var chosen: Set<String> = []
    @State private var target = ""
    @State private var day = Date.now
    @Environment(\.dismiss) private var dismiss

    private var targets: [CourseInfo] { app.courses.filter { $0.id != course.id } }

    var body: some View { content.privacyGuarded(app, "Der Lerngruppenwechsel") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                Section {
                    Picker("Nach", selection: $target) {
                        ForEach(targets, id: \.id) { c in Text(c.label).tag(c.id) }
                    }
                    DatePicker("Ab", selection: $day, displayedComponents: .date)
                } footer: {
                    Text("In \(course.label) ist der Vortag der letzte Tag. Zusammenlegen: aus jeder alten Lerngruppe alle in die neue wechseln. Eine neue Lerngruppe legst du vorher an.")
                }
                Section {
                    Button(chosen.count == people.count ? "Keine" : "Alle") {
                        chosen = chosen.count == people.count ? [] : Set(people.map(\.personId))
                    }
                    ForEach(people, id: \.personId) { p in
                        Toggle("\(p.lastName), \(p.firstName)", isOn: Binding(
                            get: { chosen.contains(p.personId) },
                            set: { if $0 { chosen.insert(p.personId) } else { chosen.remove(p.personId) } }))
                    }
                } header: {
                    Text("\(chosen.count) ausgewählt")
                } footer: {
                    Text("Notizen und Vermerke gehen mit. Die Noten bleiben in \(course.label) und stehen im neuen Notenbuch unter „vorher“; verrechnet wird nichts.")
                }
                if let m = app.message { Text(m).foregroundStyle(Theme.neg) }
            }
            .navigationTitle("Wechseln")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Wechseln") {
                        let ids = people.map(\.personId).filter { chosen.contains($0) }
                        if app.perform({ try $0.transferMembers(fromCourseId: course.id, toCourseId: target,
                                                                 personIds: ids, firstDay: ISODay.string(day)) }) != nil {
                            app.reload()
                            dismiss()
                        }
                    }
                    .disabled(chosen.isEmpty || target.isEmpty)
                }
            }
            .onAppear { if target.isEmpty { target = targets.first?.id ?? "" } }
        }
    }
}

private struct PersonBox: Identifiable {
    let p: MembershipInfo
    var id: String { p.personId }
}

private struct PersonEditor: View {
    let app: AppModel
    let course: CourseInfo
    let person: MembershipInfo
    @State private var last = ""
    @State private var first = ""
    @State private var leaves = false
    @State private var lastDay = Date.now
    @State private var firstDay = Date.now
    @State private var rejoins = false
    @State private var backDay = Date.now
    @State private var pauses: [DateRangeInfo] = []
    @Environment(\.dismiss) private var dismiss

    var body: some View { content.privacyGuarded(app, "Die Person") }

    @ViewBuilder private var content: some View {
        NavigationStack {
            Form {
                Section("Name") {
                    TextField("Nachname", text: $last)
                    TextField("Vorname", text: $first)
                }
                Section {
                    DatePicker("Erster Tag", selection: $firstDay, displayedComponents: .date)
                    Toggle("Ausgetragen", isOn: $leaves)
                        .disabled(rejoins)
                    if leaves {
                        DatePicker("Letzter Tag", selection: $lastDay, displayedComponents: .date)
                    }
                } footer: {
                    Text("Vor dem ersten Tag zählen Stunden und Leistungen für die Person nicht. Ausgetragene Personen bleiben in den Stunden und im Notenbuch bis zu ihrem letzten Tag sichtbar. Gelöscht wird nichts. „Ausgetragen“ ausschalten nimmt den Austritt zurück: Die Person gilt dann durchgehend als Mitglied.")
                }
                // Gegangen und wiedergekommen: die Zeit dazwischen wird eine Pause
                if person.validTo != nil {
                    Section {
                        Toggle("Wiedergekommen", isOn: $rejoins)
                        if rejoins {
                            DatePicker("Wieder da ab", selection: $backDay,
                                       in: (lastDay.addingTimeInterval(86_400))...,
                                       displayedComponents: .date)
                        }
                    } footer: {
                        Text("Die Zeit zwischen dem letzten Tag und der Rückkehr wird eine Pause: keine Anwesenheit, Leistungen darin sind nicht fällig.")
                    }
                }
                if !pauses.isEmpty {
                    Section {
                        ForEach(pauses, id: \.start) { p in
                            HStack {
                                Text("\(ISODay.short(p.start)) – \(ISODay.short(p.end))")
                                Spacer()
                                Button("Aufheben", role: .destructive) {
                                    if app.perform({ try $0.deletePause(courseId: course.id, personId: person.personId, start: p.start) }) != nil {
                                        pauses.removeAll { $0.start == p.start }
                                    }
                                }
                                .buttonStyle(.borderless)
                            }
                        }
                    } header: {
                        Text("Pausen")
                    } footer: {
                        Text("In diesen Zeiten war die Person nicht in der Lerngruppe. „Aufheben“, wenn eine Pause falsch eingetragen ist.")
                    }
                }
                if let m = app.message { Text(m).foregroundStyle(Theme.neg) }
            }
            .navigationTitle("\(person.firstName) \(person.lastName)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") {
                        var ok = true
                        if last != person.lastName || first != person.firstName {
                            ok = app.perform { try $0.renamePerson(personId: person.personId, lastName: last, firstName: first) } != nil
                        }
                        let end = leaves ? ISODay.string(lastDay) : nil
                        if ok, rejoins {
                            // erst den (ggf. geänderten) letzten Tag, dann wieder eintragen
                            if end != person.validTo, let end {
                                ok = app.perform { try $0.endMembership(courseId: course.id, personId: person.personId, lastDay: end) } != nil
                            }
                            if ok {
                                ok = app.perform { try $0.rejoinMembership(courseId: course.id, personId: person.personId, firstDay: ISODay.string(backDay)) } != nil
                            }
                        } else if ok, end != person.validTo {
                            ok = app.perform { try $0.endMembership(courseId: course.id, personId: person.personId, lastDay: end) } != nil
                        }
                        let start = ISODay.string(firstDay)
                        if ok, start != person.validFrom {
                            ok = app.perform { try $0.startMembership(courseId: course.id, personId: person.personId, firstDay: start) } != nil
                        }
                        if ok { dismiss() }
                    }
                }
            }
            .onAppear {
                last = person.lastName
                first = person.firstName
                leaves = person.validTo != nil
                lastDay = person.validTo.flatMap(ISODay.date) ?? .now
                firstDay = ISODay.date(person.validFrom) ?? .now
                backDay = .now
                pauses = person.pauses
            }
        }
    }
}

// MARK: - Zeiträume

/// Halbjahre und Quartalsgrenzen bearbeiten – für das Schuljahr oder eine Lerngruppe.
struct PeriodsForm: View {
    @Bindable var draft: PeriodsDraft

    var body: some View {
        Section {
            PeriodsTimeline(draft: draft)
        }
        Section("1. Halbjahr") {
            DatePicker("Beginn", selection: $draft.h1Start, displayedComponents: .date)
            DatePicker("Ende", selection: $draft.h1End, displayedComponents: .date)
        }
        Section("2. Halbjahr") {
            DatePicker("Beginn", selection: $draft.h2Start, displayedComponents: .date)
            DatePicker("Ende", selection: $draft.h2End, displayedComponents: .date)
        }
        Section {
            Toggle("Quartale", isOn: $draft.quarters)
            if draft.quarters {
                DatePicker("Letzter Tag 1. Quartal", selection: $draft.q1End,
                           in: draft.h1Start...max(draft.h1Start, draft.h1End), displayedComponents: .date)
                DatePicker("Letzter Tag 3. Quartal", selection: $draft.q3End,
                           in: draft.h2Start...max(draft.h2Start, draft.h2End), displayedComponents: .date)
            }
        } footer: {
            Text("Quartale sind Zwischenstände desselben Notenbaums, z. B. für die Quartalsnote der sonstigen Mitarbeit.")
        }
        Section {
            Toggle("Notenschluss 1. Halbjahr", isOn: $draft.close1On)
            if draft.close1On {
                DatePicker("Datum", selection: $draft.close1,
                           in: draft.h1Start...max(draft.h1Start, draft.h1End), displayedComponents: .date)
            }
            Toggle("Notenschluss 2. Halbjahr", isOn: $draft.close2On)
            if draft.close2On {
                DatePicker("Datum", selection: $draft.close2,
                           in: draft.h2Start...max(draft.h2Start, draft.h2End), displayedComponents: .date)
            }
        } header: {
            Text("Notenschluss (optional)")
        } footer: {
            Text("Notenschluss: letzter Tag der Noteneingabe vor der Zeugniskonferenz. Ohne Eintrag gilt das Halbjahresende minus 14 Tage. Drei Wochen vorher erscheint die Abschluss-Prüfliste unter „Offen“.")
        }
    }
}

/// Kleine Zeitleiste über den Datumsfeldern: Schuljahr als ein Balken, 1. Halbjahr in voller,
/// 2. Halbjahr in heller Akzentfarbe; oben Striche für die Quartalsgrenzen, unten für den
/// Notenschluss (ohne Eintrag: Halbjahresende minus 14 Tage, wie im Kern). Nur Anzeige.
private struct PeriodsTimeline: View {
    let draft: PeriodsDraft

    private struct Mark: Identifiable {
        let id: String
        let date: Date
        let label: String
        let top: Bool
    }

    private static let dayMonth: DateFormatter = {
        let f = DateFormatter()
        f.calendar = Calendar(identifier: .gregorian)
        f.locale = Locale(identifier: "de_DE")
        f.timeZone = TimeZone(identifier: "Europe/Berlin")
        f.dateFormat = "dd.MM."
        return f
    }()

    private var start: Date { draft.h1Start }
    private var end: Date { max(draft.h2End, draft.h1Start.addingTimeInterval(86_400)) }

    /// Anteil 0…1 eines Datums auf der Leiste
    private func frac(_ d: Date) -> CGFloat {
        let total = end.timeIntervalSince(start)
        return CGFloat(min(max(d.timeIntervalSince(start) / total, 0), 1))
    }

    private var marks: [Mark] {
        var m: [Mark] = []
        if draft.quarters {
            m.append(Mark(id: "q1", date: draft.q1End, label: "Q1-Ende", top: true))
            m.append(Mark(id: "q3", date: draft.q3End, label: "Q3-Ende", top: true))
        }
        let close1 = draft.close1On ? draft.close1 : max(draft.h1Start, draft.h1End.addingTimeInterval(-14 * 86_400))
        let close2 = draft.close2On ? draft.close2 : max(draft.h2Start, draft.h2End.addingTimeInterval(-14 * 86_400))
        m.append(Mark(id: "c1", date: close1, label: "Notenschluss", top: false))
        m.append(Mark(id: "c2", date: close2, label: "Notenschluss", top: false))
        return m
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            GeometryReader { geo in
                let w = geo.size.width
                let barY: CGFloat = 22
                ZStack(alignment: .topLeading) {
                    Capsule().fill(Theme.line)
                        .frame(width: w, height: 8)
                        .position(x: w / 2, y: barY)
                    segment(from: draft.h1Start, to: draft.h1End, color: Tone.accent(0), width: w, y: barY)
                    segment(from: draft.h2Start, to: draft.h2End, color: Tone.accent(2), width: w, y: barY)
                    ForEach(marks) { mk in
                        let x = w * frac(mk.date)
                        Rectangle().fill(Theme.text2)
                            .frame(width: 1, height: 14)
                            .position(x: x, y: mk.top ? barY - 4 : barY + 4)
                        Text(mk.label)
                            .font(.caption2)
                            .foregroundStyle(Theme.text3)
                            .fixedSize()
                            // feste Höhe der Leiste: Beschriftung wächst nur bis xLarge, damit nichts überlappt
                            .dynamicTypeSize(...DynamicTypeSize.xLarge)
                            .position(x: min(max(x, 34), max(w - 34, 34)), y: mk.top ? 6 : barY + 18)
                    }
                }
            }
            .frame(height: 48)
            HStack(spacing: 14) {
                LegendItem(color: Tone.accent(0),
                           text: "1. Hj. \(Self.dayMonth.string(from: draft.h1Start))–\(Self.dayMonth.string(from: draft.h1End))")
                LegendItem(color: Tone.accent(2),
                           text: "2. Hj. \(Self.dayMonth.string(from: draft.h2Start))–\(Self.dayMonth.string(from: draft.h2End))")
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text("Zeitleiste: 1. Halbjahr \(Self.dayMonth.string(from: draft.h1Start)) bis \(Self.dayMonth.string(from: draft.h1End)), 2. Halbjahr \(Self.dayMonth.string(from: draft.h2Start)) bis \(Self.dayMonth.string(from: draft.h2End))"))
        .accessibilityValue(Text(marks.map { "\($0.label) \(Self.dayMonth.string(from: $0.date))" }.joined(separator: ", ")))
    }

    private func segment(from a: Date, to b: Date, color: Color, width w: CGFloat, y: CGFloat) -> some View {
        let x0 = w * frac(a)
        let x1 = w * frac(max(a, b))
        let len = max(x1 - x0, 2)
        return Capsule().fill(color)
            .frame(width: len, height: 8)
            .position(x: x0 + len / 2, y: y)
    }
}

/// Zeitraum-Werte als Zustand mit Laden und Sichern.
@MainActor
@Observable
final class PeriodsDraft {
    // @Observable verlangt eine Variable je Zeile
    var h1Start = Date.now
    var h1End = Date.now
    var h2Start = Date.now
    var h2End = Date.now
    var quarters = false
    var q1End = Date.now
    var q3End = Date.now
    var close1On = false
    var close1 = Date.now
    var close2On = false
    var close2 = Date.now

    /// Zeiträume und eingetragenen Notenschluss laden (`course` leer = Schuljahr).
    func load(_ p: PeriodsInfo, app: AppModel, course: String?) {
        load(p)
        guard let y = app.schoolYear else { return }
        let c1 = app.perform { try $0.gradeCloseEntry(schoolYearId: y.id, courseId: course, half: 1) } ?? nil
        let c2 = app.perform { try $0.gradeCloseEntry(schoolYearId: y.id, courseId: course, half: 2) } ?? nil
        close1On = c1 != nil
        close2On = c2 != nil
        // Vorschlag ohne Eintrag: Halbjahresende minus 14 Tage
        close1 = c1.flatMap(ISODay.date) ?? max(h1Start, h1End.addingTimeInterval(-14 * 86400))
        close2 = c2.flatMap(ISODay.date) ?? max(h2Start, h2End.addingTimeInterval(-14 * 86400))
    }

    func load(_ p: PeriodsInfo) {
        h1Start = ISODay.date(p.half1Start) ?? .now
        h1End = ISODay.date(p.half1End) ?? .now
        h2Start = ISODay.date(p.half2Start) ?? .now
        h2End = ISODay.date(p.half2End) ?? .now
        quarters = p.q1End != nil
        // Vorschlag ohne Grenze: Mitte des Halbjahres
        q1End = p.q1End.flatMap(ISODay.date) ?? h1Start.addingTimeInterval(h1End.timeIntervalSince(h1Start) / 2)
        q3End = p.q3End.flatMap(ISODay.date) ?? h2Start.addingTimeInterval(h2End.timeIntervalSince(h2Start) / 2)
    }

    func save(_ app: AppModel, course: String?) -> Bool {
        guard let y = app.schoolYear else { return false }
        let ok = app.perform { (s: NokusStore) throws -> Void in
            try s.setPeriods(
                schoolYearId: y.id, courseId: course,
                half1Start: ISODay.string(h1Start), half1End: ISODay.string(h1End),
                half2Start: ISODay.string(h2Start), half2End: ISODay.string(h2End),
                q1End: quarters ? ISODay.string(q1End) : nil, q3End: quarters ? ISODay.string(q3End) : nil)
            try s.setGradeClose(schoolYearId: y.id, courseId: course, half: 1,
                                dateValue: close1On ? ISODay.string(close1) : nil)
            try s.setGradeClose(schoolYearId: y.id, courseId: course, half: 2,
                                dateValue: close2On ? ISODay.string(close2) : nil)
        } != nil
        app.refreshOpen()
        return ok
    }
}

/// Zeiträume des Schuljahres (Einstellungen).
struct SchoolPeriodsView: View {
    let app: AppModel
    @State private var draft = PeriodsDraft()
    @State private var saved = false
    /// Lerngruppen, die eine eigene Grenze brauchen (z. B. Sachsen 12)
    @State private var hints: [String] = []

    var body: some View {
        Form {
            if !hints.isEmpty {
                Section {
                    ForEach(hints, id: \.self) { Label($0, systemImage: "calendar.badge.exclamationmark") }
                }
            }
            PeriodsForm(draft: draft)
            Section {
                Button("Sichern") { saved = draft.save(app, course: nil) }.bold()
                if saved { Label("Gesichert", systemImage: "checkmark.circle").foregroundStyle(Theme.pos) }
                if let m = app.message { Text(m).foregroundStyle(Theme.neg) }
            } footer: {
                Text("Gilt für alle Lerngruppen ohne eigene Zeiträume. Abweichungen (z. B. Q2 mit früherem Ende) legst du im Notenbuch der Lerngruppe unter Kurseinstellungen fest.")
            }
        }
        .navigationTitle("Zeiträume")
        .onChange(of: saved) {
            if saved { AccessibilityNotification.Announcement("Gesichert").post() }
        }
        .onAppear {
            if let y = app.schoolYear, let p = app.perform({ try $0.schoolPeriods(schoolYearId: y.id) }) {
                draft.load(p, app: app, course: nil)
                hints = app.perform { try $0.periodHints(schoolYearId: y.id) } ?? []
            }
        }
    }
}

/// Zeiträume einer Lerngruppe (z. B. Q2: Notenschluss im Januar, Unterricht bis zum Abitur).
struct CoursePeriodsSheet: View {
    let app: AppModel
    let course: CourseInfo
    @State private var draft = PeriodsDraft()
    @State private var own = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Toggle("Eigene Zeiträume", isOn: $own)
                } footer: {
                    Text("Für Lerngruppen mit kürzerem Schuljahr, z. B. die Q2: Halbjahr mit früherem Notenschluss, Unterricht nur bis zum Ende des 2. Halbjahres. Danach entstehen keine Stunden mehr; Stunden mit Einträgen bleiben erhalten.")
                }
                if own {
                    PeriodsForm(draft: draft)
                }
                if let m = app.message { Text(m).foregroundStyle(Theme.neg) }
            }
            .navigationTitle("Zeiträume · \(course.label)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") {
                        let ok = own
                            ? draft.save(app, course: course.id)
                            : app.perform { try $0.clearCoursePeriods(courseId: course.id) } != nil
                        if ok { dismiss() }
                    }
                }
            }
            .onAppear {
                if let p = app.perform({ try $0.periods(courseId: course.id) }) {
                    draft.load(p, app: app, course: course.id)
                    own = p.courseSpecific
                }
            }
        }
    }
}

// MARK: - Zeitraum sperren

/// Fahrt, Praktikum, Exkursion: Stunden ausgewählter Lerngruppen in einem Zeitraum entfallen.
struct CourseEventSheet: View {
    let app: AppModel
    var onDone: () -> Void = {}
    @State private var label = ""
    @State private var start = Date.now
    @State private var end = Date.now
    @State private var chosen: Set<String> = []
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Anlass, z. B. Klassenfahrt, Praktikum", text: $label)
                    DatePicker("Von", selection: $start, displayedComponents: .date)
                    DatePicker("Bis", selection: $end, in: start..., displayedComponents: .date)
                }
                Section("Betroffene Lerngruppen") {
                    ForEach(app.sortedCourses, id: \.id) { c in
                        Button {
                            if chosen.contains(c.id) { chosen.remove(c.id) } else { chosen.insert(c.id) }
                        } label: {
                            HStack {
                                Text(c.label).foregroundStyle(.primary)
                                Spacer()
                                if chosen.contains(c.id) {
                                    Image(systemName: "checkmark").foregroundStyle(Theme.accent)
                                        .accessibilityHidden(true)
                                }
                            }
                        }
                        .accessibilityAddTraits(chosen.contains(c.id) ? .isSelected : [])
                    }
                }
                if let m = app.message { Text(m).foregroundStyle(Theme.neg) }
            }
            .navigationTitle("Zeitraum sperren")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sperren") {
                        guard let y = app.schoolYear else { return }
                        let text = label.trimmingCharacters(in: .whitespaces)
                        let ok = app.perform {
                            try $0.addCourseEvent(schoolYearId: y.id, courseIds: Array(chosen), start: ISODay.string(start),
                                                  end: ISODay.string(end), label: text.isEmpty ? "Ereignis" : text)
                        } != nil
                        if ok { onDone(); dismiss() }
                    }
                    .disabled(chosen.isEmpty)
                }
            }
        }
    }
}
