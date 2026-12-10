import SwiftUI
import UniformTypeIdentifiers

/// Thema der Stunde aus Obsidian, nur lesend: Die Lehrkraft gibt einmal den Unterrichtsordner frei
/// (dauerhafte, sicherheitsbegrenzte Freigabe). NoKuS liest das Frontmatter, bei Stundenentwürfen
/// auch den Anfang des Textes (für das Thema), und schreibt nie in den Vault.
enum ObsidianFolder {
    private static let key = "obsidianFolderBookmark"

    static var isSet: Bool { UserDefaults.standard.data(forKey: key) != nil }

    static func save(_ url: URL) throws {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let data = try url.bookmarkData()
        UserDefaults.standard.set(data, forKey: key)
    }

    static func clear() { UserDefaults.standard.removeObject(forKey: key) }

    static func resolve() -> URL? {
        guard let data = UserDefaults.standard.data(forKey: key) else { return nil }
        var stale = false
        guard let url = try? URL(resolvingBookmarkData: data, bookmarkDataIsStale: &stale) else { return nil }
        if stale { try? save(url) }
        return url
    }

    /// Frontmatter (bis zum zweiten `---`) aller Markdown-Dateien unter dem Ordner.
    /// Gelesen werden höchstens die ersten 32 KB je Datei. Bei Stundenentwürfen geht dieser Anfang
    /// mit, damit der Kern das Thema wie im Wochen-Dashboard findet („Thema der Stunde“, H1).
    /// Höchstzahl gelesener Notizen, damit ein ganzer Vault das Gerät nicht lahmlegt.
    static let maxNotes = 20_000

    /// Liest im Hintergrund: Ein großer Vault auf dem Haupt-Thread ließ iOS die App beenden
    /// (TestFlight-Absturz 09.12.2026 auf dem iPhone).
    static func readFrontmattersInBackground() async -> (notes: [PlanNoteInput], skipped: Int)? {
        await Task.detached(priority: .utility) { ObsidianFolder.readFrontmatters() }.value
    }

    static func readFrontmatters() -> (notes: [PlanNoteInput], skipped: Int)? {
        guard let root = resolve() else { return nil }
        let scoped = root.startAccessingSecurityScopedResource()
        defer { if scoped { root.stopAccessingSecurityScopedResource() } }
        let keys: [URLResourceKey] = [.isRegularFileKey, .ubiquitousItemDownloadingStatusKey]
        guard let walker = FileManager.default.enumerator(at: root, includingPropertiesForKeys: keys,
                                                           options: [.skipsHiddenFiles, .skipsPackageDescendants]) else { return nil }
        var notes: [PlanNoteInput] = []
        var skipped = 0
        var seen = 0
        for case let url as URL in walker where url.pathExtension.lowercased() == "md" {
            seen += 1
            if seen > maxNotes { break }
            let values = try? url.resourceValues(forKeys: Set(keys))
            if values?.isRegularFile == false { continue }
            // Nicht geladene iCloud-Dateien nicht anfassen: Lesen würde auf den Download warten
            if let status = values?.ubiquitousItemDownloadingStatus, status == .notDownloaded {
                skipped += 1
                continue
            }
            let read: Data? = autoreleasepool {
                guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
                defer { try? handle.close() }
                return try? handle.read(upToCount: 32 * 1024)
            }
            guard let data = read else {
                skipped += 1
                continue
            }
            // Ein am Ende abgeschnittenes Zeichen wird ersetzt statt die ganze Notiz zu verwerfen
            let text = String(decoding: data, as: UTF8.self)
            var lines: [Substring] = []
            let all = text.split(separator: "\n", omittingEmptySubsequences: false)
            if text.hasPrefix("---") {
                // YAML-Frontmatter (Obsidian, iA Writer …) bis zum zweiten ---
                for (i, line) in all.enumerated() {
                    lines.append(line)
                    if i > 0, line.trimmingCharacters(in: .whitespaces) == "---" { break }
                }
            } else if all.first?.contains("::") == true {
                // Logseq: Eigenschaften „schlüssel:: wert“ am Seitenanfang
                for line in all {
                    guard line.contains("::") else { break }
                    lines.append(line)
                }
            } else {
                continue
            }
            let relative = url.path.replacingOccurrences(of: root.path + "/", with: "")
            let head = lines.joined(separator: "\n")
            // Stundenentwürfe mit Text (für das Thema), alle anderen nur mit dem Kopf
            notes.append(PlanNoteInput(path: relative, frontmatter: head.contains("Stundenentwurf") ? text : head))
        }
        return (notes, skipped)
    }
}

extension AppModel {
    /// Themen aus den Stundenentwürfen übernehmen (beim Öffnen der App und auf Knopfdruck).
    @discardableResult
    func syncObsidian() async -> TopicSummaryInfo? {
        // Im Beispiel keine echten Stundenthemen einlesen
        guard case .ready = phase, !isDemo, schoolYear != nil, !obsidianReading else { return nil }
        obsidianReading = true
        defer { obsidianReading = false }
        guard let read = await ObsidianFolder.readFrontmattersInBackground(),
              case .ready = phase, !isDemo, let y = schoolYear else { return nil }
        return perform { try $0.applyPlanTopics(schoolYearId: y.id, notes: read.notes) }
    }
}

/// Einstellungen → Thema und Kursbuch.
struct ObsidianSettingsView: View {
    let app: AppModel
    @State private var picking = false
    @State private var folderName = ObsidianFolder.resolve()?.lastPathComponent
    @State private var summary: TopicSummaryInfo?

    var body: some View {
        Form {
            Section {
                Toggle("Kursbuch in NoKuS führen", isOn: Binding(get: { app.courseBookOn }, set: { app.setCourseBook($0) }))
            } header: {
                Text("Kursbuch")
            } footer: {
                Text("Mit Kursbuch trägst du das Thema in der Stunde ein (Themen aus deinen Stundenentwürfen werden übernommen), und gehaltene Stunden ohne Thema erscheinen unter „Offen“. Ohne Kursbuch zeigt NoKuS Themen nur an.")
            }
            Section {
                if let folderName {
                    LabeledContent("Ordner", value: folderName)
                    Button {
                        Task { summary = await app.syncObsidian() }
                    } label: {
                        if app.obsidianReading {
                            HStack { ProgressView(); Text("Lese Notizen …") }
                        } else {
                            Text("Jetzt abgleichen").bold()
                        }
                    }
                    .disabled(app.obsidianReading)
                    Button("Freigabe entfernen", role: .destructive) {
                        ObsidianFolder.clear()
                        self.folderName = nil
                        summary = nil
                    }
                } else {
                    Button("Unterrichtsordner wählen …") { picking = true }
                }
            } footer: {
                Text("Wähle in der Dateien-App den Ordner mit deinen Stundenentwürfen (z. B. „2026-27_Unterricht“ in deinem Obsidian-Vault). NoKuS liest nur den Kopf jeder Notiz (kurs, datum, typ, status) und den Dateinamen und schreibt nichts in den Ordner. Von Hand gesetzte Themen bleiben unverändert.")
            }
            Section {
                NavigationLink("Anleitung: Stundenentwürfe anlegen") { NotesGuideView() }
            }
            if let s = summary {
                Section("Ergebnis") {
                    LabeledContent("Stundenentwürfe erkannt", value: "\(s.notes)")
                    LabeledContent("Themen übernommen", value: "\(s.set)")
                    if s.withoutLesson > 0 {
                        LabeledContent("Ohne Stunde an diesem Tag", value: "\(s.withoutLesson)")
                    }
                }
                if !s.unknownCourses.isEmpty {
                    Section {
                        ForEach(s.unknownCourses, id: \.self) { name in
                            HStack {
                                Text(name)
                                Spacer()
                                Menu("Zuordnen") {
                                    ForEach(app.sortedCourses, id: \.id) { c in
                                        Button(c.label) {
                                            app.perform { try $0.setObsidianName(courseId: c.id, name: name) }
                                            Task { summary = await app.syncObsidian() }
                                        }
                                    }
                                }
                            }
                        }
                    } header: {
                        Text("Kursnamen aus Obsidian ohne Lerngruppe")
                    } footer: {
                        Text("Heißt eine Lerngruppe in Obsidian anders als in NoKuS (z. B. „Q1 Deutsch GK“ statt „Q1 Deutsch G3“), ordne sie einmal zu.")
                    }
                }
            }
            if let m = app.message { Text(m).foregroundStyle(Theme.neg) }
        }
        .navigationTitle("Thema und Kursbuch")
        .fileImporter(isPresented: $picking, allowedContentTypes: [.folder]) { result in
            guard case .success(let url) = result else { return }
            do {
                try ObsidianFolder.save(url)
                folderName = url.lastPathComponent
                Task { summary = await app.syncObsidian() }
            } catch {
                app.message = error.localizedDescription
            }
        }
    }
}

/// Anleitung für Lehrkräfte: welche Apps gehen, wie ein Stundenentwurf aussehen muss.
struct NotesGuideView: View {
    @State private var copied = false

    static let template = """
    ---
    typ: Stundenentwurf
    kurs: 9b Deutsch
    datum: 2027-02-03
    thema: Erörterung – Argumente gewichten
    ---
    """

    var body: some View {
        List {
            Section {
                Text("NoKuS kann das Thema jeder Stunde aus deinen Stundenentwürfen übernehmen. Dafür braucht es nur einen Ordner mit Notizen als Markdown-Dateien (.md), die oben einen kurzen Kopf mit Kurs und Datum haben.")
            }
            Section {
                Label {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Obsidian").font(.headline)
                        Text("Empfohlen. Kostenlos, speichert jede Notiz als Datei im iCloud-Drive-Ordner, Vorlagen mit dem Plugin „Templater“. NoKuS ist mit Obsidian getestet.")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                } icon: {
                    Image(systemName: "star.fill").foregroundStyle(Theme.accent)
                }
                Label("iA Writer, 1Writer, Markor und andere Markdown-Editoren, die Dateien in einem Ordner ablegen", systemImage: "checkmark.circle")
                Label("Logseq (Eigenschaften wie „kurs:: 9b Deutsch“ am Seitenanfang)", systemImage: "checkmark.circle")
            } header: {
                Text("Diese Apps funktionieren")
            }
            Section {
                Label("Apple Notizen, GoodNotes, Notability, OneNote, Notion, Bear, Craft, Evernote", systemImage: "xmark.circle")
                    .foregroundStyle(Theme.neg)
            } header: {
                Text("Diese Apps funktionieren nicht")
            } footer: {
                Text("Sie speichern Notizen in einer eigenen Datenbank oder in der Cloud des Anbieters, nicht als Dateien in einem Ordner. NoKuS kann sie deshalb nicht lesen.")
            }
            Section {
                Text(Self.template)
                    .font(.callout.monospaced())
                    .textSelection(.enabled)
                Button(copied ? "Kopiert" : "Vorlage kopieren") {
                    UIPasteboard.general.string = Self.template
                    copied = true
                }
            } header: {
                Text("So sieht ein Stundenentwurf aus")
            } footer: {
                Text("Der Kopf steht ganz oben zwischen zwei Zeilen mit drei Strichen. Danach folgt dein Entwurf wie gewohnt – den liest NoKuS nicht.")
            }
            Section("Die Felder") {
                LabeledContent("typ", value: "immer „Stundenentwurf“")
                LabeledContent("kurs", value: "Name der Lerngruppe")
                LabeledContent("datum", value: "JJJJ-MM-TT")
                LabeledContent("thema", value: "optional, sonst der Dateiname")
                LabeledContent("status", value: "„ersetzt“ blendet aus")
            }
            Section {
                Text("Eine Stunde für zwei Lerngruppen an verschiedenen Tagen:")
                Text("kurs: [8a Geschichte, 8e Geschichte]\ndatum: 2026-11-26\ndatum_8e: 2026-11-30")
                    .font(.callout.monospaced())
                Text("„datum_8e“ gilt für die Lerngruppe, deren Name mit „8e“ beginnt, „datum“ für alle anderen.")
                    .font(.footnote).foregroundStyle(.secondary)
            } header: {
                Text("Mehrere Lerngruppen")
            }
            Section {
                Text("Heißt eine Lerngruppe in deinen Notizen anders als in NoKuS (z. B. „Q1 Deutsch GK“ statt „Q1 Deutsch G3“), zeigt NoKuS den Namen nach dem Abgleich an. Ordne ihn dort einmal zu.")
                Text("Ohne „thema“ wird der Dateiname zum Thema, ohne den Kursnamen und ohne das Wort „Stundenentwurf“: aus „9b Deutsch - D9.3 DS2 Stundenentwurf“ wird „D9.3 DS2“.")
            } header: {
                Text("Gut zu wissen")
            }
        }
        .navigationTitle("Anleitung")
    }
}
