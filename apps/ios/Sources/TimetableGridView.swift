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
    /// Fächerfarbe für den Randstreifen (sonst Akzentfarbe)
    var color: Color? = nil
    /// Entfall, Prüfung oder Änderung (nur in der Wochenansicht mit echten Stunden)
    var mark: GridMark = .none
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
    private let perMinute: CGFloat = 1.25
    private let axisWidth: CGFloat = 52
    private let headerHeight: CGFloat = 28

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

        GeometryReader { geo in
            let colWidth = (geo.size.width - axisWidth) / CGFloat(days.count)
            ZStack(alignment: .topLeading) {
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
                        .frame(width: geo.size.width - axisWidth, height: 1)
                        .offset(x: axisWidth, y: y)
                }
                // Einträge: Lage über Innenabstand statt Versatz, damit das Menü beim langen Druck
                // die Karte an ihrer Stelle anhebt (mit .offset verschwand sie nur)
                ForEach(entries) { e in
                    let (lane, count) = laneMap[e.id] ?? (0, 1)
                    let w = colWidth / CGFloat(count)
                    let y = headerHeight + CGFloat(Self.minutes(e.start) - from) * perMinute
                    let h = max(18, CGFloat(Self.minutes(e.end) - Self.minutes(e.start)) * perMinute)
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
                                    .frame(width: geo.size.width - axisWidth, height: 1)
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
        }
        .frame(height: headerHeight + height + 8)
    }

    @ViewBuilder
    private func card(_ e: GridEntry) -> some View {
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
                    Text(m.label)
                }
            }
        }
        .font(.caption)
        .foregroundStyle(Theme.text2)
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

    private var markSymbol: String? {
        switch entry.mark {
        case .none: nil
        case .cancelled: "exclamationmark.triangle.fill"
        case .exam: "doc.text"
        case .changed: "arrow.left.arrow.right"
        }
    }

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
                    }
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
            .stroke(entry.mark == .none ? Theme.lineStrong : (entry.mark.stripe ?? Theme.lineStrong).opacity(0.35),
                    style: StrokeStyle(lineWidth: 1, dash: entry.excluded && entry.mark == .none ? [4, 3] : [])))
        .clipShape(RoundedRectangle(cornerRadius: 6))
        .opacity(entry.excluded && entry.mark == .none ? 0.75 : 1)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityValue(Text(entry.mark.label))
    }
}
