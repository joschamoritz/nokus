import SwiftUI

/// „So wurde gerechnet“ als Aufstellung (Entscheidung 13.12.2026, DESIGN.md „Rechenweg“):
/// oben das Ergebnis, ein Balken mit den tatsächlichen Anteilen, darunter je Bereich Gewicht,
/// Wert und Note, Einzelleistungen eingerückt. Hinweise als ganze Sätze, die Formeln nur
/// auf Wunsch unter „Rechnung zeigen“.
struct BreakdownSection: View {
    let row: GradeRowInfo
    @State private var showFormula = false

    /// Bereiche, die direkt in die Note eingehen (Blätter mit Anteil), in Baumreihenfolge
    private var leaves: [BreakdownRowInfo] {
        row.breakdown.filter { !$0.group && ($0.totalShare ?? 0) > 0 }
    }

    var body: some View {
        Section {
            result
            if leaves.count > 1 {
                VStack(alignment: .leading, spacing: 6) {
                    ShareBar(leaves: leaves)
                    Text("So viel zählt jeder Teil an der Note")
                        .font(.footnote).foregroundStyle(Theme.text3)
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(leaves.map { "\($0.label) \(Pct.text($0.totalShare ?? 0))" }.joined(separator: ", "))
            }
            ForEach(row.breakdown, id: \.nodeId) { r in
                BreakdownRowView(row: r, tone: tone(of: r))
            }
            if !row.breakdownNotes.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(row.breakdownNotes, id: \.self) { n in
                        Text(n).font(.footnote).foregroundStyle(Theme.text2)
                    }
                }
            }
            if !row.explanation.isEmpty {
                DisclosureGroup("Rechnung zeigen", isExpanded: $showFormula) {
                    ForEach(Array(row.explanation.enumerated()), id: \.offset) { _, line in
                        ExplanationLine(line: Theme.glyph(line))
                    }
                }
            }
        } header: {
            Text("So wurde gerechnet")
        }
    }

    private var result: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text("Ergebnis").font(.subheadline).foregroundStyle(Theme.text3)
            Spacer()
            Text(row.totalDisplay ?? "–")
                .font(.title2.monospacedDigit().weight(.semibold))
            if let p = row.proposal {
                Text("≈ " + Theme.glyph(p) + (row.proposalAlternative.map { " / " + Theme.glyph($0) } ?? ""))
                    .font(.body.monospaced())
                    .foregroundStyle(Theme.text2)
            }
        }
        .accessibilityElement(children: .combine)
    }

    /// Ton der Markierung: gleiche Reihenfolge wie im Balken
    private func tone(of r: BreakdownRowInfo) -> Double? {
        leaves.firstIndex { $0.nodeId == r.nodeId }.map(ShareBar.tone)
    }
}

/// Prozentangaben ohne Nachkommastelle, „%“ mit geschütztem Leerzeichen
enum Pct {
    static func text(_ v: Double) -> String { "\(Int(v.rounded()))\u{00A0}%" }
}

/// Anteile an der Gesamtnote als ein Balken, je Teil eine Abstufung der Akzentfarbe
/// (keine gesättigten Flächen; die Bedeutung steht zusätzlich als Text in den Zeilen).
private struct ShareBar: View {
    let leaves: [BreakdownRowInfo]

    static func tone(_ index: Int) -> Double {
        [1.0, 0.65, 0.42, 0.28, 0.18][index % 5]
    }

    var body: some View {
        GeometryReader { geo in
            let gap: CGFloat = 2
            let total = leaves.reduce(0) { $0 + ($1.totalShare ?? 0) }
            let width = geo.size.width - gap * CGFloat(max(leaves.count - 1, 0))
            HStack(spacing: gap) {
                ForEach(Array(leaves.enumerated()), id: \.offset) { i, l in
                    Rectangle()
                        .fill(Theme.accent.opacity(Self.tone(i)))
                        .frame(width: max(width * CGFloat((l.totalShare ?? 0) / max(total, 1)), 2))
                }
            }
        }
        .frame(height: 8)
        .clipShape(RoundedRectangle(cornerRadius: 4))
    }
}

private struct BreakdownRowView: View {
    let row: BreakdownRowInfo
    let tone: Double?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    if let tone {
                        RoundedRectangle(cornerRadius: 2)
                            .fill(Theme.accent.opacity(tone))
                            .frame(width: 8, height: 8)
                            .alignmentGuide(.firstTextBaseline) { $0[.bottom] }
                    }
                    Text(row.label)
                        .font(row.depth == 0 ? .body.weight(.semibold) : .body)
                        .foregroundStyle(row.share == nil ? Theme.text3 : Color.primary)
                }
                Spacer(minLength: 8)
                weight
                value
            }
            if let d = row.detail {
                Text(row.fixed.map { "\(d): \(Theme.glyph($0))" } ?? d)
                    .font(.footnote).foregroundStyle(Theme.text3)
                    .padding(.leading, tone == nil ? 0 : 14)
            }
            ForEach(Array(row.items.enumerated()), id: \.offset) { _, item in
                HStack(alignment: .firstTextBaseline) {
                    Text(item.label)
                    Spacer()
                    if let n = item.note {
                        Text(n).foregroundStyle(Theme.text3)
                    }
                    if let v = item.display {
                        Text(v).monospacedDigit()
                            .strikethrough(!item.counts)
                            .accessibilityLabel(item.counts ? v : "\(v), zählt nicht")
                    }
                }
                .font(.subheadline)
                .foregroundStyle(item.counts ? Theme.text2 : Theme.text3)
                .padding(.leading, 14)
            }
        }
        .padding(.leading, CGFloat(row.depth) * 16)
        .accessibilityElement(children: .combine)
    }

    /// „50 %“, umverteilt „60 → 71 %“, zählt nicht: durchgestrichen
    @ViewBuilder private var weight: some View {
        let w = Pct.text(row.weight)
        Group {
            if let s = row.share {
                if abs(s - row.weight) >= 0.5 {
                    Text("\(Int(row.weight.rounded())) → \(Pct.text(s))")
                        .accessibilityLabel("\(Int(row.weight.rounded())) Prozent, umverteilt auf \(Pct.text(s))")
                } else {
                    Text(w)
                }
            } else {
                Text(w).strikethrough()
                    .accessibilityLabel("\(w), zählt nicht")
            }
        }
        .font(.subheadline.monospacedDigit())
        .foregroundStyle(Theme.text3)
    }

    @ViewBuilder private var value: some View {
        if let d = row.display {
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                Text(d).monospacedDigit()
                if let g = row.grade, row.depth == 0 || row.group {
                    Text(Theme.glyph(g)).monospaced().foregroundStyle(Theme.text2)
                }
            }
            .font(row.depth == 0 ? .body.weight(.semibold) : .body)
            .frame(minWidth: 56, alignment: .trailing)
        } else {
            Text("–").foregroundStyle(Theme.text3)
                .frame(minWidth: 56, alignment: .trailing)
        }
    }
}
