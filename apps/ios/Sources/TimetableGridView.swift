import SwiftUI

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
}

/// Wochenraster wie in Untis: Spalten Mo–Fr, Höhe nach Uhrzeit, uW/gW nebeneinander.
struct TimetableGridView: View {
    let entries: [GridEntry]
    /// Überschriften der fünf Tage (z. B. „Mo. 30.11.“); sonst nur Wochentage
    var dayTitles: [String]? = nil
    var onTap: ((GridEntry) -> Void)?
    /// Menü bei langem Druck auf einen Eintrag (z. B. Schnellaktionen der Stunde)
    var menu: ((GridEntry) -> AnyView)? = nil

    private let days: [UInt8] = [0, 1, 2, 3, 4]
    private let perMinute: CGFloat = 1.25
    private let axisWidth: CGFloat = 52
    private let headerHeight: CGFloat = 28

    private static func minutes(_ hm: String) -> Int {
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
                // Kopfzeile
                ForEach(days, id: \.self) { d in
                    Text(dayTitles.map { Int(d) < $0.count ? $0[Int(d)] : Labels.weekday(d) } ?? Labels.weekday(d))
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(Theme.text2)
                        .frame(width: colWidth, height: headerHeight)
                        .offset(x: axisWidth + CGFloat(d) * colWidth)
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
                // Einträge
                ForEach(entries) { e in
                    let (lane, count) = laneMap[e.id] ?? (0, 1)
                    let w = colWidth / CGFloat(count)
                    let y = headerHeight + CGFloat(Self.minutes(e.start) - from) * perMinute
                    let h = max(18, CGFloat(Self.minutes(e.end) - Self.minutes(e.start)) * perMinute)
                    GridCard(entry: e)
                        .frame(width: w - 6, height: h - 3)
                        .offset(x: axisWidth + CGFloat(e.weekday) * colWidth + CGFloat(lane) * w + 3, y: y + 1)
                        .onTapGesture { onTap?(e) }
                        .contextMenu { if let menu { menu(e) } }
                }
            }
        }
        .frame(height: headerHeight + height + 8)
    }
}

private struct GridCard: View {
    let entry: GridEntry

    var body: some View {
        HStack(spacing: 0) {
            Rectangle()
                .fill(entry.excluded ? Theme.lineStrong : (entry.color ?? Theme.accent.opacity(0.55)))
                .frame(width: 3)
            VStack(alignment: .leading, spacing: 1) {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(entry.title)
                        .font(.footnote.weight(.semibold))
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    if entry.pattern != "all" {
                        Text(Labels.pattern(entry.pattern))
                            .font(.caption2.weight(.semibold))
                            .padding(.horizontal, 4).padding(.vertical, 1)
                            .background(Theme.accentSoft, in: RoundedRectangle(cornerRadius: 4))
                            .foregroundStyle(Theme.accent)
                    }
                    if entry.warning {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .font(.caption2).foregroundStyle(Theme.late)
                    }
                }
                if !entry.subtitle.isEmpty {
                    Text(entry.subtitle).font(.caption2).foregroundStyle(Theme.text2).lineLimit(1)
                }
                if !entry.room.isEmpty {
                    Text(entry.room).font(.caption2).foregroundStyle(Theme.text3).lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 6).padding(.vertical, 4)
        }
        .background(RoundedRectangle(cornerRadius: 6)
            .fill(entry.excluded ? Theme.sunk : Color(uiColor: .systemBackground)))
        .overlay(RoundedRectangle(cornerRadius: 6)
            .stroke(Theme.lineStrong, style: StrokeStyle(lineWidth: 1, dash: entry.excluded ? [4, 3] : [])))
        .clipShape(RoundedRectangle(cornerRadius: 6))
        .opacity(entry.excluded ? 0.75 : 1)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}
