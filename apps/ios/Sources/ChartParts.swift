import SwiftUI

/// Gemeinsame Bausteine für übersichtliche Ansichten (Entscheidung 13.12.2026,
/// DESIGN.md „Übersichtlichkeit“): Balken aus Teilen, Status-Pill, Fortschritt.
/// Bedeutung steht immer zusätzlich als Text daneben, die Farbe ist nur Hilfe.

/// Abstufungen der Akzentfarbe für Anteile (wie im Rechenweg)
enum Tone {
    static func opacity(_ index: Int) -> Double { [1.0, 0.65, 0.42, 0.28, 0.18][index % 5] }
    static func accent(_ index: Int) -> Color { Theme.accent.opacity(opacity(index)) }
}

/// Ein waagrechter Balken aus Teilen, 2 pt Lücke, abgerundet. Teile mit Wert 0 entfallen.
struct SegmentBar: View {
    struct Part {
        var value: Double
        var color: Color
    }
    let parts: [Part]
    var height: CGFloat = 8

    var body: some View {
        let shown = parts.filter { $0.value > 0 }
        GeometryReader { geo in
            let gap: CGFloat = 2
            let total = shown.reduce(0) { $0 + $1.value }
            let width = geo.size.width - gap * CGFloat(max(shown.count - 1, 0))
            HStack(spacing: gap) {
                ForEach(Array(shown.enumerated()), id: \.offset) { _, p in
                    Rectangle()
                        .fill(p.color)
                        .frame(width: max(width * CGFloat(p.value / max(total, 0.0001)), 2))
                }
            }
        }
        .frame(height: height)
        .background(Theme.line)
        .clipShape(RoundedRectangle(cornerRadius: height / 2))
        .accessibilityHidden(true)
    }
}

/// Fortschritt „erledigt von gesamt“: erledigt in `pos`, Rest in `lineStrong`
struct ProgressStrip: View {
    let done: Int
    let total: Int
    var color: Color = Theme.pos
    var height: CGFloat = 8

    var body: some View {
        SegmentBar(parts: [.init(value: Double(done), color: color),
                           .init(value: Double(max(total - done, 0)), color: Theme.lineStrong)],
                   height: height)
    }
}

/// Kleine Status-Pill in den Statusfarben aus DESIGN.md
struct StatusPill: View {
    enum Kind { case neg, late, pos, accent, neutral }
    let text: String
    var kind: Kind = .neutral

    var body: some View {
        Text(text)
            .font(.caption.weight(.medium).monospacedDigit())
            .padding(.horizontal, 7).padding(.vertical, 2)
            .foregroundStyle(fg)
            .background(bg, in: Capsule())
    }

    private var fg: Color {
        switch kind {
        case .neg: Theme.neg
        case .late: Theme.late
        case .pos: Theme.pos
        case .accent: Theme.accent
        case .neutral: Theme.text2
        }
    }

    private var bg: Color {
        switch kind {
        case .neg: Theme.negSoft
        case .late: Theme.lateSoft
        case .pos: Theme.posSoft
        case .accent: Theme.accentSoft
        case .neutral: Theme.sunk
        }
    }
}

/// Kleine Legende „● 8 entschuldigt“ für Balken
struct LegendItem: View {
    let color: Color
    let text: String

    var body: some View {
        HStack(spacing: 4) {
            RoundedRectangle(cornerRadius: 2).fill(color).frame(width: 8, height: 8)
            Text(text)
        }
        .font(.footnote.monospacedDigit())
        .foregroundStyle(Theme.text2)
    }
}
