import Foundation

/// Ablageort der Datenbank: Application Support, mit vollständigem Dateischutz
/// und ausdrücklich vom iCloud-/iTunes-Backup ausgenommen (VO-DV I, Handreichung).
///
/// `.complete` bleibt bewusst (Datenbankprüfung 19.12.2026, M9): Die Datenbank wird nur im
/// Vordergrund nach dem Entsperren geöffnet, der Schlüssel ist ohnehin nur entsperrt lesbar
/// (`WhenUnlockedThisDeviceOnly`). Im Hintergrund schreibt nur der iCloud-Spiegel, und zwar
/// verschlüsselte Pakete in seinen eigenen Ordner (`completeUntilFirstUserAuthentication`).
/// Wird das Gerät während des Abgleichs beim Verlassen gesperrt, schlägt der Schreibschritt
/// fehl und wird zurückgenommen; die tägliche Prüfung wertet solche Lesefehler nicht als Schaden.
enum StorageLocation {
    static func databaseURL() throws -> URL {
        let fm = FileManager.default
        var dir = try fm.url(for: .applicationSupportDirectory, in: .userDomainMask,
                             appropriateFor: nil, create: true)
            .appendingPathComponent("NoKuS", isDirectory: true)
        try fm.createDirectory(at: dir, withIntermediateDirectories: true,
                               attributes: [.protectionKey: FileProtectionType.complete])

        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try dir.setResourceValues(values)

        return dir.appendingPathComponent("nokus.db")
    }

    /// Löscht die Datenbank samt Begleitdateien (-wal, -shm, -journal) und alle zur Seite gelegten.
    static func deleteAll() throws {
        try deleteFiles(of: try databaseURL())
        purgeSetAside(olderThanDays: 0)
    }

    /// Wie lange zur Seite gelegte Datenbanken aufbewahrt werden. Danach fallen sie beim Start weg:
    /// Sie enthalten Personendaten, die sonst keine Löschfrist erreicht.
    static let setAsideDays = 30

    /// Zur Seite gelegte Datenbanken älter als `days` Tage löschen (0 = alle).
    static func purgeSetAside(olderThanDays days: Int) {
        guard let dir = try? databaseURL().deletingLastPathComponent() else { return }
        let fm = FileManager.default
        let now = Int(Date.now.timeIntervalSince1970)
        for name in (try? fm.contentsOfDirectory(atPath: dir.path)) ?? [] {
            guard name.hasPrefix("nokus-zurückgelegt-") else { continue }
            let stamp = Int(name.dropFirst("nokus-zurückgelegt-".count).prefix { $0.isNumber }) ?? 0
            if now - stamp >= days * 86_400 {
                try? fm.removeItem(at: dir.appendingPathComponent(name))
            }
        }
    }

    /// Startfehler, „Neu beginnen“: Datenbank samt Begleitdateien nicht löschen, sondern unter
    /// neuem Namen daneben legen („nokus-zurückgelegt-<Zeit>.db“). So bleibt sie für eine spätere
    /// Rettung erhalten.
    static func setAside() throws {
        let db = try databaseURL()
        let fm = FileManager.default
        let stamp = Int(Date.now.timeIntervalSince1970)
        let base = db.deletingLastPathComponent()
            .appendingPathComponent("nokus-zurückgelegt-\(stamp).db").path
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let from = db.path + suffix
            if fm.fileExists(atPath: from) { try fm.moveItem(atPath: from, toPath: base + suffix) }
        }
    }

    /// Eigene Datei für das Beispiel, getrennt von den echten Daten (Caches, nicht im Backup).
    static func demoURL() throws -> URL {
        let fm = FileManager.default
        var dir = try fm.url(for: .cachesDirectory, in: .userDomainMask,
                             appropriateFor: nil, create: true)
            .appendingPathComponent("NoKuS-Beispiel", isDirectory: true)
        try fm.createDirectory(at: dir, withIntermediateDirectories: true,
                               attributes: [.protectionKey: FileProtectionType.complete])
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try dir.setResourceValues(values)
        return dir.appendingPathComponent("beispiel.db")
    }

    /// Entfernt das Beispiel (beim Beenden und beim nächsten Start, falls etwas liegen blieb).
    static func deleteDemo() throws {
        try deleteFiles(of: try demoURL())
    }

    private static func deleteFiles(of db: URL) throws {
        let fm = FileManager.default
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let url = URL(fileURLWithPath: db.path + suffix)
            if fm.fileExists(atPath: url.path) { try fm.removeItem(at: url) }
        }
    }
}
