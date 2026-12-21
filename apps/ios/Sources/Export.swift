import SwiftUI

/// PDF aus SwiftUI-Seiten (A4) und CSV für Excel – erzeugt im temporären Ordner, geteilt über das Teilen-Blatt.
enum Export {
    /// A4 hoch bzw. quer in Punkt
    static let a4 = CGSize(width: 595, height: 842)
    static let a4Landscape = CGSize(width: 842, height: 595)

    static func tempURL(_ name: String) -> URL {
        let safe = name.replacingOccurrences(of: "/", with: "-")
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(safe)
        try? FileManager.default.removeItem(at: url)
        return url
    }

    /// Vorschau im Teilen-Blatt: Marke und Dateiname statt einer Miniatur der ersten Seite.
    /// Die zeigte bei Notenliste oder Auskunft Namen und Noten, auch bei laufender Spiegelung.
    static func preview(_ url: URL) -> SharePreview<Image, Never> {
        SharePreview(url.deletingPathExtension().lastPathComponent, image: Image("LaunchMark"))
    }

    /// Datei nur lesbar, solange das iPad entsperrt ist (wie die Datenbank).
    static func protect(_ url: URL) {
        try? FileManager.default.setAttributes([.protectionKey: FileProtectionType.complete],
                                               ofItemAtPath: url.path)
    }

    /// Unterordner für gefüllte Noten42-Kopien (Klartext). Er wird beim Start ganz geleert, gleich
    /// welche Endung die gewählte Datei hatte (Sicherheitsprüfung 14.12.2026, F-5eda4004cd).
    private static var noten42Dir: URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("noten42", isDirectory: true)
    }

    /// Ziel für eine gefüllte Noten42-Kopie; `nil`, wenn der Ordner nicht anzulegen ist.
    static func noten42URL(_ name: String) -> URL? {
        let dir = noten42Dir
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        } catch {
            return nil
        }
        let safe = name.replacingOccurrences(of: "/", with: "-")
        let url = dir.appendingPathComponent(safe)
        try? FileManager.default.removeItem(at: url)
        return url
    }

    /// Beim Start: Exporte, die nach einem Absturz im temporären Ordner liegen geblieben sind.
    static func purgeTemp() {
        let fm = FileManager.default
        let dir = fm.temporaryDirectory
        // „not“/„znot“: gefüllte Noten42-Kopien älterer Fassungen lagen direkt im Ordner
        let kinds: Set<String> = ["pdf", "csv", "zip", "nokus-backup", "xlsx", "xlsm", "not", "znot"]
        for url in (try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)) ?? []
        where kinds.contains(url.pathExtension.lowercased()) {
            try? fm.removeItem(at: url)
        }
        try? fm.removeItem(at: noten42Dir)
    }

    /// Schreibt mehrere Seiten als ein PDF.
    @MainActor
    static func pdf<Page: View>(name: String, size: CGSize, pages: [Page]) -> URL? {
        let url = tempURL(name)
        var box = CGRect(origin: .zero, size: size)
        // Metadaten: Ersteller „NoKuS <Version>“, Titel wie der Dateiname
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
        let info: [CFString: Any] = [
            kCGPDFContextCreator: "NoKuS \(version)".trimmingCharacters(in: .whitespaces),
            kCGPDFContextTitle: (name as NSString).deletingPathExtension,
        ]
        guard let ctx = CGContext(url as CFURL, mediaBox: &box, info as CFDictionary) else { return nil }
        for page in pages {
            let renderer = ImageRenderer(content: page.frame(width: size.width, height: size.height).background(Color.white))
            renderer.proposedSize = ProposedViewSize(size)
            ctx.beginPDFPage(nil)
            renderer.render { _, render in render(ctx) }
            ctx.endPDFPage()
        }
        ctx.closePDF()
        protect(url)
        return url
    }

    /// Ein CSV-Feld. Gleiche Regeln wie im Kern (`archive.rs`, `csv_field`) und am PC (`app.js`):
    /// „+“, „-“, „=“, „@“ am Anfang liest Excel als Formel (Eindrücke): Apostroph davor, auch nach
    /// Leerraum und nach jedem Komma (falls ein Programm Komma als Trenner nimmt); in
    /// Anführungszeichen bei Semikolon, Komma, Anführungszeichen, Tab oder Zeilenumbruch
    /// (Sicherheitsprüfung 14.12.2026, X-1df8269cbb). Ebenso nach jedem Zeilenumbruch; davor
    /// übersprungen werden Anführungszeichen und `csvBlank` (zweite Prüfung 14.12.2026).
    static func csvField(_ raw: String) -> String {
        let formula: Set<Unicode.Scalar> = ["=", "+", "-", "@"]
        let special: Set<Unicode.Scalar> = [";", ",", "\"", "\t", "\n", "\r"]
        /// Leerraum (White_Space), Steuerzeichen (Cc), Formatzeichen (Cf, u. a. U+FEFF) als feste
        /// Liste (Unicode 16), gleich wie `csv_blank` in archive.rs und `CSV_BLANK` in app.js
        let csvBlank: [ClosedRange<UInt32>] = [
            0x0000...0x0020, 0x007F...0x00A0, 0x00AD...0x00AD, 0x0600...0x0605, 0x061C...0x061C,
            0x06DD...0x06DD, 0x070F...0x070F, 0x0890...0x0891, 0x08E2...0x08E2, 0x1680...0x1680,
            0x180E...0x180E, 0x2000...0x200F, 0x2028...0x202F, 0x205F...0x2064, 0x2066...0x206F,
            0x3000...0x3000, 0xFEFF...0xFEFF, 0xFFF9...0xFFFB, 0x110BD...0x110BD,
            0x110CD...0x110CD, 0x13430...0x1343F, 0x1BCA0...0x1BCA3, 0x1D173...0x1D17A,
            0xE0001...0xE0001, 0xE0020...0xE007F,
        ]
        func skip(_ s: Unicode.Scalar) -> Bool {
            s == "\"" || csvBlank.contains(where: { $0.contains(s.value) })
        }
        let scalars = Array(raw.unicodeScalars)
        var out = String.UnicodeScalarView()
        if let first = scalars.first(where: { !skip($0) }), formula.contains(first) {
            out.append("'")
        } else if scalars.first == "\t" || scalars.first == "\r" {
            out.append("'")
        }
        // nach Komma oder Zeilenumbruch: Apostroph vor das erste Zeichen, das nicht übersprungen
        // wird, wenn es ein Formelzeichen ist
        var pending = false
        for s in scalars {
            if pending {
                if formula.contains(s) {
                    out.append("'")
                    pending = false
                } else if !skip(s) {
                    pending = false
                }
            }
            out.append(s)
            // auch nach Tab (Tab als Trenner, Property-Test 19.12.2026)
            if s == "," || s == "\t" || s == "\n" || s == "\r" { pending = true }
        }
        guard out.contains(where: { special.contains($0) }) else { return String(out) }
        var quoted = String.UnicodeScalarView()
        quoted.append("\"")
        for s in out {
            quoted.append(s)
            if s == "\"" { quoted.append("\"") }
        }
        quoted.append("\"")
        return String(quoted)
    }

    /// CSV mit Semikolon (deutsches Excel) und BOM, damit Umlaute stimmen.
    static func csv(name: String, rows: [[String]]) -> URL? {
        let url = tempURL(name)
        let text = "\u{FEFF}" + rows.map { $0.map(csvField).joined(separator: ";") }.joined(separator: "\r\n")
        do {
            try Data(text.utf8).write(to: url, options: [.atomic, .completeFileProtection])
            return url
        } catch {
            return nil
        }
    }
}

// MARK: - Notenspiegel

/// Balken je Notenstufe (für Ansicht und PDF).
struct DistributionBars: View {
    let stats: AssessmentStatsInfo
    var height: CGFloat = 120

    private var labels: [String] {
        stats.scale == "points"
            ? ["15–13", "12–10", "9–7", "6–4", "3–1", "0"]
            : ["1", "2", "3", "4", "5", "6"]
    }

    var body: some View {
        let maxCount = max(1, stats.counts.max() ?? 1)
        HStack(alignment: .bottom, spacing: 10) {
            ForEach(0..<6, id: \.self) { i in
                let c = i < stats.counts.count ? stats.counts[i] : 0
                VStack(spacing: 4) {
                    Text("\(c)").font(.callout.monospacedDigit().weight(.semibold))
                    RoundedRectangle(cornerRadius: 4)
                        .fill(i >= 4 ? Color(red: 0.6, green: 0.27, blue: 0.13) : Color(red: 0.23, green: 0.31, blue: 0.69))
                        .frame(height: max(2, height * CGFloat(c) / CGFloat(maxCount)))
                    Text(labels[i]).font(.caption.monospacedDigit())
                }
                .frame(maxWidth: .infinity)
            }
        }
    }
}

/// Kopf mit Kennzahlen.
struct StatsSummary: View {
    let stats: AssessmentStatsInfo

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("\(stats.n) Arbeiten bewertet\(stats.meanDisplay.map { " · Durchschnitt \($0)" } ?? "")")
            let below = stats.counts.count == 6 ? stats.counts[4] + stats.counts[5] : 0
            if stats.n > 0 {
                Text("unter ausreichend: \(below) (\(Int((Double(below) / Double(stats.n) * 100).rounded())) %)")
            }
            if stats.makeup + stats.exempt + stats.missing > 0 {
                Text([stats.makeup > 0 ? "\(stats.makeup) nachschreiben" : nil,
                      stats.exempt > 0 ? "\(stats.exempt) befreit" : nil,
                      stats.missing > 0 ? "\(stats.missing) ohne Eintrag" : nil].compactMap { $0 }.joined(separator: " · "))
            }
        }
        .font(.callout)
    }
}

/// PDF-Seite des Notenspiegels (ohne Namen – zum Aushang oder für die Akte).
struct StatsPDFPage: View {
    let stats: AssessmentStatsInfo

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            Text("Notenspiegel").font(.system(size: 26, weight: .bold))
            Text("\(stats.courseLabel) · \(stats.label) · \(ISODay.short(stats.date))").font(.system(size: 15))
            DistributionBars(stats: stats, height: 220)
                .padding(.vertical, 10)
            StatsSummary(stats: stats)
            Spacer()
            HStack(spacing: 6) {
                PDFMark()
                Text("Erstellt mit NoKuS am \(Date.now.formatted(date: .numeric, time: .omitted))")
                    .font(.system(size: 9)).foregroundStyle(.gray)
            }
        }
        .foregroundStyle(.black)
        .padding(48)
    }
}

/// Notenspiegel im Spaltenblatt mit Teilen als PDF.
struct StatsSection: View {
    let app: AppModel
    let assessmentId: String
    @State private var stats: AssessmentStatsInfo?
    @State private var pdf: URL?

    var body: some View {
        Section("Notenspiegel") {
            if let s = stats {
                if s.n == 0 {
                    Text("Noch keine Werte eingetragen.").foregroundStyle(.secondary)
                } else {
                    DistributionBars(stats: s).padding(.vertical, 6)
                    StatsSummary(stats: s)
                    if let pdf {
                        ShareLink(item: pdf, preview: Export.preview(pdf)) { Label("Notenspiegel als PDF teilen", systemImage: "square.and.arrow.up") }
                    } else {
                        Button("Notenspiegel als PDF") {
                            pdf = Export.pdf(name: "Notenspiegel \(s.courseLabel) \(s.label) \(s.date).pdf", size: Export.a4,
                                             pages: [StatsPDFPage(stats: s)])
                        }
                    }
                }
            }
        }
        .onAppear { stats = app.perform { try $0.assessmentStats(assessmentId: assessmentId) } }
        .onDisappear { if let pdf { try? FileManager.default.removeItem(at: pdf) } }
    }
}

// MARK: - Notenliste

/// Notenliste einer Lerngruppe als PDF (A4 quer, mehrere Seiten) oder CSV.
struct GradeListExportSheet: View {
    let model: GradebookModel
    @State private var file: URL?
    /// App-weiter Bildschirmwächter (M3)
    private var monitor: PrivacyMonitor { model.app.privacy }
    @Environment(\.dismiss) private var dismiss

    private var title: String {
        let period = model.part == 0 ? "\(model.half). Halbjahr" : "\(model.half == 1 ? model.part : model.part + 2). Quartal"
        return "\(model.course.label) · \(period)"
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Button("Als PDF (Tabelle, A4 quer)") { file = makePDF() }
                    Button("Als CSV (für Excel)") { file = makeCSV() }
                } footer: {
                    Text("Die Datei enthält Namen und Noten. Lege sie nur auf einem dienstlich zulässigen Speicher ab und lösche sie, wenn du sie nicht mehr brauchst.")
                }
                if let file {
                    Section {
                        // Im Sichtschutz nicht teilen: Mail und Dateien zeigen eine Vorschau mit
                        // Namen und Noten (Sicherheitsprüfung 14.12.2026, A5)
                        if model.app.privacyManual || monitor.screenShared {
                            Label("Teilen ist während des Sichtschutzes aus", systemImage: "eye.slash")
                                .foregroundStyle(.secondary)
                        } else {
                            ShareLink(item: file, preview: Export.preview(file)) { Label("\(file.lastPathComponent) teilen", systemImage: "square.and.arrow.up") }
                        }
                    }
                }
            }
            .navigationTitle("Notenliste exportieren")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
        }
        .onDisappear { if let file { try? FileManager.default.removeItem(at: file) } }
    }

    private var header: [String] {
        var h: [String] = ["Name", "Vorname", "Eindrücke"]
        h += model.columns.map { $0.assessment.label }
        h += model.topNodes.map { "Σ \($0.label)" }
        h.append("Vorschlag")
        // Im Quartal ist die Quartalsnote die Note der Liste, die Halbjahresnote gehört nicht hinein
        h += model.partKeys.map { model.part == 0 ? model.partLabel(for: $0) : "Quartalsnote" }
        if model.part == 0 { h.append("Note") }
        return h
    }

    private func row(_ r: GradeRowInfo) -> [String] {
        var out: [String] = [r.lastName, r.firstName, r.impressionDisplay ?? ""]
        out += model.columns.map { c in GradeLabels.score(model.score(r, c.assessment)) }
        out += model.topNodes.map { model.nodeValue(r, $0)?.display ?? "" }
        let proposal: [String] = [r.proposal, r.proposalAlternative].compactMap { $0 }.map(Theme.glyph)
        out.append(proposal.joined(separator: " / "))
        out += model.partKeys.map { model.partGrade(r, key: $0).map(Theme.glyph) ?? "" }
        if model.part == 0 { out.append(r.setGrade.map(Theme.glyph) ?? "") }
        return out
    }

    private func makeCSV() -> URL? {
        guard let b = model.book else { return nil }
        return Export.csv(name: "Notenliste \(title) \(ISODay.string(.now)).csv", rows: [header] + b.rows.map(row))
    }

    private func makePDF() -> URL? {
        guard let b = model.book else { return nil }
        let perPage = 22
        let chunks = stride(from: 0, to: max(b.rows.count, 1), by: perPage).map {
            Array(b.rows[$0..<min($0 + perPage, b.rows.count)])
        }
        let pages = chunks.enumerated().map { i, rows in
            GradeListPDFPage(title: title, header: header, rows: rows.map(row), page: i + 1, pages: chunks.count)
        }
        return Export.pdf(name: "Notenliste \(title) \(ISODay.string(.now)).pdf", size: Export.a4Landscape, pages: pages)
    }
}

private struct GradeListPDFPage: View {
    let title: String
    let header: [String]
    let rows: [[String]]
    let page: Int
    let pages: Int

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Notenliste · \(title)").font(.system(size: 16, weight: .bold))
                Spacer()
                Text("Seite \(page) von \(pages)").font(.system(size: 9))
            }
            Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 4) {
                GridRow {
                    ForEach(Array(header.enumerated()), id: \.offset) { _, h in
                        Text(h).font(.system(size: 8, weight: .semibold)).lineLimit(2)
                    }
                }
                Divider().gridCellUnsizedAxes(.horizontal)
                ForEach(Array(rows.enumerated()), id: \.offset) { _, r in
                    GridRow {
                        ForEach(Array(r.enumerated()), id: \.offset) { i, v in
                            Text(v)
                                .font(.system(size: 9, weight: i == r.count - 1 ? .bold : .regular).monospacedDigit())
                                .lineLimit(1)
                        }
                    }
                }
            }
            Spacer()
            HStack(spacing: 6) {
                PDFMark()
                Text("Erstellt mit NoKuS am \(Date.now.formatted(date: .numeric, time: .omitted)). Der Vorschlag ist keine Note; die Note setzt die Lehrkraft.")
                    .font(.system(size: 8)).foregroundStyle(.gray)
            }
        }
        .foregroundStyle(.black)
        .padding(32)
    }
}
