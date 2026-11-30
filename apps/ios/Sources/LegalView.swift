import SwiftUI

/// Eine Norm, auf die sich NoKuS stützt (Rechtsquellen in der App.md, wörtlich geprüft am 24./25.11.2026).
struct LegalNorm: Identifiable {
    let id: String
    let title: String
    let source: String
    let text: String
    let inApp: String
}

/// Rechtsgrundlagen aus dem Kern (core/nokus-core/data/legal_nrw.json) – dieselben Texte wie am PC.
enum LegalNorms {
    static let basis: LegalBasisInfo = legalBasis()

    static let groups: [(String, [LegalNorm])] = basis.groups.map { g in
        (g.title, g.norms.map { LegalNorm(id: $0.id, title: $0.title, source: $0.source, text: $0.text, inApp: $0.inApp) })
    }

    static func norm(_ id: String) -> LegalNorm? {
        groups.flatMap(\.1).first { $0.id == id }
    }
}

/// Einstellungen → Rechtsgrundlagen.
struct LegalView: View {
    /// Norm, die hervorgehoben und angesprungen wird (z. B. aus dem Rechenweg)
    var highlight: String?

    var body: some View {
        ScrollViewReader { proxy in
            List {
                Section {
                    Text(LegalNorms.basis.note)
                        .font(.callout.weight(.medium))
                    Text(LegalNorms.basis.disclaimer)
                        .font(.footnote).foregroundStyle(.secondary)
                }
                ForEach(LegalNorms.groups, id: \.0) { group in
                    Section(group.0) {
                        ForEach(group.1) { n in
                            NormRow(norm: n, highlighted: n.id == highlight)
                                .id(n.id)
                        }
                    }
                }
                Section("Quellen und Stand") {
                    ForEach(LegalNorms.basis.sources, id: \.self) {
                        Text("NRW · \($0)").font(.footnote)
                    }
                    Text(LegalNorms.basis.checked)
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Rechtsgrundlagen")
            .onAppear {
                if let highlight { DispatchQueue.main.async { proxy.scrollTo(highlight, anchor: .top) } }
            }
        }
    }
}

private struct NormRow: View {
    let norm: LegalNorm
    let highlighted: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text("NRW").font(.caption2.weight(.bold))
                    .padding(.horizontal, 5).padding(.vertical, 1)
                    .background(Theme.accentSoft, in: RoundedRectangle(cornerRadius: 4))
                    .foregroundStyle(Theme.accent)
                Text(norm.title).font(.headline)
            }
            Text(norm.text).font(.callout)
            Label(norm.inApp, systemImage: "app.badge.checkmark")
                .font(.footnote).foregroundStyle(Theme.text2)
            Text(norm.source).font(.caption2).foregroundStyle(Theme.text3)
        }
        .padding(.vertical, 4)
        .listRowBackground(highlighted ? Theme.accentSoft : nil)
    }
}

/// Kurzer Normhinweis mit Link zur Rechtsgrundlagen-Seite (für Rechenweg und gesperrte Gewichte).
struct NormHint: View {
    let normId: String
    let summary: String

    var body: some View {
        NavigationLink {
            LegalView(highlight: normId)
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text("Regel nach NRW-Recht · \(LegalNorms.norm(normId)?.title ?? "")")
                    .font(.footnote.weight(.semibold))
                Text(summary).font(.footnote).foregroundStyle(.secondary)
            }
        }
    }
}
