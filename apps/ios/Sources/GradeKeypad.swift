import SwiftUI

/// Tastenfeld für Noten: Punkte 0–15, Noten mit Tendenz oder ganze Noten (`whole`). Ersetzt das Textfeld, damit beim
/// Eintragen keine Bildschirmtastatur aufgeht (Rückmeldung vom 21.12.2026).
struct GradeKeypad: View {
    let points: Bool
    /// Ganze Noten 1–6 ohne + und − (Skala „grades“)
    var whole = false
    /// Hervorgehobener Wert, z. B. „2-“ oder „11“; leer = keiner
    var selected = ""
    /// Wert in der Schreibweise des Kerns („2-“ mit Bindestrich)
    let pick: (String) -> Void

    var body: some View {
        if points {
            // Mindestmaße statt fester: wachsen mit großer Schrift (N4)
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(minimum: 64, maximum: 96)), count: 4), spacing: 8) {
                ForEach((0...15).reversed(), id: \.self) { p in
                    key("\(p)", spoken: "\(p) Punkte")
                }
            }
            .frame(maxWidth: .infinity)
        } else if whole {
            // Ganze Noten: zwei Reihen 1–3 und 4–6
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(minimum: 64, maximum: 96)), count: 3), spacing: 8) {
                ForEach(1...6, id: \.self) { n in
                    key("\(n)", spoken: Theme.spoken("\(n)"))
                }
            }
            .frame(maxWidth: .infinity)
        } else {
            VStack(spacing: 8) {
                ForEach(1...6, id: \.self) { n in
                    HStack(spacing: 8) {
                        ForEach(n == 6 ? ["6"] : ["\(n)+", "\(n)", "\(n)-"], id: \.self) { g in
                            key(g, spoken: Theme.spoken(g))
                                .frame(maxWidth: 96)
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity)
        }
    }

    private func key(_ value: String, spoken: String) -> some View {
        let on = selected.trimmingCharacters(in: .whitespaces) == value
        return Button { pick(value) } label: {
            Text(Theme.glyph(value))
                .font(.title3.monospacedDigit().weight(on ? .bold : .regular))
                .frame(minWidth: 64, maxWidth: .infinity, minHeight: 48)
                .background(on ? Theme.accentSoft : Theme.sunk, in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(on ? Theme.accent : Color.clear, lineWidth: 1.5))
                .contentShape(Rectangle())
        }
        // Im Formular löste ein Tipp auf die Zeile sonst alle Tasten zugleich aus
        .buttonStyle(.borderless)
        .accessibilityLabel(Text(spoken))
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}
