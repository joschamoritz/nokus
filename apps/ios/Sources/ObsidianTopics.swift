import SwiftUI
import UniformTypeIdentifiers

/// Thema der Stunde aus Obsidian, nur lesend: Die Lehrkraft gibt einmal den Unterrichtsordner frei
/// (dauerhafte, sicherheitsbegrenzte Freigabe). NoKuS liest von jeder Notiz nur das Frontmatter
/// und schreibt nie in den Vault.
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
    /// Gelesen werden höchstens die ersten 8 KB je Datei; Text danach wird nicht angesehen.
    static func readFrontmatters() -> (notes: [PlanNoteInput], skipped: Int)? {
        guard let root = resolve() else { return nil }
        let scoped = root.startAccessingSecurityScopedResource()
        defer { if scoped { root.stopAccessingSecurityScopedResource() } }
        guard let walker = FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil,
                                                           options: [.skipsHiddenFiles]) else { return nil }
        var notes: [PlanNoteInput] = []
        var skipped = 0
        for case let url as URL in walker where url.pathExtension.lowercased() == "md" {
            guard let handle = try? FileHandle(forReadingFrom: url),
                  let data = try? handle.read(upToCount: 8192) else {
                skipped += 1 // z. B. noch nicht aus iCloud geladen
                continue
            }
            try? handle.close()
            guard let text = String(data: data, encoding: .utf8), text.hasPrefix("---") else { continue }
            var lines: [Substring] = []
            for (i, line) in text.split(separator: "\n", omittingEmptySubsequences: false).enumerated() {
                lines.append(line)
                if i > 0, line.trimmingCharacters(in: .whitespaces) == "---" { break }
            }
            let relative = url.path.replacingOccurrences(of: root.path + "/", with: "")
            notes.append(PlanNoteInput(path: relative, frontmatter: lines.joined(separator: "\n")))
        }
        return (notes, skipped)
    }
}

extension AppModel {
    /// Themen aus den Stundenentwürfen übernehmen (beim Öffnen der App und auf Knopfdruck).
    @discardableResult
    func syncObsidian() -> TopicSummaryInfo? {
        guard case .ready = phase, let y = schoolYear, let read = ObsidianFolder.readFrontmatters() else { return nil }
        return perform { try $0.applyPlanTopics(schoolYearId: y.id, notes: read.notes) }
    }
}

/// Einstellungen → Thema aus Obsidian.
struct ObsidianSettingsView: View {
    let app: AppModel
    @State private var picking = false
    @State private var folderName = ObsidianFolder.resolve()?.lastPathComponent
    @State private var summary: TopicSummaryInfo?

    var body: some View {
        Form {
            Section {
                if let folderName {
                    LabeledContent("Ordner", value: folderName)
                    Button("Jetzt abgleichen") { summary = app.syncObsidian() }.bold()
                    Button("Freigabe entfernen", role: .destructive) {
                        ObsidianFolder.clear()
                        self.folderName = nil
                        summary = nil
                    }
                } else {
                    Button("Unterrichtsordner wählen …") { picking = true }
                }
            } footer: {
                Text("Wähle in der Dateien-App den Ordner mit deinen Stundenentwürfen (z. B. „2026-27_Unterricht“ im Obsidian-Vault). NoKuS liest nur das Frontmatter (kurs, datum, typ, status) und den Dateinamen und schreibt nichts in den Vault. Von Hand gesetzte Themen bleiben unverändert.")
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
                                            summary = app.syncObsidian()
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
        .navigationTitle("Thema aus Obsidian")
        .fileImporter(isPresented: $picking, allowedContentTypes: [.folder]) { result in
            guard case .success(let url) = result else { return }
            do {
                try ObsidianFolder.save(url)
                folderName = url.lastPathComponent
                summary = app.syncObsidian()
            } catch {
                app.message = error.localizedDescription
            }
        }
    }
}
