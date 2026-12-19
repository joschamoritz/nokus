import Charts
import SwiftUI

// Grafiken im Personenprofil: Verlauf der Eindrücke und der Leistungen im Halbjahr.
// Die Listen darunter bleiben zum Nachsehen und Ändern.

/// Eindrücke als Verlauf: ein Punkt je Stunde auf fünf Stufen (++ oben, −− unten),
/// darunter die Verteilung als Leiste.
struct ImpressionChart: View {
    /// neueste zuerst (wie im Profil)
    let impressions: [ProfileImpressionInfo]

    private struct Point: Identifiable {
        let id: Int
        let date: Date
        let level: Int
    }

    private var points: [Point] {
        impressions.reversed().enumerated().compactMap { i, x in
            ISODay.date(x.date).map { Point(id: i, date: $0, level: Theme.level(x.value)) }
        }
    }

    private static let labels = [2: "++", 1: "+", 0: "o", -1: "\u{2212}", -2: "\u{2212}\u{2212}"]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Chart(points) { p in
                LineMark(x: .value("Datum", p.date), y: .value("Eindruck", p.level))
                    .foregroundStyle(Theme.lineStrong)
                    .interpolationMethod(.monotone)
                PointMark(x: .value("Datum", p.date), y: .value("Eindruck", p.level))
                    .foregroundStyle(color(p.level))
                    .symbolSize(70)
                    .accessibilityLabel("Eindruck \(Theme.spoken(Self.labels[p.level] ?? ""))")
                    .accessibilityValue(p.date.formatted(date: .long, time: .omitted))
            }
            .chartYScale(domain: -2.4...2.4)
            .chartYAxis {
                AxisMarks(position: .leading, values: [-2, -1, 0, 1, 2]) { v in
                    AxisGridLine()
                    AxisValueLabel { Text(Self.labels[v.as(Int.self) ?? 0] ?? "").monospaced() }
                }
            }
            .chartXAxis {
                AxisMarks(values: .automatic(desiredCount: 5)) { _ in
                    AxisGridLine()
                    AxisValueLabel(format: .dateTime.day().month(.twoDigits))
                }
            }
            .frame(height: 150)
            .accessibilityLabel(Text("Verlauf der Eindrücke"))
            distribution
        }
        .padding(.vertical, 6)
    }

    private func color(_ level: Int) -> Color {
        level > 0 ? Theme.pos : level < 0 ? Theme.neg : Theme.text2
    }

    /// Verteilung ++ … −− als gestapelte Leiste mit Anzahl
    private var distribution: some View {
        let counts = [2, 1, 0, -1, -2].map { l in (l, impressions.filter { Theme.level($0.value) == l }.count) }
        let total = max(1, impressions.count)
        return VStack(alignment: .leading, spacing: 6) {
            GeometryReader { geo in
                HStack(spacing: 2) {
                    ForEach(counts.filter { $0.1 > 0 }, id: \.0) { l, n in
                        RoundedRectangle(cornerRadius: 3)
                            .fill(color(l).opacity(l == 0 ? 0.35 : abs(l) == 2 ? 1 : 0.6))
                            .frame(width: max(4, (geo.size.width - 8) * CGFloat(n) / CGFloat(total)))
                    }
                }
            }
            .frame(height: 10)
            HStack(spacing: 14) {
                ForEach(counts, id: \.0) { l, n in
                    Text("\(n)× \(Self.labels[l] ?? "")")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(n == 0 ? Theme.text3 : color(l))
                        .accessibilityLabel("\(n) mal \(Theme.spoken(Self.labels[l] ?? ""))")
                }
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// Leistungen als Verlauf (1 oben, 6 unten), Farbe je oberstem Bereich, gestrichelte Linie
/// für den Gesamtwert; darüber die Bereiche mit Note groß und Wert klein.
struct GradeChart: View {
    let points: [ProfileGradePointInfo]
    let areas: [ProfileAreaInfo]
    let total: ProfileAreaInfo?
    /// Oberstufe in der Notenansicht: Punkte als Note zeigen
    let shown: (String) -> String
    /// Punkte-Lerngruppe: y-Achse in Punkten 0–15. Ohne Angabe aus `shown` abgeleitet
    /// (das Profil hängt bei Punkten „ P“ an).
    var pointsScale: Bool? = nil

    private var isPoints: Bool { pointsScale ?? shown("0").hasSuffix("P") }

    /// Lage der Punkte auf der Achse: Notenwert (17 − P) / 3 wie im Kern, umgedreht → (4 + P) / 3
    private static let pointTicks: [Double] = [0, 3, 6, 9, 12, 15].map { (4 + Double($0)) / 3 }

    private struct Point: Identifiable {
        let id: Int
        let date: Date
        let y: Double
        let label: String
        let area: String
        let counts: Bool
    }

    /// Notenwert umgedreht, damit die 1 oben steht
    private func flip(_ v: Double) -> Double { 7 - v }

    private var data: [Point] {
        points.enumerated().compactMap { i, p in
            ISODay.date(p.date).map {
                Point(id: i, date: $0, y: flip(p.value), label: "\(p.label): \(shown(p.grade))", area: p.area, counts: p.counts)
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if !areas.isEmpty || total != nil {
                HStack(alignment: .top, spacing: 22) {
                    ForEach(areas, id: \.label) { a in fact(a.label, a) }
                    if let total { fact("Gesamt", total, accent: true) }
                }
            }
            if data.isEmpty {
                Text("Noch keine Leistungen mit Wert.").foregroundStyle(.secondary)
            } else {
                Chart {
                    ForEach(data) { p in
                        PointMark(x: .value("Datum", p.date), y: .value("Note", p.y))
                            .foregroundStyle(by: .value("Bereich", p.area))
                            .symbol(p.counts ? .circle : .square)
                            .symbolSize(80)
                            .annotation(position: .top, spacing: 3) {
                                Text(p.label).font(.caption2).foregroundStyle(Theme.text3)
                            }
                            // p.y ist der umgedrehte Notenwert (7 − Wert) nur für die Lage;
                            // vorgelesen wird die angezeigte Note aus p.label
                            .accessibilityLabel(p.counts ? p.label : "\(p.label), zählt nicht")
                            .accessibilityValue(p.date.formatted(date: .long, time: .omitted))
                    }
                    if let total {
                        RuleMark(y: .value("Gesamt", flip(total.value)))
                            .foregroundStyle(Theme.accent)
                            .lineStyle(StrokeStyle(lineWidth: 1.2, dash: [5, 4]))
                            .accessibilityLabel("Gesamt")
                            .accessibilityValue(shown(total.grade))
                            .annotation(position: .trailing, alignment: .leading) {
                                Text(shown(total.grade)).font(.caption.bold()).foregroundStyle(Theme.accent)
                            }
                    }
                }
                .chartYScale(domain: 0.6...6.5)
                .chartYAxis {
                    if isPoints {
                        AxisMarks(position: .leading, values: Self.pointTicks) { v in
                            AxisGridLine()
                            AxisValueLabel {
                                Text("\(Int(((v.as(Double.self) ?? 0) * 3 - 4).rounded()))").monospacedDigit()
                            }
                        }
                    } else {
                        AxisMarks(position: .leading, values: [1, 2, 3, 4, 5, 6]) { v in
                            AxisGridLine()
                            AxisValueLabel { Text("\(7 - (v.as(Int.self) ?? 0))") }
                        }
                    }
                }
                .chartXAxis {
                    AxisMarks(values: .automatic(desiredCount: 5)) { _ in
                        AxisGridLine()
                        AxisValueLabel(format: .dateTime.day().month(.twoDigits))
                    }
                }
                .chartLegend(position: .bottom, alignment: .leading)
                .frame(height: 190)
                .accessibilityLabel(Text("Verlauf der Leistungen"))
                // Form der Punkte erklären: Kreis zählt, Quadrat zählt nicht
                if data.contains(where: { !$0.counts }) {
                    HStack(spacing: 14) {
                        HStack(spacing: 4) {
                            Circle().fill(Theme.text3).frame(width: 8, height: 8)
                            Text("zählt")
                        }
                        .font(.footnote)
                        .foregroundStyle(Theme.text2)
                        LegendItem(color: Theme.text3, text: "zählt nicht")
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        }
        .padding(.vertical, 6)
    }

    private func fact(_ label: String, _ a: ProfileAreaInfo, accent: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(label).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            Text(shown(a.grade)).font(.title3.monospacedDigit().weight(.semibold))
                .foregroundStyle(accent ? Theme.accent : Color.primary)
            Text(a.display).font(.caption2.monospacedDigit()).foregroundStyle(Theme.text3)
        }
        .accessibilityElement(children: .combine)
    }
}
