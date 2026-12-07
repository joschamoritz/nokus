import Foundation

/// Ablageort der Datenbank: Application Support, mit vollständigem Dateischutz
/// und ausdrücklich vom iCloud-/iTunes-Backup ausgenommen (VO-DV I, Handreichung).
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

    /// Löscht die Datenbank samt Begleitdateien (-wal, -shm, -journal).
    static func deleteAll() throws {
        try deleteFiles(of: try databaseURL())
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
