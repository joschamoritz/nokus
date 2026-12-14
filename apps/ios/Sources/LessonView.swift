import SwiftUI

/// Stundenansicht (UX-Konzept 3A–3B, DESIGN.md: Personenzeile, Werteleiste, Anwesenheit, Sichtschutz).
struct LessonView: View {
    @State private var model: LessonModel
    @State private var commenting = false
    @State private var commentText = ""
    @State private var editingRoom = false
    @Environment(\.horizontalSizeClass) private var sizeClass

    /// iPhone im Hochformat: knapper Kopf, Zeilen ohne Verlaufspunkte
    private var compact: Bool { sizeClass == .compact }

    init(app: AppModel, lessonId: String) {
        _model = State(initialValue: LessonModel(app: app, lessonId: lessonId))
    }

    /// App-weiter Bildschirmwächter (M3)
    private var privacy: PrivacyMonitor { model.app.privacy }
    private var privacyOn: Bool { model.privacyManual || privacy.screenShared }

    /// Name dieser Person im Sichtschutz verbergen? Wie in der Liste: nur die ausgewählte Person
    /// bleibt sichtbar, wenn „Im Sichtschutz Ausgewählte zeigen“ an ist.
    private func nameHidden(_ personId: String?) -> Bool {
        privacyOn && !(model.showSelectedInPrivacy && personId != nil && model.selected == personId)
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            if privacyOn { privacyBanner }
            Group {
                switch model.layout {
                case .list: list
                case .seats: SeatingView(model: model, hidden: privacyOn)
                }
            }
            .frame(maxHeight: .infinity)
            // Werteleiste als eigene Leiste am unteren Rand (Design-Prüfung iOS 26, B1): Liste und
            // Sitzplan laufen darunter, das System liefert Abstand und den Scroll-Rand-Effekt.
            // Keine Toolbar: zwölf Knöpfe in eigenen Glaskapseln wären zu viel Glas (Guardrail 2).
            .scrollEdgeEffectStyle(.hard, for: .bottom)
            .safeAreaBar(edge: .bottom) {
                VStack(spacing: 6) {
                    // Hinweis über der Leiste: Liste und Sitzplan verschieben sich nicht
                    if let t = model.toast {
                        toastView(t)
                    }
                    ValueBar(model: model, privacyOn: privacyOn, comment: openComment)
                }
                .animation(.easeOut(duration: 0.2), value: model.toast)
            }
        }
        .navigationTitle(model.roster?.lesson.courseLabel ?? "Stunde")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                Picker("Ansicht", selection: $model.layout) {
                    ForEach(LessonModel.Layout.allCases, id: \.self) { Text($0.rawValue) }
                }
                .pickerStyle(.segmented)
                .fixedSize()   // keine feste Breite: wächst mit Dynamic Type (Design-Prüfung, B2)
            }
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Toggle("Nach Eingabe weiterspringen", isOn: $model.autoAdvance)
                    Toggle("Im Sichtschutz Ausgewählte zeigen", isOn: $model.showSelectedInPrivacy)
                    Divider()
                    Button("Sitzplan-Raum …") { editingRoom = true }
                    Divider()
                    if model.roster?.lesson.status == "cancelled" {
                        Button("Stunde findet statt") { model.setStatus("planned") }
                    } else {
                        Button("Stunde entfällt") { model.setStatus("cancelled", note: "entfällt") }
                        Button("Sonderform (Exkursion, Klausur …)") { model.setStatus("special", note: "Sonderform") }
                    }
                } label: {
                    Label("Stunde", systemImage: "ellipsis.circle")
                }
            }
        }
        .sheet(isPresented: $commenting) { commentSheet }
        .sheet(isPresented: $editingRoom) { SeatRoomSheet(model: model) }
        .sheet(item: Binding(get: { model.lateEditor.map(PersonIdBox.init) }, set: { model.lateEditor = $0?.id })) { box in
            LateMinutesSheet(model: model, personId: box.id, hideName: nameHidden(box.id))
        }
        .confirmationDialog(
            model.entry(model.confirmAbsent).map { (e: RosterEntryInfo) -> String in
                nameHidden(e.personId) ? "Diese Person hat in dieser Stunde einen Eindruck" : "\(e.firstName) hat in dieser Stunde einen Eindruck"
            } ?? "",
            isPresented: Binding(get: { model.confirmAbsent != nil }, set: { if !$0 { model.confirmAbsent = nil } }),
            titleVisibility: .visible
        ) {
            Button("Eindruck entfernen, fehlt eintragen", role: .destructive) { model.markAbsentRemovingImpression() }
            Button("Abbrechen", role: .cancel) { model.confirmAbsent = nil }
        } message: {
            Text("Wer fehlt, hat keinen Eindruck. Beides lässt sich rückgängig machen.")
        }
        .onAppear { privacy.refresh() }
        // Hinweise (Toast) nennen im Sichtschutz keine Namen (Audit F-7c48d02812)
        // Beim Einschalten verschwinden Hinweis und Rückfrage, die schon einen Namen zeigen (M1, L4)
        .onChange(of: privacyOn, initial: true) { _, on in
            model.privacyActive = on
            if on { model.privacyStarted() }
        }
        // Haptik mit fester Bedeutung: leises Tippen für jeden gespeicherten Eintrag, Warnung bei Abweisung.
        // Unsichtbar für die Klasse, auch bei Spiegelung; folgt der Systemeinstellung.
        .sensoryFeedback(.selection, trigger: model.saved)
        .sensoryFeedback(.warning, trigger: model.rejected)
    }

    // MARK: Kopf

    private var header: some View {
        // Auf dem iPhone stehen die Zahlen unter dem Stundenkopf statt daneben
        let layout = compact
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 16))
        return layout {
            if let l = model.roster?.lesson {
                VStack(alignment: .leading, spacing: 2) {
                    // Kurs immer sichtbar: Das Segment in der Titelleiste verdrängt den Titel
                    // (Design-Prüfung iOS 26, A3). Kein Personenbezug, bleibt auch im Sichtschutz.
                    Text(l.courseLabel)
                        .font(.title3.weight(.semibold))   // ≈ 19–20 pt, wächst mit Dynamic Type
                        .kerning(-0.2)
                        .lineLimit(1)
                        .accessibilityAddTraits(.isHeader)
                    Text("\(ISODay.short(l.date)) · \(Labels.periods(l.periods)) · \(l.start)–\(l.end) · \(l.room)")
                        .font(.subheadline).foregroundStyle(Theme.text2)
                    // Kursbuch in NoKuS: Thema von Hand, sonst nur Anzeige
                    if model.app.courseBookOn {
                        TopicField(app: model.app, lessonId: l.id, initial: l.topic) { model.app.refreshOpen() }
                            .frame(maxWidth: 360)
                    } else if !l.topic.isEmpty {
                        Text(l.topic).font(.headline)
                    }
                    if l.status != "planned" {
                        Text([Labels.status(l.status), l.statusNote].compactMap { $0 }.joined(separator: " · "))
                            .font(.subheadline).foregroundStyle(Theme.neg)
                    }
                }
            }
            if !compact { Spacer() }
            counters
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16).padding(.vertical, 10)
        .background(Theme.sunk)
    }

    /// Vier ruhige Zähler nebeneinander: Zahl (Mono, Semibold) über Wort (caption, text-3).
    /// „fehlt“ in `neg`, „verspätet“ in `late`, nur wenn > 0. Ohne Animation (DESIGN.md: Stunde).
    private var counters: some View {
        let present = model.presentCount
        let absent = model.absentCount
        let late = model.lateCount
        let impressions = model.impressionCount
        return ViewThatFits(in: .horizontal) {
            counterRow(present: present, absent: absent, late: late, impressions: impressions, strip: true)
            counterRow(present: present, absent: absent, late: late, impressions: impressions, strip: false)
            // Große Schrift am iPhone: zwei Reihen
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
                GridRow {
                    counter("\(present)", "da")
                    counter("\(absent)", "fehlt", color: absent > 0 ? Theme.neg : Color.primary)
                }
                GridRow {
                    counter("\(late)", "verspätet", color: late > 0 ? Theme.late : Color.primary)
                    counter("\(impressions) von \(present)", "Eindrücke")
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(present) da, \(absent) fehlt, \(late) verspätet, \(impressions) von \(present) mit Eindruck")
    }

    private func counterRow(present: Int, absent: Int, late: Int, impressions: Int, strip: Bool) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 16) {
            counter("\(present)", "da")
            counter("\(absent)", "fehlt", color: absent > 0 ? Theme.neg : Color.primary)
            counter("\(late)", "verspätet", color: late > 0 ? Theme.late : Color.primary)
            VStack(alignment: .leading, spacing: 1) {
                HStack(alignment: .firstTextBaseline, spacing: 3) {
                    Text("\(impressions)").font(.subheadline.monospacedDigit().weight(.semibold))
                    Text("von \(present)").font(.caption.monospacedDigit()).foregroundStyle(Theme.text3)
                }
                HStack(spacing: 6) {
                    Text("Eindrücke").font(.caption).foregroundStyle(Theme.text3)
                    if strip && present > 0 {
                        ProgressStrip(done: impressions, total: present, color: Theme.accent, height: 4)
                            .frame(width: 40)
                    }
                }
            }
        }
        .fixedSize()
    }

    private func counter(_ value: String, _ label: String, color: Color = .primary) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(value).font(.subheadline.monospacedDigit().weight(.semibold)).foregroundStyle(color)
            Text(label).font(.caption).foregroundStyle(Theme.text3)
        }
    }

    private var privacyBanner: some View {
        PrivacyPill(shared: privacy.screenShared, manual: model.privacyManual,
                    extra: model.showSelectedInPrivacy ? model.entry(model.selected).map { "sichtbar: \($0.firstName) \($0.lastName)" } : nil) {
            model.privacyManual = false
        }
        .padding(.vertical, 6)
    }

    // MARK: Liste

    private var list: some View {
        ScrollViewReader { proxy in
            List {
                ForEach(model.entries, id: \.personId) { e in
                    PersonRow(entry: e,
                              selected: model.selected == e.personId,
                              hidden: privacyOn && !(model.showSelectedInPrivacy && model.selected == e.personId),
                              onAttendance: { model.tapAttendance(e.personId) })
                        .contentShape(Rectangle())
                        .onTapGesture { model.tapPerson(e.personId) }
                        .listRowBackground(model.selected == e.personId ? Theme.accentSoft : Color.clear)
                        .id(e.personId)
                        .contextMenu {
                            if e.attendance == "absent" {
                                Button("Entschuldigt") { model.setExcused(e.personId, "yes") }
                                Button("Unentschuldigt") { model.setExcused(e.personId, "no") }
                                Button("Offen") { model.setExcused(e.personId, "open") }
                            }
                            LateMenu(model: model, personId: e.personId)
                        }
                        .swipeActions(edge: .trailing) {
                            Button("Kommentar") {
                                model.selected = e.personId
                                openComment()
                            }
                            .tint(Theme.accent)
                        }
                }
            }
            .listStyle(.plain)
            .onChange(of: model.selected) { _, new in
                if let new { withAnimation { proxy.scrollTo(new, anchor: .center) } }
            }
        }
    }

    private func toastView(_ text: String) -> some View {
        HStack {
            Text(text)
            Spacer()
            if !model.undoStack.isEmpty {
                Button("Rückgängig") { model.undo() }.bold()
            }
        }
        .font(.subheadline)
        .foregroundStyle(Color(white: 0.96))
        .padding(.horizontal, 16).frame(height: 44)
        .background(Color(white: 0.16), in: RoundedRectangle(cornerRadius: 10))
        .padding(.horizontal, 16).padding(.bottom, 6)
        .transition(.move(edge: .bottom).combined(with: .opacity))
    }

    // MARK: Kommentar

    private func openComment() {
        commentText = model.entry(model.selected)?.comment ?? ""
        commenting = true
    }

    /// Gespeicherter Kommentar im Sichtschutz verborgen: nicht bearbeitbar
    private var commentLocked: Bool {
        guard let e = model.entry(model.selected) else { return false }
        return nameHidden(e.personId) && !e.comment.isEmpty
    }

    /// Im Sichtschutz (Audit X-9e30596306): Name wie in der Werteleiste durch „Ausgewählte Person“
    /// ersetzt; ein schon gespeicherter Kommentar bleibt verborgen und wird nicht überschrieben.
    private var commentSheet: some View {
        NavigationStack {
            Form {
                if let e = model.entry(model.selected) {
                    let hidden = nameHidden(e.personId)
                    if hidden && !e.comment.isEmpty {
                        Section {
                            Text("Der gespeicherte Kommentar bleibt im Sichtschutz verborgen.")
                                .foregroundStyle(.secondary)
                        } header: {
                            Text("Ausgewählte Person")
                        }
                    } else {
                        Section {
                            TextField("Kommentar", text: $commentText, axis: .vertical)
                                .lineLimit(3...6)
                            SnippetChips(app: model.app, text: $commentText)
                        } header: {
                            Text(hidden ? "Ausgewählte Person" : "\(e.firstName) \(e.lastName)")
                        }
                    }
                    Section {
                        Text("Nur Beobachtungen zur Leistung. Keine Gesundheitsdaten oder Gründe für Fehlzeiten.")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                }
            }
            .navigationTitle("Kommentar")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { commenting = false } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") {
                        model.setComment(commentText)
                        commenting = false
                    }
                    .disabled(commentLocked)
                }
            }
        }
        .presentationDetents([.medium])
    }
}

// MARK: - Personenzeile

struct PersonRow: View {
    let entry: RosterEntryInfo
    let selected: Bool
    let hidden: Bool
    let onAttendance: () -> Void
    @Environment(\.horizontalSizeClass) private var sizeClass

    var body: some View {
        let compact = sizeClass == .compact
        HStack(spacing: compact ? 8 : 12) {
            if hidden {
                RoundedRectangle(cornerRadius: 4).fill(Theme.hover).frame(width: compact ? 160 : 220, height: 14)
                Spacer()
            } else {
                AttendanceButton(state: entry.attendance, minutes: entry.lateMinutes, action: onAttendance)
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(entry.lastName), \(entry.firstName)")
                        .font(.system(size: 17, weight: selected ? .semibold : .medium))
                        .foregroundStyle(entry.attendance == "absent" ? Theme.text3 : .primary)
                    if !entry.comment.isEmpty {
                        Text(entry.comment).font(.footnote).foregroundStyle(Theme.text2).lineLimit(1)
                    }
                }
                .frame(minWidth: compact ? 0 : 200, alignment: .leading)
                .layoutPriority(1)
                ForEach(entry.marks, id: \.self) { MarkTag(kind: $0) }
                Spacer(minLength: 0)
                // Verlaufspunkte nur, wo Platz ist; auf dem iPhone im Profil
                if !compact {
                    DotTrack(history: entry.history)
                        .frame(width: 150, height: 28)
                }
                ValueChip(value: entry.impression, placeholder: selected && entry.attendance != "absent")
            }
        }
        .frame(minHeight: 54)
    }
}

struct PersonIdBox: Identifiable {
    let id: String
}

/// Langer Druck auf eine Person: Verspätung mit Minuten setzen oder ändern (auch nachträglich).
struct LateMenu: View {
    let model: LessonModel
    let personId: String

    var body: some View {
        Section("Verspätet") {
            ForEach([5, 10, 15, 20, 30, 45], id: \.self) { m in
                Button("\(m) Minuten") { model.setLateMinutes(personId, m) }
            }
            Button("Andere Minuten …") { model.lateEditor = personId }
        }
    }
}

/// Eigene Minutenzahl für eine Verspätung.
struct LateMinutesSheet: View {
    let model: LessonModel
    let personId: String
    /// Sichtschutz: Titel ohne Namen (Audit X-c2005acaba)
    var hideName = false
    @State private var minutes = 5
    @Environment(\.dismiss) private var dismiss

    private var title: String {
        guard !hideName, let e = model.entry(personId) else { return "Verspätung" }
        return "\(e.firstName) \(e.lastName)"
    }

    var body: some View {
        NavigationStack {
            Form {
                Stepper("\(minutes) Minuten", value: $minutes, in: 1...240)
            }
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") { model.setLateMinutes(personId, minutes); dismiss() }
                }
            }
            .onAppear {
                if let e = model.entry(personId), e.attendance == "late", e.lateMinutes > 0 {
                    minutes = Int(e.lateMinutes)
                }
            }
        }
        .presentationDetents([.height(220)])
    }
}

struct AttendanceButton: View {
    let state: String
    let minutes: UInt32
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 4) {
                ZStack {
                    switch state {
                    case "absent":
                        Circle().fill(Theme.negSoft).overlay(Circle().stroke(Theme.neg, lineWidth: 1.6))
                        Image(systemName: "xmark").font(.system(size: 11, weight: .bold)).foregroundStyle(Theme.neg)
                    case "late":
                        Circle().fill(Theme.lateSoft).overlay(Circle().stroke(Theme.late, lineWidth: 1.6))
                        Image(systemName: "clock").font(.system(size: 11, weight: .bold)).foregroundStyle(Theme.late)
                    default:
                        Circle().stroke(Theme.lineStrong, lineWidth: 1.4)
                        Circle().fill(Theme.text3).frame(width: 4, height: 4)
                    }
                }
                .frame(width: 24, height: 24)
                if state == "absent" { Text("fehlt").font(.caption).foregroundStyle(Theme.neg) }
                if state == "late" { Text("+\(minutes)′").font(.caption.monospacedDigit()).foregroundStyle(Theme.late) }
            }
            .frame(minWidth: 44, minHeight: 44, alignment: .leading)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Text(state == "absent" ? "Anwesenheit: fehlt" : state == "late" ? "Anwesenheit: verspätet" : "Anwesenheit: anwesend"))
        .accessibilityHint(Text("Doppeltippen zum Ändern"))
    }
}

struct ValueChip: View {
    let value: String?
    var placeholder = false

    var body: some View {
        Group {
            if let v = value {
                Text(Theme.glyph(v))
                    .font(.system(size: 15, weight: .semibold, design: .monospaced))
                    .foregroundStyle(Theme.level(v) > 0 ? Theme.pos : Theme.level(v) < 0 ? Theme.neg : Theme.text2)
                    .frame(width: 38, height: 28)
                    .background(RoundedRectangle(cornerRadius: 6).fill(v == "++" ? Theme.posSoft : v == "--" ? Theme.negSoft : Color.clear))
                    .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.level(v) > 0 ? Theme.posLine : Theme.level(v) < 0 ? Theme.negLine : Theme.lineStrong, lineWidth: 1))
            } else if placeholder {
                Text("?").font(.system(size: 15, weight: .semibold, design: .monospaced))
                    .foregroundStyle(Theme.accent)
                    .frame(width: 38, height: 28)
                    .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.accent, style: StrokeStyle(lineWidth: 1, dash: [3, 3])))
            } else {
                Color.clear.frame(width: 38, height: 28)
            }
        }
    }
}

struct MarkTag: View {
    let kind: String
    var body: some View {
        Label(kind == "homework_missing" ? "HA fehlt" : "Material fehlt", systemImage: kind == "homework_missing" ? "book.closed" : "backpack")
            .font(.caption)
            .padding(.horizontal, 6).padding(.vertical, 3)
            .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.lineStrong))
            .foregroundStyle(Theme.text2)
    }
}

/// Punktreihe: eine Position je Stunde, die Höhe zeigt den Wert (DESIGN.md, Punktreihe).
struct DotTrack: View {
    let history: [String]
    var maxDots = 14

    var body: some View {
        Canvas { ctx, size in
            let items = Array(history.suffix(maxDots))
            let mid = size.height / 2
            // ++/−− liegen zwei Stufen von der Mitte; der Punktradius (3,5) plus Rand für den
            // Ring muss noch in die Fläche passen, sonst schneidet der Canvas oben und unten ab.
            let step = max(0, (mid - 4.5) / 2)
            ctx.stroke(Path { p in p.move(to: CGPoint(x: 0, y: mid)); p.addLine(to: CGPoint(x: size.width, y: mid)) },
                       with: .color(Theme.line), style: StrokeStyle(lineWidth: 1, dash: [2, 3]))
            let gap = items.count > 1 ? min(10, size.width / CGFloat(items.count)) : 10
            for (i, v) in items.enumerated() {
                let x = size.width - CGFloat(items.count - i) * gap + gap / 2
                if v.isEmpty {
                    ctx.stroke(Path { p in p.move(to: CGPoint(x: x - 2, y: mid)); p.addLine(to: CGPoint(x: x + 2, y: mid)) },
                               with: .color(Theme.lineStrong), lineWidth: 1)
                    continue
                }
                let lv = Theme.level(v)
                let y = mid - CGFloat(lv) * step
                let rect = CGRect(x: x - 3.5, y: y - 3.5, width: 7, height: 7)
                let color = lv > 0 ? Theme.pos : lv < 0 ? Theme.neg : Theme.text2
                if lv == 0 {
                    ctx.stroke(Path(ellipseIn: rect), with: .color(color), lineWidth: 1.4)
                } else {
                    ctx.fill(Path(ellipseIn: rect), with: .color(color))
                }
            }
        }
        .accessibilityLabel(Text("\(history.filter { !$0.isEmpty }.count) Eindrücke"))
    }
}

// MARK: - Werteleiste

struct ValueBar: View {
    @Bindable var model: LessonModel
    let privacyOn: Bool
    let comment: () -> Void

    @Environment(\.horizontalSizeClass) private var sizeClass

    private let values = ["++", "+", "o", "-", "--"]

    var body: some View {
        Group {
            if sizeClass == .compact { compactBody } else { regularBody }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        // Kein eigener Hintergrund: Die Leiste sitzt in `safeAreaBar`, der Scroll-Rand-Effekt
        // (hart) hält sie über der Liste lesbar.
    }

    /// iPhone (DESIGN.md, Breite < 700): alle fünf Werte immer sichtbar in voller Breite,
    /// Modus und Werkzeuge als knappe Reihe darüber, Seltenes im Menü (Design-Prüfung iOS 26, A1).
    private var compactBody: some View {
        VStack(spacing: 6) {
            HStack(spacing: 6) {
                Text(contextLine)
                    .font(.footnote).foregroundStyle(Theme.text2)
                    .lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if isMarking {
                    // Schnellmarkierung: „Fertig“ ist die eine Akzentaktion (DESIGN.md)
                    Button("Fertig") { model.mode = .person }
                        .buttonStyle(.borderedProminent)
                        .frame(minHeight: 44)
                } else {
                    compactModeToggle
                    compactIcon("Kommentar", "text.bubble") { comment() }
                    compactIcon("Entfernen", "delete.left") { model.clearImpression() }
                    Menu {
                        Button { model.mode = .mark("homework_missing") } label: { Label("HA fehlt markieren", systemImage: "book.closed") }
                        Button { model.mode = .mark("material_missing") } label: { Label("Material fehlt markieren", systemImage: "backpack") }
                        Divider()
                        Button { model.privacyManual.toggle() } label: {
                            Label(model.privacyManual ? "Sichtschutz aus" : "Sichtschutz", systemImage: model.privacyManual ? "eye" : "eye.slash")
                        }
                        if model.layout == .seats {
                            Button { model.toggleRearrange() } label: {
                                Label(model.rearranging ? "Umsetzen beenden" : "Umsetzen", systemImage: "arrow.left.arrow.right")
                            }
                        }
                    } label: {
                        Image(systemName: "ellipsis")
                            .foregroundStyle(.primary)
                            .frame(width: 44, height: 44)
                            .toolFrame()
                    }
                    .accessibilityLabel("Weitere Werkzeuge")
                }
            }
            HStack(spacing: 6) {
                ForEach(Array(values.enumerated()), id: \.offset) { i, v in
                    valueButton(v, key: i + 1, width: nil)
                }
            }
        }
    }

    private var isMarking: Bool {
        if case .mark = model.mode { return true }
        return false
    }

    /// Person | Stempel als ein Knopf mit zwei Zuständen; der aktive Modus steht im Symbol.
    private var compactModeToggle: some View {
        let stamp = model.mode == .stamp
        return Button { model.mode = stamp ? .person : .stamp } label: {
            Image(systemName: stamp ? "seal.fill" : "person")
                .frame(width: 44, height: 44)
                .foregroundStyle(stamp ? Color(uiColor: .systemBackground) : .primary)
                .background(RoundedRectangle(cornerRadius: 10).fill(stamp ? Color.primary : Color(uiColor: .systemBackground)))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(Theme.lineStrong))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(stamp ? "Modus: Stempel" : "Modus: Person")
        .accessibilityHint("Wechselt zwischen Person und Stempel")
    }

    private func compactIcon(_ title: String, _ icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon).frame(width: 44, height: 44).toolFrame()
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
    }

    private var regularBody: some View {
        VStack(spacing: 4) {
            Text(contextLine)
                .font(.footnote).foregroundStyle(Theme.text2)
                .frame(maxWidth: .infinity, alignment: .leading)
            // Bei schmaler Breite (geteilter Bildschirm) seitlich verschiebbar statt abgeschnitten
            ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                modeButton("Person", systemImage: "person", active: model.mode == .person) { model.mode = .person }
                modeButton("Stempel", systemImage: "seal", active: model.mode == .stamp) { model.mode = .stamp }
                Divider().frame(height: 44)
                ForEach(Array(values.enumerated()), id: \.offset) { i, v in
                    valueButton(v, key: i + 1, width: 82)
                }
                Divider().frame(height: 44)
                iconButton("Kommentar", "text.bubble") { comment() }
                iconButton("Entfernen", "delete.left") { model.clearImpression() }
                Spacer(minLength: 6)
                markButton("homework_missing", "HA", "book.closed")
                markButton("material_missing", "Material", "backpack")
                iconButton(model.privacyManual ? "Sichtschutz aus" : "Sichtschutz", model.privacyManual ? "eye" : "eye.slash") {
                    model.privacyManual.toggle()
                }
                if model.layout == .seats {
                    iconButton(model.rearranging ? "Fertig" : "Umsetzen", "arrow.left.arrow.right") { model.toggleRearrange() }
                }
            }
            }
        }
    }

    private var contextLine: String {
        switch model.mode {
        case .stamp:
            if let v = model.stampValue { return "Stempel \(Theme.glyph(v)) · Personen antippen" }
            return "Stempel: erst einen Wert wählen"
        case .mark(let kind):
            return "\(kind == "homework_missing" ? "HA fehlt" : "Material fehlt") · Personen antippen, erneutes Antippen hebt auf"
        case .person:
            guard let e = model.entry(model.selected) else { return "Person antippen, dann Wert" }
            let name = privacyOn && !model.showSelectedInPrivacy ? "Ausgewählte Person" : e.firstName
            return model.autoAdvance ? "Eindruck für \(name) · danach weiter zur nächsten ohne Eintrag" : "Eindruck für \(name)"
        }
    }

    /// `width: nil` = teilt sich die Breite mit den anderen Werten (iPhone).
    private func valueButton(_ v: String, key: Int, width: CGFloat?) -> some View {
        let active = model.mode == .stamp && model.stampValue == v
        let lv = Theme.level(v)
        return Button { model.tapValue(v) } label: {
            VStack(spacing: 2) {
                Text(Theme.glyph(v)).font(.system(size: 24, weight: .semibold, design: .monospaced))
                Text("\(key)").font(.caption2.monospacedDigit()).foregroundStyle(active ? Color.white.opacity(0.8) : Theme.text3)
            }
            .frame(minWidth: width ?? 44, maxWidth: width ?? .infinity, minHeight: 64, maxHeight: 64)
            .contentShape(Rectangle())
            .foregroundStyle(active ? .white : (lv > 0 ? Theme.pos : lv < 0 ? Theme.neg : Theme.text2))
            .background(RoundedRectangle(cornerRadius: 10).fill(active ? Color.primary : (v == "++" ? Theme.posSoft : v == "--" ? Theme.negSoft : Color(uiColor: .systemBackground))))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(lv > 0 ? Theme.posLine : lv < 0 ? Theme.negLine : Theme.lineStrong, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .keyboardShortcut(KeyEquivalent(Character("\(key)")), modifiers: [])
        .accessibilityLabel(Text("Eindruck \(v)"))
    }

    private func modeButton(_ title: String, systemImage: String, active: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 2) {
                Image(systemName: systemImage)
                Text(title).font(.caption2)
            }
            .frame(width: 66, height: 64)
            .foregroundStyle(active ? Color(uiColor: .systemBackground) : .primary)
            .background(RoundedRectangle(cornerRadius: 10).fill(active ? Color.primary : Color(uiColor: .systemBackground)))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(Theme.lineStrong))
        }
        .buttonStyle(.plain)
    }

    private func markButton(_ kind: String, _ title: String, _ icon: String) -> some View {
        let active = model.mode == .mark(kind)
        return Button { model.mode = active ? .person : .mark(kind) } label: {
            VStack(spacing: 2) {
                Image(systemName: icon)
                Text(title).font(.caption2)
            }
            .frame(width: 64, height: 64)
            .foregroundStyle(active ? Color.white : Color.primary)
            .background(RoundedRectangle(cornerRadius: 10).fill(active ? Theme.accent : Color(uiColor: .systemBackground)))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(Theme.lineStrong))
        }
        .buttonStyle(.plain)
    }

    private func iconButton(_ title: String, _ icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 2) {
                Image(systemName: icon)
                Text(title).font(.caption2).lineLimit(1)
            }
            .padding(.horizontal, 4)
            .frame(minWidth: 64, minHeight: 64)
            .toolFrame()
        }
        .buttonStyle(.plain)
    }
}

private extension View {
    /// Einheitlicher Rahmen für alle Hilfsknöpfe der Werteleiste (Design-Prüfung, C3): gefüllt,
    /// damit sie ohne Leistenhintergrund über der Liste lesbar bleiben.
    func toolFrame() -> some View {
        self
            .background(RoundedRectangle(cornerRadius: 10).fill(Color(uiColor: .systemBackground)))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(Theme.lineStrong))
            .contentShape(RoundedRectangle(cornerRadius: 10))
    }
}
