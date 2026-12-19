import SwiftUI

/// Die NoKuS-Marke: fünf Punkte über einer Grundlinie, der zweite als Ring auf der Linie.
/// Einfarbig wie ein Symbol, Farbe nur über `.foregroundStyle(...)` (`accent` oder `text-3`).
/// Erlaubt nur an den Orten aus DESIGN.md (Sperre, Start, „Nichts offen“, Einrichtung,
/// Über NoKuS, Seitenleistenkopf, leere Seiten, PDF-Fußzeilen). Nie neben echten Werten, nie im Sichtschutz, nie auf dem externen Bildschirm.
///
/// `progress` (0…1) baut die Marke von links auf: erst die Punkte nacheinander, dann
/// Verbinder und Grundlinie. Animierbar, z. B. `withAnimation { progress = 1 }`.
struct NoKuSMark: View, Animatable {
    var progress: Double = 1

    var animatableData: Double {
        get { progress }
        set { progress = newValue }
    }

    /// Seitenverhältnis der Einheitsbox (aus dem 1024er-Icon: 924 × 384)
    static let aspect: CGFloat = 924 / 384

    var body: some View {
        Canvas { ctx, size in
            Self.draw(in: &ctx, size: size, progress: progress)
        }
        .aspectRatio(Self.aspect, contentMode: .fit)
        .accessibilityHidden(true)
    }

    // Geometrie in Icon-Pixeln (Box x 50…974, y 320…704)
    private static let box = CGRect(x: 50, y: 320, width: 924, height: 384)
    private static let points: [CGPoint] = [
        .init(x: 172, y: 512), .init(x: 342, y: 632), .init(x: 512, y: 392),
        .init(x: 682, y: 512), .init(x: 852, y: 392),
    ]
    private static let ring = 1
    private static let radius: CGFloat = 60
    private static let ringWidth: CGFloat = 18
    private static let baseline: (from: CGFloat, to: CGFloat, y: CGFloat) = (62, 962, 632)

    private static func draw(in ctx: inout GraphicsContext, size: CGSize, progress: Double) {
        let s = min(size.width / box.width, size.height / box.height)
        let ox = (size.width - box.width * s) / 2 - box.minX * s
        let oy = (size.height - box.height * s) / 2 - box.minY * s
        func p(_ q: CGPoint) -> CGPoint { .init(x: ox + q.x * s, y: oy + q.y * s) }
        // Unter 24 pt nur Punkte und Grundlinie (Verbinder würden zu Brei)
        let small = size.width < 24
        // Optische Größen: Unter 48 pt Punkte etwas größer und Ring mindestens 1,5 pt stark,
        // sonst verschwindet bei 32–40 pt (Seitenleiste, Über NoKuS) gerade das Kennzeichen, der Ring
        let dotScale: CGFloat = size.width < 48 ? 1.15 : 1
        let ringStroke = max(ringWidth * s, 1.5)

        // Ablauf: Punkte 0–0,6 (je einer nach dem anderen), Linien 0,5–1
        let dotPhase = { (i: Int) -> Double in
            let start = Double(i) * 0.1
            return min(max((progress - start) / 0.2, 0), 1)
        }
        let linePhase = min(max((progress - 0.5) / 0.5, 0), 1)

        // Ring freistellen: Linien laufen nicht durch ihn hindurch
        let ringCenter = p(points[ring])
        let ringOuter = radius * s * dotScale
        let hole = Path(ellipseIn: CGRect(x: ringCenter.x - ringOuter, y: ringCenter.y - ringOuter,
                                          width: ringOuter * 2, height: ringOuter * 2))

        if linePhase > 0 {
            var lines = ctx
            lines.opacity = 0.45
            lines.clip(to: hole, options: .inverse)
            // Grundlinie von links nach rechts
            let a = p(.init(x: baseline.from, y: baseline.y))
            let b = p(.init(x: baseline.to, y: baseline.y))
            var base = Path()
            base.move(to: a)
            base.addLine(to: .init(x: a.x + (b.x - a.x) * linePhase, y: a.y))
            lines.stroke(base, with: .foreground, lineWidth: max(12 * s, 1))
            if !small {
                var link = Path()
                link.addLines(points.map(p))
                lines.stroke(link.trimmedPath(from: 0, to: linePhase), with: .foreground,
                             style: .init(lineWidth: max(10 * s, 1), lineCap: .round))
            }
        }

        for (i, q) in points.enumerated() {
            let t = dotPhase(i)
            guard t > 0 else { continue }
            var dot = ctx
            dot.opacity = t
            // leicht von der Grundlinie her aufsteigen
            let c = p(.init(x: q.x, y: q.y + (1 - t) * 24))
            if i == ring {
                let r = radius * s * dotScale - ringStroke / 2
                let circle = Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2))
                dot.stroke(circle, with: .foreground, lineWidth: ringStroke)
            } else {
                let r = radius * s * dotScale
                dot.fill(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)),
                         with: .foreground)
            }
        }
    }
}

/// Marke auf leeren Seiten (`ContentUnavailableView`): grau, 56 pt wie bei „Nichts offen“.
/// `hidden` im Sichtschutz oder bei Bildschirmfreigabe – dann das übliche Symbol.
struct EmptyStateIcon: View {
    var fallback: String
    var hidden = false

    var body: some View {
        if hidden {
            Image(systemName: fallback)
        } else {
            NoKuSMark().frame(width: 56).foregroundStyle(Theme.text3)
        }
    }
}

/// „Halbjahr abgeschlossen“: einmal je Halbjahr statt „Nichts offen“, wenn der Halbjahresabschluss
/// aller Lerngruppen erledigt ist. Die Marke baut sich in `accent` auf, danach wie immer. Nur
/// Lerngruppen-Ebene, nie Personen oder Noten; im Sichtschutz greift vorher „Sichtschutz an“.
struct HalfClosedView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var progress: Double = 0
    @State private var done = false

    var body: some View {
        ContentUnavailableView {
            Label { Text("Halbjahr abgeschlossen") } icon: {
                NoKuSMark(progress: progress).frame(width: 56).foregroundStyle(Theme.accent)
            }
        } description: {
            Text("Der Halbjahresabschluss ist für alle Lerngruppen erledigt. Nichts mehr offen.")
        }
        .sensoryFeedback(.success, trigger: done)
        .task {
            if reduceMotion {
                progress = 1
            } else {
                try? await Task.sleep(for: .milliseconds(150))
                withAnimation(.easeOut(duration: 0.8)) { progress = 1 }
            }
            done = true
        }
    }
}

/// Kopf nach dem Koppeln (iPad, iPhone): die Marke still in `accent`. Der PC zeigt dasselbe;
/// es ist der eine Moment, in dem beide Geräte nebeneinander zu sehen sind.
struct PairedMark: View {
    var body: some View {
        Section {
            NoKuSMark()
                .frame(width: 56)
                .foregroundStyle(Theme.accent)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 8)
                .listRowBackground(Color.clear)
        }
    }
}

/// App-Symbol wählen (Über NoKuS): Standard, Papier, Tafel. Dunkel und getönt folgen beim
/// Standard dem System; die beiden anderen sind feste Fassungen (DESIGN.md, App-Symbol).
struct AppIconPicker: View {
    private static let choices: [(name: String?, label: String, preview: String)] = [
        (nil, "Standard", "Symbol-Standard"),
        ("AppIcon-Papier", "Papier", "Symbol-Papier"),
        ("AppIcon-Tafel", "Tafel", "Symbol-Tafel"),
    ]
    @State private var current = UIApplication.shared.alternateIconName

    var body: some View {
        HStack(spacing: 16) {
            ForEach(Self.choices, id: \.label) { c in
                Button {
                    guard UIApplication.shared.supportsAlternateIcons, current != c.name else { return }
                    UIApplication.shared.setAlternateIconName(c.name) { error in
                        if error == nil { current = c.name }
                    }
                } label: {
                    VStack(spacing: 6) {
                        Image(c.preview).resizable().frame(width: 56, height: 56)
                            .clipShape(RoundedRectangle(cornerRadius: 13, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous)
                                .stroke(current == c.name ? Theme.accent : Theme.line, lineWidth: current == c.name ? 2 : 1))
                        Text(c.label).font(.caption).foregroundStyle(current == c.name ? Color.primary : Theme.text2)
                    }
                }
                .buttonStyle(.plain)
                .accessibilityLabel("App-Symbol \(c.label)")
                .accessibilityAddTraits(current == c.name ? .isSelected : [])
            }
        }
        .frame(maxWidth: .infinity)
    }
}

/// Marke unter „Über NoKuS“: Antippen baut sie einmal neu auf und erklärt sie in einem Satz.
/// Ohne Werte, ohne Beamer, nur auf Antippen (DESIGN.md, Bewegung).
struct AboutMark: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var progress: Double = 1
    @State private var explained = false

    var body: some View {
        // als Knopf, damit VoiceOver, Sprachsteuerung und Tastatur die Marke erreichen (Treffläche ≥ 44 pt)
        Button {
            if !reduceMotion {
                progress = 0
                // erst im nächsten Durchlauf animieren, sonst fasst SwiftUI beides zusammen
                Task { @MainActor in
                    try? await Task.sleep(for: .milliseconds(30))
                    withAnimation(.easeOut(duration: 0.8)) { progress = 1 }
                }
            }
            explained = true
        } label: {
            NoKuSMark(progress: progress)
                .frame(width: 40)
                .foregroundStyle(Theme.accent)
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Marke erklären")
        .popover(isPresented: $explained) {
                Text("Fünf Punkte, eine Linie: die Punktreihe aus der Stunde, ohne Werte.")
                    .font(.subheadline)
                    .padding()
                    .frame(width: 280)
                    .presentationCompactAdaptation(.popover)
            }
    }
}

/// Die Wortmarke: „NoKuS“ immer Semibold mit leicht engerer Laufweite (−1 %), Größe je Ort.
/// Abstand zur Marke etwa ein Viertel ihrer Breite. Darunter, wo Platz ist, `tagline` in `text-2`.
struct NoKuSWordmark: View {
    var size: CGFloat = 17
    static let tagline = "Noten- und Kurssystem"

    var body: some View {
        ScaledWordmark(size: size)
    }
}

/// Wortmarke mit Dynamic Type (bis 1,5-fach), getrennt, damit `NoKuSWordmark(size:)` unverändert bleibt.
private struct ScaledWordmark: View {
    let size: CGFloat
    /// Faktor der Systemschrift (1 bei Standardgröße)
    @ScaledMetric(relativeTo: .headline) private var scale: CGFloat = 1

    var body: some View {
        let shown = size * min(scale, 1.5)
        Text("NoKuS")
            .font(.system(size: shown, weight: .semibold))
            .tracking(-0.01 * shown)
    }
}

/// Kleine Marke für PDF-Fußzeilen (20 pt, also ohne Verbinder). Feste Tintenfarbe `#3A4FB0`,
/// weil PDFs immer hell sind, unabhängig vom Dunkelmodus des Geräts.
struct PDFMark: View {
    var body: some View {
        NoKuSMark()
            .frame(width: 20)
            .foregroundStyle(Color(red: 0x3A / 255, green: 0x4F / 255, blue: 0xB0 / 255))
    }
}

extension VerticalAlignment {
    /// Mitte der Marke: Sperrbildschirm und Startbildschirm setzen sie an dieselbe Stelle
    private enum MarkCenter: AlignmentID {
        static func defaultValue(in d: ViewDimensions) -> CGFloat { d[VerticalAlignment.center] }
    }
    static let markCenter = VerticalAlignment(MarkCenter.self)
}

/// Moment nach der Einrichtung (einmal) und nach dem Schuljahreswechsel (jährlich): Die Marke baut
/// sich auf, darunter der Titel. Mit „Bewegung reduzieren“ steht sie still. Ruft `done` nach etwa 1,4 s auf.
struct SetupFinishedMoment: View {
    var title = "Fertig eingerichtet"
    let done: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var progress: Double = 0
    @State private var showText = false

    var body: some View {
        ZStack {
            Rectangle().fill(.background).ignoresSafeArea()
            VStack(spacing: 18) {
                NoKuSMark(progress: progress)
                    .frame(width: 88)
                    .foregroundStyle(Theme.accent)
                Text(title)
                    .font(.title3.weight(.semibold))
                    .opacity(showText ? 1 : 0)
            }
        }
        .task {
            // verschwindet nach etwa 1,4 s: für VoiceOver ansagen
            AccessibilityNotification.Announcement(title).post()
            if reduceMotion {
                progress = 1
                showText = true
                try? await Task.sleep(for: .seconds(1.0))
            } else {
                withAnimation(.easeOut(duration: 0.8)) { progress = 1 }
                try? await Task.sleep(for: .seconds(0.55))
                withAnimation(.easeOut(duration: 0.25)) { showText = true }
                try? await Task.sleep(for: .seconds(0.85))
            }
            done()
        }
    }
}
