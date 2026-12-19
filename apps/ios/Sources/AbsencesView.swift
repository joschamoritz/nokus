import SwiftUI

enum ExcusedLabels {
    static func text(_ s: String) -> String {
        switch s {
        case "yes": "entschuldigt"
        case "no": "unentschuldigt"
        default: "offen"
        }
    }
}

/// Fehlzeiten einer Lerngruppe im Halbjahr: Summen je Person, antippen für die einzelnen Fehltage.
struct AbsencesSheet: View {
    let app: AppModel
    let course: CourseInfo
    let start: String
    let end: String
    let title: String
    @State private var rows: [AbsenceTotalsInfo] = []
    @State private var sort: Sort = .name
    @Environment(\.dismiss) private var dismiss

    /// Nur die Anzeige-Reihenfolge, lokal
    enum Sort: String, CaseIterable {
        case name = "Name"
        case most = "Meiste Stunden"
        case open = "Offen zuerst"
    }

    /// Reihenfolge nach Auswahl; bei Gleichstand bleibt die Namensreihenfolge (stabil)
    private var sorted: [AbsenceTotalsInfo] {
        let indexed = Array(rows.enumerated())
        switch sort {
        case .name:
            return rows
        case .most:
            return indexed.sorted { a, b in
                a.element.total != b.element.total ? a.element.total > b.element.total : a.offset < b.offset
            }.map(\.element)
        case .open:
            return indexed.sorted { a, b in
                if a.element.open != b.element.open { return a.element.open > b.element.open }
                if a.element.total != b.element.total { return a.element.total > b.element.total }
                return a.offset < b.offset
            }.map(\.element)
        }
    }

    var body: some View {
        NavigationStack {
            PrivacyGuard(app: app, what: "Die Fehlzeitenliste") {
            List {
                Section {
                    ForEach(sorted, id: \.personId) { r in
                        NavigationLink {
                            AbsenceDetail(app: app, course: course, person: r, start: start, end: end)
                        } label: {
                            row(r)
                        }
                    }
                } footer: {
                    Text("Gezählt werden Einzelstunden (eine Doppelstunde = 2). Gründe oder Atteste speichert NoKuS bewusst nicht (Anlage 3 VO-DV I).")
                }
            }
            }
            .navigationTitle("Fehlzeiten · \(title)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } }
                ToolbarItem(placement: .primaryAction) {
                    Menu {
                        Picker("Sortieren", selection: $sort) {
                            ForEach(Sort.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                        }
                    } label: {
                        Label("Sortieren", systemImage: "arrow.up.arrow.down")
                    }
                }
            }
            .onAppear(perform: refresh)
        }
    }

    /// Name mit kleinen farbigen Teilzahlen darunter | Balken | Summe in Mono
    private func row(_ r: AbsenceTotalsInfo) -> some View {
        let parts = AbsenceParts(excused: Int(r.excused), unexcused: Int(r.unexcused), open: Int(r.open))
        return HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text("\(r.lastName), \(r.firstName)")
                if r.total > 0 && !parts.shown.isEmpty {
                    HStack(spacing: 8) {
                        ForEach(parts.shown, id: \.short) { p in
                            HStack(spacing: 3) {
                                Text("\(p.count)").fontWeight(.semibold).foregroundStyle(p.color)
                                Text(p.short).foregroundStyle(Theme.text3)
                            }
                        }
                    }
                    .font(.caption.monospacedDigit())
                }
            }
            .layoutPriority(1)
            Spacer(minLength: 8)
            if r.total > 0 {
                SegmentBar(parts: parts.bar, height: 6)
                    .frame(minWidth: 40, maxWidth: 120)
            }
            Text(r.total == 0 ? "–" : "\(r.total) Std.")
                .font(.body.monospacedDigit())
                .foregroundStyle(r.total == 0 ? Theme.text3 : Color.primary)
                .frame(minWidth: 56, alignment: .trailing)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(r.firstName) \(r.lastName), " + parts.sentence(total: Int(r.total)))
    }

    private func refresh() {
        rows = app.perform { try $0.absenceTotals(courseId: course.id, start: start, end: end) } ?? []
    }
}

private struct AbsenceDetail: View {
    let app: AppModel
    let course: CourseInfo
    let person: AbsenceTotalsInfo
    let start: String
    let end: String
    @State private var entries: [AbsenceEntryInfo] = []

    /// Summen aus den Einträgen, damit die Zusammenfassung nach einer Statusänderung stimmt
    private var parts: AbsenceParts {
        func sum(_ state: String) -> Int {
            entries.filter { $0.excused == state }.reduce(0) { $0 + Int($1.periods) }
        }
        return AbsenceParts(excused: sum("yes"), unexcused: sum("no"),
                            open: entries.filter { $0.excused != "yes" && $0.excused != "no" }
                                .reduce(0) { $0 + Int($1.periods) })
    }

    // Eigener Schutz: Ob die geschobene Ansicht verschwindet, wenn der Schutz der Liste greift,
    // hängt von SwiftUI ab (Audit X-a6d7963e70). Name im Titel steht im geschützten Teil.
    var body: some View { content.privacyGuarded(app, "Die Fehlzeiten") }

    @ViewBuilder private var content: some View {
        List {
            if entries.isEmpty {
                Text("Keine Fehlzeiten in diesem Zeitraum.").foregroundStyle(.secondary)
            } else {
                Section { summary }
            }
            ForEach(entries, id: \.lessonId) { e in
                HStack {
                    VStack(alignment: .leading) {
                        Text(ISODay.short(e.date))
                        Text("\(e.start) · \(e.periods) Std.").font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Picker("Status", selection: Binding(get: { e.excused }, set: { set(e, $0) })) {
                        Text("offen").tag("open")
                        Text("entschuldigt").tag("yes")
                        Text("unentschuldigt").tag("no")
                    }
                    .pickerStyle(.menu)
                }
            }
        }
        .navigationTitle("\(person.firstName) \(person.lastName)")
        .onAppear(perform: refresh)
    }

    /// Summe, Balken entschuldigt · unentschuldigt · offen, Legende ohne Nullen (wie im Schülerprofil)
    private var summary: some View {
        let p = parts
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 12) {
                Text("\(p.total) Std.").font(.title3.monospacedDigit().weight(.semibold))
                SegmentBar(parts: p.bar, height: 6)
                    .frame(maxWidth: 200)
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) {
                    ForEach(p.shown, id: \.short) { x in LegendItem(color: x.color, text: "\(x.count) \(x.label)") }
                }
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(p.shown, id: \.short) { x in LegendItem(color: x.color, text: "\(x.count) \(x.label)") }
                }
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(p.sentence(total: p.total))
    }

    private func set(_ e: AbsenceEntryInfo, _ state: String) {
        app.perform { try $0.setExcused(lessonId: e.lessonId, personId: person.personId, excused: state) }
        refresh()
    }

    private func refresh() {
        entries = app.perform {
            try $0.absenceEntries(courseId: course.id, personId: person.personId, start: start, end: end)
        } ?? []
    }
}

/// Zusammensetzung der Fehlzeiten: entschuldigt (pos) · unentschuldigt (neg) · offen (late), Nullen entfallen
private struct AbsenceParts {
    struct Part {
        let count: Int
        let color: Color
        let label: String
        let short: String
    }
    let excused: Int
    let unexcused: Int
    let open: Int

    var total: Int { excused + unexcused + open }

    var shown: [Part] {
        [Part(count: excused, color: Theme.pos, label: "entschuldigt", short: "entsch."),
         Part(count: unexcused, color: Theme.neg, label: "unentschuldigt", short: "unent."),
         Part(count: open, color: Theme.late, label: "offen", short: "offen")]
            .filter { $0.count > 0 }
    }

    var bar: [SegmentBar.Part] { shown.map { SegmentBar.Part(value: Double($0.count), color: $0.color) } }

    /// Ein Satz für VoiceOver
    func sentence(total: Int) -> String {
        if total == 0 { return "keine Fehlzeiten" }
        let detail = shown.map { "\($0.count) \($0.label)" }.joined(separator: ", ")
        return detail.isEmpty ? "\(total) Stunden" : "\(total) Stunden, davon \(detail)"
    }
}

// MARK: - Fristen

/// Fristen unter „Offen“: Mahnungen (2. Halbjahr), Zeugnisvermerke (1. Halbjahr, Sek I und EF),
/// Quartalsrückmeldungen (Q-Phase). Erledigte bleiben zum Zurücknehmen aufklappbar.
struct DeadlinesSection: View {
    let app: AppModel
    var changed: () -> Void = {}
    @State private var items: [DeadlineInfo] = []
    @State private var showDone = false

    var body: some View {
        let open = items.filter { $0.doneOn == nil }
        let done = items.filter { $0.doneOn != nil }
        Group {
            if !items.isEmpty {
                Section {
                    ForEach(open, id: \.id) { i in row(i) }
                    if !done.isEmpty {
                        DisclosureGroup("\(done.count) erledigt", isExpanded: $showDone) {
                            ForEach(done, id: \.id) { i in row(i) }
                        }
                    }
                } header: {
                    Text("Fristen")
                } footer: {
                    Text(LandNames.code(land) == "NI"
                         ? "NoKuS erinnert nur. Ob die Versetzung gefährdet ist, entscheidet die Konferenz (EB-WeSchVO Nr. 2.7)."
                         : LandNames.code(land) == "BY"
                         ? "NoKuS erinnert nur. In Bayern gibt es im 2. Halbjahr keine feste Frist: Die Schule unterrichtet „möglichst frühzeitig“ (Art. 75 Abs. 1 BayEUG)."
                         : LandNames.code(land) == "BW"
                         ? "NoKuS erinnert nur. In Baden-Württemberg gibt es für das Gymnasium keine Benachrichtigungspflicht bei Gefährdung der Versetzung; im 1. Halbjahr gehört ein Gesprächshinweis in die Halbjahresinformation (§ 4 Abs. 2 NVO)."
                         : LandNames.code(land) == "HE"
                         ? "NoKuS erinnert nur. In Hessen ist die Benachrichtigung schriftlich, mit Beratungsangebot und Durchschrift zur Schülerakte (§ 23 Abs. 2 VOGSV); in der Oberstufe gibt es keine Frist."
                         : LandNames.code(land) == "RP"
                         ? "NoKuS erinnert nur. In Rheinland-Pfalz erhalten die Eltern eine schriftliche Mitteilung mit Gesprächsangebot; in den Klassen 9 und 10 statt des Zeugnisvermerks gesondert (§ 77 ÜSchO). In der Qualifikationsphase gibt es keine Frist."
                         : LandNames.code(land) == "SL"
                         ? "NoKuS erinnert nur. Im Saarland steht der Vermerk im Halbjahreszeugnis; im 2. Halbjahr erhalten die Eltern eine schriftliche Mitteilung nach Anlage 12 (§ 16 GymZeugnO). In der Hauptphase gibt es keine Frist."
                         : LandNames.code(land) == "SH"
                         ? "NoKuS erinnert nur. In Schleswig-Holstein steht der Hinweis auf die Gefährdung der Versetzung „gegebenenfalls“ im Halbjahreszeugnis (§ 7 Abs. 1 Nr. 3 ZVO), nur in den Jahrgangsstufen 6, 9, 10 und in der Einführungsphase (§ 3 Abs. 2 OAPVO). Im 2. Halbjahr und in der Qualifikationsphase gibt es keine Frist."
                         : LandNames.code(land) == "BB"
                         ? "NoKuS erinnert nur. In Brandenburg wird die Gefährdung in den Jahrgangsstufen bis 10 im Halbjahreszeugnis vermerkt. Zeichnet sie sich erst im 2. Halbjahr ab, benachrichtigt die Schule die Eltern schriftlich, in der Regel zehn Wochen vor der Zeugnisausgabe, und lädt zum Beratungsgespräch ein (VV-Leistungsbewertung Nr. 4 Abs. 3). In der Qualifikationsphase gibt es keine Frist."
                         : LandNames.code(land) == "BE"
                         ? "NoKuS erinnert nur. In Berlin gibt es keinen Zeugnisvermerk und keine feste Frist: Die Schule informiert „rechtzeitig“ über eine Versetzungsgefährdung (§ 3 Nr. 8 Sek I-VO, in der Einführungsphase § 18 Abs. 1 VO-GO) und legt Fördermaßnahmen schriftlich fest (§ 31 Abs. 8 Sek I-VO). In der Qualifikationsphase gibt es keine Versetzung und keine Frist."
                         : LandNames.code(land) == "HH"
                         ? "NoKuS erinnert nur. In Hamburg rücken die Jahrgangsstufen 5 bis 10 auf, eine Versetzung gibt es erst aus der 10 in die Studienstufe. Bei „mangelhaft“ oder schlechter schließt die Schule eine Lern- und Fördervereinbarung, in der Regel zu Beginn eines Schulhalbjahres; bei erheblicher Verschlechterung kann die Förderung auch im laufenden Halbjahr einsetzen (§ 4, § 6 Abs. 4 VO-BF). In der Studienstufe erinnert NoKuS nicht."
                         : LandNames.code(land) == "HB"
                         ? "NoKuS erinnert nur. Am Gymnasium in Bremen wird nur am Ende der Jahrgangsstufe 9 und der Einführungsphase versetzt. Ist die Versetzung wegen mangelhafter oder ungenügender Leistungen gefährdet, begründest du das vor den Osterferien schriftlich, und Schülerin oder Schüler und Eltern werden schriftlich informiert (§ 11 GymVO, § 17 GyO-VO). Einen Zeugnisvermerk gibt es nicht; in der Qualifikationsphase erinnert NoKuS nicht."
                         : LandNames.code(land) == "MV"
                         ? "NoKuS erinnert nur. In Mecklenburg-Vorpommern gilt die Versetzung als gefährdet, wenn zu einem Stichtag der Notendurchschnitt in einem Fach 4,5 oder schlechter ist. Die Erziehungsberechtigten werden bis zum 30. April schriftlich unterrichtet und beraten, bei epochalem Unterricht im ersten Halbjahr bis zum 30. November (§ 3 VersVO). Bis Jahrgangsstufe 9 erinnert NoKuS außerdem an die Information der Erziehungsberechtigten über die Leistungen zum 30. November und zum 30. April (§ 2 Abs. 2 LeistBewVO). Den Notenausgleich prüft NoKuS nicht; in der Qualifikationsphase erinnert NoKuS nicht. Lässt sich dort ein Halbjahr wegen häufiger Versäumnisse voraussichtlich nicht beurteilen, teilst du das umgehend der Schulleitung mit und weist Schülerin oder Schüler und Erziehungsberechtigte unverzüglich schriftlich darauf hin (§ 14 Abs. 3 APVO M-V). Fehlzeiten in deinen Fächern darfst du auf einer erlaubten privaten Anlage führen (Anlage 2 Nr. I Nr. 10 SchulDSVO M-V)."
                         : LandNames.code(land) == "ST"
                         ? "NoKuS erinnert nur. In Sachsen-Anhalt kommt bei gefährdeter Versetzung ein Hinweis ins Halbjahreszeugnis; tritt die Gefährdung später auf, benachrichtigt die Schule die Erziehungsberechtigten bis spätestens zehn Wochen vor Ausgabe der Jahreszeugnisse schriftlich (§ 13 VersetzVO, Schuljahrgänge 5 bis 9). In der Einführungsphase kommt der Hinweis ebenfalls ins Halbjahreszeugnis (Nr. 4.1.2 RdErl. Zeugnisse); im 2. Halbjahr informierst du bei absehbar nicht ausreichender Note und beteiligst die Erziehungsberechtigten (Nr. 2.3 RdErl. Leistungsbewertung). In der Qualifikationsphase erinnert NoKuS nicht."
                         : LandNames.code(land) == "TH"
                         ? "NoKuS erinnert nur. In Thüringen wird die Gefährdung im Halbjahreszeugnis vermerkt, in den Klassenstufen 6 bis 10 einschließlich der Einführungsphase (§ 60 Abs. 5 ThürSchulO). Danach unterrichtet die Schule die Eltern „möglichst frühzeitig“ schriftlich (§ 18 Abs. 1). In der Qualifikationsphase gibt es keine Versetzung und keine Frist."
                         : "NoKuS erinnert nur. Ob eine Benachrichtigung nötig ist, entscheidest du.")
                }
            } else if LandNames.code(land) == "SN" {
                // Sachsen: keine Vermerk- oder Mitteilungspflicht bei gefährdeter Versetzung
                Section {
                    Text("Keine Fristen").foregroundStyle(.secondary)
                } header: {
                    Text("Fristen")
                } footer: {
                    Text("In Sachsen schreiben Schulgesetz und Schulordnung keinen Zeugnisvermerk und keine Mitteilung bei gefährdeter Versetzung vor. Den Stand der Leistungen gibst du „auf Befragen“ an (§ 25 Abs. 3 SOGYA).")
                }
            }
        }
        .onAppear(perform: refresh)
    }

    /// Land des Schuljahres: Fristen und Normen richten sich danach.
    private var land: String { app.schoolYear?.land ?? "NW" }

    /// Norm zur Frist auf der Seite „Rechtsgrundlagen“ des Landes.
    private func normId(_ i: DeadlineInfo) -> String {
        if LandNames.code(land) == "NI" {
            return i.norm.contains("2.8") ? "eb-weschvo-2-8" : "eb-weschvo-2-7"
        }
        if LandNames.code(land) == "BY" {
            return i.kind == "mahnung" ? "bayeug-75-1" : "gso-40-3"
        }
        if LandNames.code(land) == "BW" {
            return "nvo-4-2"
        }
        if LandNames.code(land) == "HE" {
            return "vogsv-23-2"
        }
        if LandNames.code(land) == "RP" {
            if i.kind == "mahnung" { return "uescho-77-3" }
            return i.norm.contains("§ 80") ? "uescho-80-5" : "uescho-77-1"
        }
        if LandNames.code(land) == "SL" {
            return i.kind == "mahnung" ? "gymzeugno-16-2" : "gymzeugno-16-1"
        }
        if LandNames.code(land) == "SH" {
            return "zvo-7-1-3"
        }
        if LandNames.code(land) == "TH" {
            return i.kind == "mahnung" ? "schulo-18-1" : "schulo-60-5"
        }
        if LandNames.code(land) == "BB" {
            return "vv-lb-4-3"
        }
        if LandNames.code(land) == "BE" {
            return i.norm.contains("VO-GO") ? "vogo-18-1" : "seki-3-8"
        }
        if LandNames.code(land) == "HH" {
            return "vobf-4-6"
        }
        if LandNames.code(land) == "HB" {
            return i.norm.contains("GyO-VO") ? "gyovo-17" : "gymvo-11"
        }
        if LandNames.code(land) == "MV" {
            return i.kind == "rueckmeldung" ? "leistbewvo-2-2" : "versvo-3"
        }
        if LandNames.code(land) == "ST" {
            return i.norm.contains("Zeugnisse") ? "rderl-zeugnisse-4-1-2"
                : i.norm.contains("Leistungsbewertung") ? "rderl-lb-2-3" : "versetzvo-13"
        }
        return i.kind == "mahnung" ? "schulg-50-4" : i.kind == "rueckmeldung" ? "gost-13-3" : "apos1-7-3"
    }

    private func title(_ i: DeadlineInfo) -> String {
        i.kind == "mahnung" ? "Mahnung"
            : i.kind == "rueckmeldung" ? (i.norm.contains("LeistBewVO") ? "Information über die Leistungen" : "Quartalsrückmeldung")
            : i.norm.contains("gesonderte Mitteilung") ? "Gesonderte Mitteilung prüfen"
            : i.norm.contains("besonderes Blatt") ? "Vermerk auf besonderem Blatt prüfen"
            : i.norm.contains("NVO") ? "Hinweis in der Halbjahresinformation prüfen"
            : "Zeugnisvermerk prüfen"
    }

    /// Dringlichkeit als Pill: überfällig = neg, bis 14 Tage = late, sonst neutral
    @ViewBuilder
    private func urgency(_ i: DeadlineInfo) -> some View {
        if i.doneOn == nil {
            if i.daysLeft < 0 {
                StatusPill(text: "seit \(-i.daysLeft) \(-i.daysLeft == 1 ? "Tag" : "Tagen") überfällig", kind: .neg)
            } else if i.daysLeft == 0 {
                StatusPill(text: "heute", kind: .late)
            } else {
                StatusPill(text: "noch \(i.daysLeft) \(i.daysLeft == 1 ? "Tag" : "Tage")",
                           kind: i.daysLeft <= 14 ? .late : .neutral)
            }
        }
    }

    /// Werte: Halbjahr → jetzt (Mahnung, Vermerk) bzw. Vorschlag (Rückmeldung), rechts die Frist
    private func values(_ i: DeadlineInfo) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            if i.kind == "rueckmeldung" {
                Text("Vorschlag").foregroundStyle(Theme.text3)
                if i.current.isEmpty {
                    Text("keiner").foregroundStyle(Theme.text3)
                } else {
                    Text("≈ \(Theme.glyph(i.current))\(i.norm.contains("LeistBewVO") ? "" : " P")")
                        .monospaced().foregroundStyle(Theme.text2)
                }
            } else {
                Text("Halbjahr").foregroundStyle(Theme.text3)
                if let f = i.firstHalf {
                    Text(Theme.glyph(f)).monospaced().foregroundStyle(Theme.text2)
                } else {
                    Text("nicht gesetzt").foregroundStyle(Theme.text3)
                }
                Image(systemName: "arrow.right").font(.caption).foregroundStyle(Theme.text3)
                    .accessibilityHidden(true)
                Text("jetzt").foregroundStyle(Theme.text3)
                Text(i.current.isEmpty ? "–" : Theme.glyph(i.current))
                    .monospaced().fontWeight(.semibold)
                    .foregroundStyle(i.doneOn == nil ? Theme.neg : Theme.text2)
            }
            Spacer()
            Text("Frist \(ISODay.short(i.deadline))").monospacedDigit().foregroundStyle(Theme.text3)
        }
        .font(.subheadline)
    }

    /// Zeitbalken für offene, nicht überfällige Fristen. Einen Starttermin liefert der Kern
    /// nicht; angenommen wird ein festes Fenster von 28 Tagen vor der Frist. Liegt die Frist
    /// weiter weg, entfällt der Balken.
    @ViewBuilder
    private func timeBar(_ i: DeadlineInfo) -> some View {
        if i.doneOn == nil && i.daysLeft >= 0 && i.daysLeft <= 28 {
            SegmentBar(parts: [
                .init(value: Double(max(0, 28 - i.daysLeft)),
                      color: i.daysLeft <= 14 ? Theme.late : Theme.accent.opacity(0.42)),
                .init(value: Double(max(i.daysLeft, 0)), color: Theme.lineStrong),
            ], height: 4)
        }
    }

    private func row(_ i: DeadlineInfo) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Image(systemName: i.kind == "mahnung" ? "envelope.badge" : i.kind == "rueckmeldung" ? "bubble.left.and.text.bubble.right" : "doc.text.magnifyingglass")
                        .foregroundStyle(i.doneOn == nil ? Theme.neg : Theme.text3)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(title(i)).font(.headline)
                        Text("\(i.courseLabel) · \(i.lastName), \(i.firstName)")
                            .font(.subheadline).foregroundStyle(Theme.text2)
                    }
                    Spacer()
                    urgency(i)
                }
                values(i)
                timeBar(i)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(title(i)), \(i.courseLabel), \(i.firstName) \(i.lastName): \(detail(i))")
            HStack {
                if let d = i.doneOn {
                    Label("erledigt am \(ISODay.short(d))", systemImage: "checkmark.circle").foregroundStyle(Theme.pos)
                    Button("Zurücknehmen") {
                        app.perform { try $0.removeWarning(courseId: i.courseId, personId: i.personId, half: i.half, kind: i.kind) }
                        update()
                    }
                    .buttonStyle(.borderless)
                    .frame(minHeight: 44)
                    .accessibilityLabel("Zurücknehmen, \(title(i)), \(i.firstName) \(i.lastName)")
                } else {
                    Button(i.kind == "mahnung" ? "Mahnung verschickt" : i.kind == "rueckmeldung" ? "Gegeben" : "Erledigt") {
                        app.perform {
                            try $0.recordWarning(courseId: i.courseId, personId: i.personId, half: i.half,
                                                 kind: i.kind, doneOn: ISODay.string(.now))
                        }
                        update()
                    }
                    .buttonStyle(.borderedProminent)
                }
                Spacer()
                NavigationLink {
                    LegalView(land: land, highlight: normId(i))
                } label: {
                    Text("\(LegalNorms.badge(land)) · \(i.norm)").font(.caption)
                }
            }
        }
        .padding(.vertical, 4)
    }

    private func detail(_ i: DeadlineInfo) -> String {
        var s = i.kind == "rueckmeldung"
            ? "Leistungsstand mitteilen\(i.current.isEmpty ? "" : " (Vorschlag ≈ \(Theme.glyph(i.current))\(i.norm.contains("LeistBewVO") ? "" : " P"))")"
            : "steht auf \(Theme.glyph(i.current))"
        if let f = i.firstHalf { s += " (Halbjahreszeugnis: \(Theme.glyph(f)))" }
        if i.kind == "mahnung" && i.firstHalf == nil { s += " · Halbjahresnote nicht gesetzt" }
        let when = i.daysLeft < 0 ? "überschritten seit \(-i.daysLeft) Tagen" : "noch \(i.daysLeft) Tage"
        s += " · Frist \(ISODay.short(i.deadline)) (\(when))"
        return s
    }

    private func refresh() {
        guard let y = app.schoolYear else { return }
        items = app.perform { try $0.deadlines(schoolYearId: y.id, today: ISODay.string(.now)) } ?? []
    }

    /// Nach „erledigt“ oder „Zurücknehmen“
    private func update() {
        refresh()
        changed()
    }
}

extension DeadlineInfo {
    var id: String { "\(courseId)-\(personId)-\(half)-\(kind)" }
}
