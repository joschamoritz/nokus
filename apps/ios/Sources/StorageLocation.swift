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
}
