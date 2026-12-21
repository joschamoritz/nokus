import SwiftUI

/// Kennzeichnung einer Stunde im Raster, Farben wie in WebUntis (Entfall rot, Prüfung gelb, Änderung grün).
enum GridMark {
    case none, cancelled, exam, changed

    var fill: Color? {
        switch self {
        case .none: nil
        case .cancelled: Theme.negSoft
        case .exam: Theme.lateSoft
        case .changed: Theme.posSoft
        }
    }

    var stripe: Color? {
        switch self {
        case .none: nil
        case .cancelled: Theme.neg
        case .exam: Theme.late
        case .changed: Theme.pos
        }
    }

    /// Symbol je Art, damit die Kennzeichnung nie nur an der Farbe hängt (Guardrail 4)
    var symbol: String? {
        switch self {
        case .none: nil
        case .cancelled: "exclamationmark.triangle.fill"
        case .exam: "doc.text"
        case .changed: "arrow.left.arrow.right"
        }
    }

    var label: String {
        switch self {
        case .none: ""
        case .cancelled: "Entfall"
        case .exam: "Prüfung"
        case .changed: "Änderung"
        }
    }
}

/// Ein Eintrag im Stundenplanraster.
struct GridEntry: Identifiable {
    let id: String
    let weekday: UInt8
    let start: String
    let end: String
    let title: String
    let subtitle: String
    let room: String
    /// "all", "odd" (uW), "even" (gW)
    let pattern: String
    let excluded: Bool
    let warning: Bool
    /// Wort für `excluded`, sichtbar und für VoiceOver (z. B. beim Einlesen: „wird nicht übernommen“)
    var excludedLabel = "nicht übernommen"
    /// Fächerfarbe für den Randstreifen (sonst Akzentfarbe)
    var color: Color? = nil
    /// Entfall, Prüfung oder Änderung (nur in der Wochenansicht mit echten Stunden)
    var mark: GridMark = .none
    /// Freies Feld zum Eintragen (nur beim Einrichten des Stundenplans)
    var free = false
}

/// Wochenraster wie in Untis: Spalten Mo–Fr, Höhe nach Uhrzeit, uW/gW nebeneinander.
struct TimetableGridView: View {
    let entries: [GridEntry]
    /// Überschriften der fünf Tage (z. B. „Mo. 30.11.“); sonst nur Wochentage
    var dayTitles: [String]? = nil
    /// Spalte des heutigen Tages (0 = Montag): hervorgehoben, mit Linie zur aktuellen Uhrzeit
    var todayIndex: Int? = nil
    var onTap: ((GridEntry) -> Void)?
    /// Menü bei langem Druck auf einen Eintrag (z. B. Schnellaktionen der Stunde)
    var menu: ((GridEntry) -> AnyView)? = nil

    private let days: [UInt8] = [0, 1, 2, 3, 4]
    private let axisWidth: CGFloat = 52
    /// Faktor der Systemschrift (1 bei Standardgröße)
    @ScaledMetric(relativeTo: .footnote) private var typeScale: CGFloat = 1
    private var headerHeight: CGFloat { 28 * min(typeScale, 2) }
    /// Mindestmaß einer Karte (Treffläche 44 pt plus 3 pt Abstand)
    private let minCard: CGFloat = 47

    /// 1,25 pt je Minute, wächst mit Dynamic Type (bis doppelt) und so weit, dass auch die
    /// kürzeste Stunde 44 pt hoch ist; höchstens 3 pt, sonst wird die Woche endlos lang
    /// (Barrierefreiheit 19.12.).
    private var perMinute: CGFloat {
        let shortest = entries.map { Self.minutes($0.end) - Self.minutes($0.start) }.filter { $0 > 0 }.min() ?? 45
        return min(3, max(1.25 * min(typeScale, 2), minCard / CGFloat(shortest)))
    }

    static func minutes(_ hm: String) -> Int {
        let p = hm.split(separator: ":").compactMap { Int($0) }
        return p.count == 2 ? p[0] * 60 + p[1] : 0
    }

    private var range: (Int, Int) {
        let starts = entries.map { Self.minutes($0.start) }
        let ends = entries.map { Self.minutes($0.end) }
        return ((starts.min() ?? 475) - 5, (ends.max() ?? 925) + 5)
    }

    /// Spur (lane) und Spurenzahl je Eintrag, damit sich überschneidende Termine nebeneinander stehen.
    private var lanes: [String: (Int, Int)] {
        var out: [String: (Int, Int)] = [:]
        for d in days {
            let items = entries.filter { $0.weekday == d }
                .sorted { Self.minutes($0.start) < Self.minutes($1.start) }
            var laneEnds: [Int] = []
            var lane: [String: Int] = [:]
            for e in items {
                let s = Self.minutes(e.start)
                if let free = laneEnds.firstIndex(where: { $0 <= s }) {
                    lane[e.id] = free
                    laneEnds[free] = Self.minutes(e.end)
                } else {
                    lane[e.id] = laneEnds.count
                    laneEnds.append(Self.minutes(e.end))
                }
            }
            for e in items {
                let (s, en) = (Self.minutes(e.start), Self.minutes(e.end))
                let overlapping = items.filter { Self.minutes($0.start) < en && Self.minutes($0.end) > s }
                let count = (overlapping.compactMap { lane[$0.id] }.max() ?? 0) + 1
                out[e.id] = (lane[e.id] ?? 0, count)
            }
        }
        return out
    }

    var body: some View {
        let (from, to) = range
        let height = CGFloat(to - from) * perMinute
        let laneMap = self.lanes
        let times = Array(Set(entries.filter { !$0.excluded }.flatMap { [$0.start, $0.end] })).sorted()
        // Spalten so breit, dass auch nebeneinanderstehende Karten 44 pt breit bleiben;
        // reicht der Platz nicht, scrollt das Raster waagrecht
        let maxLanes = laneMap.values.map(\.1).max() ?? 1
        let minColWidth = CGFloat(maxLanes) * 50 // Karte = Spurbreite − 6 pt ≥ 44 pt

        GeometryReader { outer in
            let colWidth = max((outer.size.width - axisWidth) / CGFloat(days.count), minColWidth)
            let width = axisWidth + colWidth * CGFloat(days.count)
            ScrollView(.horizontal) {
                grid(width: width, colWidth: colWidth, height: height, from: from, to: to, laneMap: laneMap, times: times)
                    .frame(width: width, alignment: .topLeading)
            }
            .scrollDisabled(width <= outer.size.width + 0.5)
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        }
        .frame(height: headerHeight + height + 8)
    }

    private func grid(width: CGFloat, colWidth: CGFloat, height: CGFloat, from: Int, to: Int,
                      laneMap: [String: (Int, Int)], times: [String]) -> some View {
        let perMinute = self.perMinute
        let headerHeight = self.headerHeight
        return ZStack(alignment: .topLeading) {
                // Heutiger Tag: leicht hinterlegt
                if let t = todayIndex, (0..<days.count).contains(t) {
                    RoundedRectangle(cornerRadius: 8)
                        .fill(Theme.accentSoft.opacity(0.6))
                        .frame(width: colWidth, height: headerHeight + height)
                        .padding(.leading, axisWidth + CGFloat(t) * colWidth)
                }
                // Kopfzeile
                ForEach(days, id: \.self) { d in
                    let isToday = todayIndex == Int(d)
                    Text(dayTitles.map { Int(d) < $0.count ? $0[Int(d)] : Labels.weekday(d) } ?? Labels.weekday(d))
                        .font(.subheadline.weight(isToday ? .bold : .semibold))
                        .foregroundStyle(isToday ? Theme.accent : Theme.text2)
                        .frame(width: colWidth, height: headerHeight)
                        .offset(x: axisWidth + CGFloat(d) * colWidth)
                        .accessibilityAddTraits(isToday ? .isSelected : [])
                }
                // Zeitachse und Linien
                ForEach(times, id: \.self) { t in
                    let y = headerHeight + CGFloat(Self.minutes(t) - from) * perMinute
                    Text(t)
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(Theme.text3)
                        .frame(width: axisWidth - 6, alignment: .trailing)
                        .offset(y: y - 7)
                    Rectangle().fill(Theme.line)
                        .frame(width: width - axisWidth, height: 1)
                        .offset(x: axisWidth, y: y)
                }
                // Einträge: Lage über Innenabstand statt Versatz, damit das Menü beim langen Druck
                // die Karte an ihrer Stelle anhebt (mit .offset verschwand sie nur)
                ForEach(entries) { e in
                    let (lane, count) = laneMap[e.id] ?? (0, 1)
                    let w = colWidth / CGFloat(count)
                    let y = headerHeight + CGFloat(Self.minutes(e.start) - from) * perMinute
                    let h = max(minCard, CGFloat(Self.minutes(e.end) - Self.minutes(e.start)) * perMinute)
                    card(e)
                        .frame(width: w - 6, height: h - 3)
                        .padding(.leading, axisWidth + CGFloat(e.weekday) * colWidth + CGFloat(lane) * w + 3)
                        .padding(.top, y + 1)
                }
                // Aktuelle Uhrzeit wie in WebUntis: dünn über die Woche, kräftig am heutigen Tag
                if let t = todayIndex, (0..<days.count).contains(t) {
                    TimelineView(.everyMinute) { ctx in
                        let now = Calendar.current.dateComponents([.hour, .minute], from: ctx.date)
                        let m = (now.hour ?? 0) * 60 + (now.minute ?? 0)
                        if m >= from, m <= to {
                            let y = headerHeight + CGFloat(m - from) * perMinute
                            ZStack(alignment: .topLeading) {
                                Rectangle().fill(Theme.text2.opacity(0.6))
                                    .frame(width: width - axisWidth, height: 1)
                                    .padding(.leading, axisWidth)
                                    .padding(.top, y)
                                Rectangle().fill(Theme.accent)
                                    .frame(width: colWidth, height: 3)
                                    .padding(.leading, axisWidth + CGFloat(t) * colWidth)
                                    .padding(.top, y - 1)
                                Text(ctx.date.formatted(.dateTime.hour().minute()))
                                    .font(.caption2.monospacedDigit().weight(.bold))
                                    .foregroundStyle(.white)
                                    .padding(.horizontal, 4).padding(.vertical, 1)
                                    .background(Theme.accent, in: RoundedRectangle(cornerRadius: 4))
                                    .frame(width: axisWidth - 4, alignment: .trailing)
                                    .padding(.top, y - 8)
                            }
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                        }
                    }
                }
            }
        .frame(width: width, height: headerHeight + height + 8, alignment: .topLeading)
    }

    @ViewBuilder
    private func card(_ e: GridEntry) -> some View {
        if e.free {
            Button { onTap?(e) } label: { FreeGridCard(pattern: e.pattern) }
                .buttonStyle(.plain)
                .accessibilityLabel(Self.freeLabel(e))
                .accessibilityHint("Stunde eintragen")
        } else {
            entryCard(e)
        }
    }

    private static func freeLabel(_ e: GridEntry) -> String {
        let label = "Frei: \(Labels.weekday(e.weekday)) \(e.start) bis \(e.end)"
        switch e.pattern {
        case "odd": return label + ", ungerade Woche"
        case "even": return label + ", gerade Woche"
        default: return label
        }
    }

    @ViewBuilder
    private func entryCard(_ e: GridEntry) -> some View {
        let base = GridCard(entry: e)
            .contentShape(.contextMenuPreview, RoundedRectangle(cornerRadius: 6))
            .onTapGesture { onTap?(e) }
            .accessibilityAddTraits(onTap == nil ? [] : .isButton)
        if let menu {
            base.contextMenu { menu(e) }
                .accessibilityActions { menu(e) }
        } else {
            base
        }
    }
}

/// Zeichenerklärung unter dem Raster (nur Kennzeichnungen, die in dieser Woche vorkommen).
struct GridLegend: View {
    let marks: [GridMark]

    var body: some View {
        HStack(spacing: 14) {
            ForEach([GridMark.cancelled, .exam, .changed].filter { m in marks.contains { $0 == m } }, id: \.label) { m in
                HStack(spacing: 6) {
                    RoundedRectangle(cornerRadius: 3)
                        .fill(m.fill ?? .clear)
                        .overlay(alignment: .leading) {
                            Rectangle().fill(m.stripe ?? .clear).frame(width: 3)
                        }
                        .frame(width: 18, height: 12)
                        .clipShape(RoundedRectangle(cornerRadius: 3))
                        .accessibilityHidden(true)
                    if let s = m.symbol {
                        Image(systemName: s).foregroundStyle(m.stripe ?? Theme.text2).accessibilityHidden(true)
                    }
                    Text(m.label)
                }
            }
        }
        .font(.caption)
        .foregroundStyle(Theme.text2)
    }
}

/// Freies Feld: gestrichelter Rahmen mit Plus.
private struct FreeGridCard: View {
    let pattern: String

    var body: some View {
        VStack(spacing: 2) {
            Image(systemName: "plus")
            if pattern != "all" { Text(Labels.pattern(pattern)).font(.caption2) }
        }
        .font(.footnote.weight(.semibold))
        .foregroundStyle(Theme.text3)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .overlay(RoundedRectangle(cornerRadius: 6)
            .stroke(Theme.lineStrong, style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
        .contentShape(Rectangle())
    }
}

private struct GridCard: View {
    let entry: GridEntry

    private var stripe: Color {
        if let s = entry.mark.stripe { return s }
        return entry.excluded ? Theme.lineStrong : (entry.color ?? Theme.accent.opacity(0.55))
    }

    private var fill: Color {
        if let f = entry.mark.fill { return f }
        return entry.excluded ? Theme.sunk : Color(uiColor: .systemBackground)
    }

    private var struck: Bool { entry.mark == .cancelled }
    /// Ausgeschlossen ohne eigene Kennzeichnung (sonst zeigt die Kennzeichnung den Zustand)
    private var plainExcluded: Bool { entry.excluded && entry.mark == .none }

    private var markSymbol: String? { entry.mark.symbol }

    var body: some View {
        HStack(spacing: 0) {
            Rectangle()
                .fill(stripe)
                .frame(width: 3)
            VStack(alignment: .leading, spacing: 1) {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(entry.title)
                        .font(.footnote.weight(.semibold))
                        .strikethrough(struck)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    if entry.pattern != "all" {
                        Text(Labels.pattern(entry.pattern))
                            .font(.caption2.weight(.semibold))
                            .padding(.horizontal, 4).padding(.vertical, 1)
                            .background(Theme.accentSoft, in: RoundedRectangle(cornerRadius: 4))
                            .foregroundStyle(Theme.accent)
                            .accessibilityLabel(entry.pattern == "odd" ? "ungerade Woche" : "gerade Woche")
                    }
                    if entry.warning {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .font(.caption2).foregroundStyle(Theme.late)
                            .accessibilityLabel("Hinweis")
                    }
                    // Kennzeichnung nie nur über Farbe: je Art ein Symbol, das Wort steht im accessibilityValue
                    if let symbol = markSymbol {
                        Image(systemName: symbol)
                            .font(.caption2).foregroundStyle(entry.mark.stripe ?? Theme.text2)
                            .accessibilityHidden(true)
                    } else if plainExcluded {
                        Image(systemName: "nosign")
                            .font(.caption2).foregroundStyle(Theme.text2)
                            .accessibilityHidden(true)
                    }
                }
                // „ausgeschlossen“ nicht nur gestrichelt und blass, sondern als Wort (Barrierefreiheit 19.12.)
                if plainExcluded {
                    Text(entry.excludedLabel).font(.caption2).foregroundStyle(Theme.text2).lineLimit(1)
                        .accessibilityHidden(true)
                }
                if !entry.subtitle.isEmpty {
                    Text(entry.subtitle).font(.caption2).foregroundStyle(Theme.text2).lineLimit(1)
                        .strikethrough(struck)
                        // „✓ 12“ würde buchstabiert
                        .accessibilityLabel(entry.subtitle.replacingOccurrences(of: "✓ ", with: "Eindrücke: "))
                }
                if !entry.room.isEmpty {
                    Text(entry.room).font(.caption2).foregroundStyle(Theme.text3).lineLimit(1)
                        .strikethrough(struck)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 6).padding(.vertical, 4)
        }
        .background(RoundedRectangle(cornerRadius: 6).fill(fill))
        .overlay(RoundedRectangle(cornerRadius: 6)
            .stroke(plainExcluded ? Theme.lineInfo
                    : entry.mark == .none ? Theme.lineStrong : (entry.mark.stripe ?? Theme.lineStrong).opacity(0.35),
                    style: StrokeStyle(lineWidth: 1, dash: plainExcluded ? [4, 3] : [])))
        .clipShape(RoundedRectangle(cornerRadius: 6))
        // Titel in `text-2` statt 75 % Deckkraft: bleibt lesbar (vorher unter 4,5:1)
        .foregroundStyle(plainExcluded ? Theme.text2 : Color.primary)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityValue(Text(plainExcluded ? entry.excludedLabel : entry.mark.label))
    }
}
