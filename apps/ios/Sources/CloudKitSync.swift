import CloudKit
import Foundation

// Abgleich zwischen iPad und iPhone über CloudKit (Etappe 2, Plan „iPhone und Abgleich“).
//
// CloudKit ist nur ein weiterer Weg für dieselben versiegelten Pakete: Der Kern gleicht wie beim
// Cloud-Ordner mit einem lokalen Ordner ab (`sync_folder_only`, nur die Apple-Geräte), und
// dieser Ordner wird mit der privaten CloudKit-Datenbank gespiegelt. Ein Datensatz je Datei,
// also je Richtung und Gerätepaar; der Inhalt ist schon Ende-zu-Ende verschlüsselt (CKAsset).
// Der PC gleicht weiter über den Cloud-Ordner oder das WLAN ab.

enum CloudKitSync {
    /// Container aus der Info.plist. Steht nur dort, wenn das Projekt die iCloud-Berechtigung
    /// hat (project.yml); ohne Berechtigung würde CKContainer die App beenden.
    static var containerID: String? {
        let id = Bundle.main.object(forInfoDictionaryKey: "NoKuSCloudKitContainer") as? String
        return (id?.isEmpty ?? true) ? nil : id
    }

    static var available: Bool { containerID != nil }

    static let enabledKey = "syncCloudKit"

    /// In den Einstellungen eingeschaltet (und in diesem Build verfügbar)
    static var enabled: Bool { available && UserDefaults.standard.bool(forKey: enabledKey) }

    /// Arbeitsordner: hier liegen die gespiegelten Paketdateien und der Zustand der Engine.
    /// Nur versiegelte Pakete, daher bis zur ersten Entsperrung geschützt (Push im Hintergrund),
    /// nicht im Backup.
    static func baseDir() throws -> URL {
        let fm = FileManager.default
        var dir = try fm.url(for: .applicationSupportDirectory, in: .userDomainMask,
                             appropriateFor: nil, create: true)
            .appendingPathComponent("NoKuS-CloudKit", isDirectory: true)
        try fm.createDirectory(at: dir, withIntermediateDirectories: true,
                               attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? dir.setResourceValues(values)
        return dir
    }

    static func mirrorDir() throws -> URL {
        let dir = try baseDir().appendingPathComponent("Pakete", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var shared: CloudMirror?
    /// Gerätekennung, für die `shared` angelegt wurde
    nonisolated(unsafe) private static var sharedFor: String?

    /// Spiegel für dieses Gerät (einmal angelegt, dann wiederverwendet). Nach einer Wiederherstellung
    /// hat das Gerät eine neue Kennung: dann den alten Spiegel stilllegen und neu anlegen.
    static func mirror(store: NokusStore) throws -> CloudMirror {
        lock.lock()
        defer { lock.unlock() }
        let me = try store.deviceId()
        if let m = shared, sharedFor == me { return m }
        shared?.retire()
        shared = nil
        guard let id = containerID else { throw CloudKitUnavailable() }
        let m = try CloudMirror(containerID: id, base: try baseDir(), dir: try mirrorDir(), me: me)
        shared = m
        sharedFor = me
        UserDefaults.standard.set(me, forKey: deviceKey)
        return m
    }

    /// Gerätekennung des zuletzt angelegten Spiegels (keine Schülerdaten, nur eine UUID)
    private static let deviceKey = "cloudKitDeviceId"

    /// Beim Start der App, auch wenn iOS sie für einen Push im Hintergrund startet: Spiegel gleich
    /// anlegen. CKSyncEngine legt die Subscription selbst an und nimmt Pushs selbst an, aber nur,
    /// wenn eine Engine im Prozess lebt; sonst holt sie erst der nächste Abgleich nach dem Entsperren.
    /// Die Datenbank ist hier noch zu, daher die Kennung vom letzten Abgleich. Nur, wenn der
    /// gespeicherte Zustand lesbar ist (nach einem Neustart vor dem ersten Entsperren nicht):
    /// Sonst begänne die Engine mit leerem Zustand und lüde alles neu.
    static func startAtLaunch() {
        guard enabled, let id = containerID,
              let me = UserDefaults.standard.string(forKey: deviceKey), CloudMirror.isDeviceID(me),
              let base = try? baseDir(),
              (try? Data(contentsOf: base.appendingPathComponent("engine.json"))) != nil
        else { return }
        lock.lock()
        defer { lock.unlock() }
        guard shared == nil else { return }
        do {
            shared = try CloudMirror(containerID: id, base: base, dir: try mirrorDir(), me: me)
            sharedFor = me
        } catch {
            // Kein Problem: Der Abgleich nach dem Entsperren legt den Spiegel an
        }
    }

    /// Vor dem Einschalten: Ist auf dem Gerät ein iCloud-Konto bereit? Liefert einen Hinweis, wenn
    /// sicher keines da ist (kein Konto, eingeschränkt); sonst `nil`. Unklare Fälle (offline,
    /// vorübergehend) lassen das Einschalten zu, Fehler meldet dann der Abgleich selbst.
    /// Ohne diese Prüfung blieb der Schalter an, ohne dass je etwas ankam (Prüfung 19.12.2026, S6).
    static func accountProblem() async -> String? {
        guard let id = containerID else { return CloudKitUnavailable().errorDescription }
        do {
            switch try await CKContainer(identifier: id).accountStatus() {
            case .noAccount:
                return "Auf diesem \(Device.name) ist kein Apple-Konto mit iCloud angemeldet. Melde dich in den Einstellungen unter „Apple-Konto“ an und schalte iCloud dann hier ein."
            case .restricted:
                return "iCloud ist auf diesem \(Device.name) eingeschränkt, etwa durch Bildschirmzeit oder eine Geräteverwaltung."
            default:
                return nil
            }
        } catch {
            return nil
        }
    }

    /// Ein Durchgang: holen, mit dem Kern abgleichen (nur `peers`), eigene Dateien hochladen.
    static func sync(store: NokusStore, peers: [String], snapshot: String?) async throws -> SyncResult {
        let m = try mirror(store: store)
        let dir = try mirrorDir()
        // Ohne Netz trotzdem lokal weiter: Die eigenen Pakete warten dann auf das Hochladen.
        var fetchError: Error?
        do { try await m.fetch() } catch { fetchError = error }
        for p in peers {
            // Erst nach dem Schreiben vergessen, sonst schließt die Kopplung nie ab
            if let hello = PendingHello.all[p] {
                try writeSyncHello(dir: dir.path, hello: hello)
                _ = PendingHello.take(for: p)
            }
        }
        var result = try await Task.detached {
            try store.syncFolderOnly(dir: dir.path, snapshot: snapshot, only: peers)
        }.value
        m.queueOwnFiles()
        do {
            try await m.send()
        } catch {
            result.errors.append("iCloud: \(error.localizedDescription)")
        }
        if let fetchError, result.errors.isEmpty {
            result.errors.append("iCloud: \(fetchError.localizedDescription)")
        }
        return result
    }

    /// Die Pakete in iCloud entfernen: die Zone „NoKuS“ in der privaten Datenbank löschen
    /// (beim Ausschalten und bei „Alles löschen“, Datenschutzprüfung 20.12.2026, D2; Löschpflicht
    /// § 9 Abs. 3 VO-DV I). Vorher `reset()`, sonst legt der eigene Spiegel die Zone gleich neu an.
    /// Ein anderes Gerät, das iCloud weiter nutzt, legt die Zone und seine eigenen Pakete beim
    /// nächsten Abgleich wieder an (`fetchedDatabaseChanges`). Liefert einen Hinweis, wenn es nicht
    /// ging (z. B. offline), sonst `nil`.
    static func removeFromCloud() async -> String? {
        guard let id = containerID else { return nil }
        do {
            _ = try await CKContainer(identifier: id).privateCloudDatabase
                .deleteRecordZone(withID: CloudMirror.zoneID)
            return nil
        } catch let error as CKError where error.code == .zoneNotFound || error.code == .unknownItem {
            return nil
        } catch {
            return "Die verschlüsselten Pakete in iCloud ließen sich nicht entfernen (\(error.localizedDescription)). Du kannst sie in den iOS-Einstellungen unter Apple-Konto › iCloud › Speicher verwalten › NoKuS löschen."
        }
    }

    /// Alles Lokale vergessen (beim Ausschalten und beim Löschen aller Daten). Die Pakete in
    /// iCloud entfernt danach `removeFromCloud()`.
    static func reset() {
        lock.lock()
        // Die Engine bleibt im System registriert: alten Spiegel stilllegen, nicht nur vergessen
        shared?.retire()
        shared = nil
        lock.unlock()
        UserDefaults.standard.removeObject(forKey: enabledKey)
        UserDefaults.standard.removeObject(forKey: deviceKey)
        if let dir = try? baseDir() { try? FileManager.default.removeItem(at: dir) }
    }

    struct CloudKitUnavailable: LocalizedError {
        var errorDescription: String? { "iCloud-Abgleich ist in dieser Version nicht eingerichtet." }
    }
}

/// Spiegelt die Paketdateien eines Ordners mit einer CloudKit-Zone (CKSyncEngine). Eigene
/// Dateien (`<ich>__<anderes>.…`) gehen hoch, Dateien an dieses Gerät kommen herunter.
final class CloudMirror: CKSyncEngineDelegate, @unchecked Sendable {
    static let zoneID = CKRecordZone.ID(zoneName: "NoKuS")
    static let recordType = "Paket"
    static let assetField = "paket"
    private static let extensions: Set<String> = ["nokus-sync", "nokus-hello"]

    private let dir: URL
    private let me: String
    private let stateURL: URL
    private let manifestURL: URL
    private let fieldsURL: URL
    private let lock = NSLock()
    /// Hochgeladene eigene Dateien: Name → „Größe|Änderungszeit“
    private var manifest: [String: String]
    /// Systemfelder (Änderungsmarke) der eigenen Datensätze, damit Änderungen nicht kollidieren
    private var fields: [String: Data]
    private var engine: CKSyncEngine!
    private var retired = false

    init(containerID: String, base: URL, dir: URL, me: String) throws {
        self.dir = dir
        self.me = me
        stateURL = base.appendingPathComponent("engine.json")
        manifestURL = base.appendingPathComponent("hochgeladen.plist")
        fieldsURL = base.appendingPathComponent("datensaetze.plist")
        manifest = (NSDictionary(contentsOf: manifestURL) as? [String: String]) ?? [:]
        fields = (NSDictionary(contentsOf: fieldsURL) as? [String: Data]) ?? [:]
        let saved = (try? Data(contentsOf: stateURL))
            .flatMap { try? JSONDecoder().decode(CKSyncEngine.State.Serialization.self, from: $0) }
        let database = CKContainer(identifier: containerID).privateCloudDatabase
        engine = CKSyncEngine(CKSyncEngine.Configuration(database: database, stateSerialization: saved, delegate: self))
        if saved == nil {
            engine.state.add(pendingDatabaseChanges: [.saveZone(CKRecordZone(zoneID: Self.zoneID))])
        }
    }

    func fetch() async throws { try await engine.fetchChanges() }

    func send() async throws { try await engine.sendChanges() }

    /// Eigene Dateien mit dem zuletzt Hochgeladenen vergleichen und Änderungen vormerken.
    func queueOwnFiles() {
        let fm = FileManager.default
        let names = (try? fm.contentsOfDirectory(atPath: dir.path)) ?? []
        var current: [String: String] = [:]
        for name in names {
            guard let p = Self.parse(name), p.from == me else { continue }
            let url = dir.appendingPathComponent(name)
            let v = try? url.resourceValues(forKeys: [.fileSizeKey, .contentModificationDateKey])
            current[name] = "\(v?.fileSize ?? 0)|\(v?.contentModificationDate?.timeIntervalSince1970 ?? 0)"
        }
        lock.lock()
        var changes: [CKSyncEngine.PendingRecordZoneChange] = []
        for (name, sig) in current where manifest[name] != sig {
            changes.append(.saveRecord(Self.recordID(name)))
        }
        for name in manifest.keys where current[name] == nil {
            changes.append(.deleteRecord(Self.recordID(name)))
        }
        manifest = current
        saveManifest()
        lock.unlock()
        if !changes.isEmpty {
            engine.state.add(pendingRecordZoneChanges: changes)
        }
    }

    // MARK: CKSyncEngineDelegate

    /// Nach dem Löschen aller Daten: keine Ereignisse mehr verarbeiten
    func retire() { lock.withLock { retired = true } }

    private var isRetired: Bool { lock.withLock { retired } }

    func handleEvent(_ event: CKSyncEngine.Event, syncEngine: CKSyncEngine) async {
        guard !isRetired else { return }
        switch event {
        case .stateUpdate(let e):
            if let data = try? JSONEncoder().encode(e.stateSerialization) {
                try? data.write(to: stateURL, options: .atomic)
            }
        case .accountChange:
            // Anderes oder kein iCloud-Konto: beim nächsten Mal alles neu hochladen
            forgetUploads()
            syncEngine.state.add(pendingDatabaseChanges: [.saveZone(CKRecordZone(zoneID: Self.zoneID))])
        case .fetchedDatabaseChanges(let e):
            if e.deletions.contains(where: { $0.zoneID == Self.zoneID }) {
                // Zone gelöscht (z. B. iCloud-Daten in den Einstellungen entfernt): neu anlegen
                forgetUploads()
                syncEngine.state.add(pendingDatabaseChanges: [.saveZone(CKRecordZone(zoneID: Self.zoneID))])
            }
        case .fetchedRecordZoneChanges(let e):
            // Ausgeschaltet: Die Engine läuft im System weiter, legt aber nichts mehr ab
            guard CloudKitSync.enabled else { return }
            for m in e.modifications { receive(m.record) }
            for d in e.deletions { removeForeign(d.recordID.recordName) }
        case .sentRecordZoneChanges(let e):
            let (retry, zoneMissing) = noteSent(e)
            if zoneMissing {
                syncEngine.state.add(pendingDatabaseChanges: [.saveZone(CKRecordZone(zoneID: Self.zoneID))])
            }
            if !retry.isEmpty { syncEngine.state.add(pendingRecordZoneChanges: retry) }
        default:
            break
        }
    }

    func nextRecordZoneChangeBatch(_ context: CKSyncEngine.SendChangesContext,
                                   syncEngine: CKSyncEngine) async -> CKSyncEngine.RecordZoneChangeBatch? {
        let pending = syncEngine.state.pendingRecordZoneChanges.filter { context.options.scope.contains($0) }
        guard !pending.isEmpty, !isRetired else { return nil }
        return await CKSyncEngine.RecordZoneChangeBatch(pendingChanges: pending) { id in
            self.record(for: id)
        }
    }

    /// Alles als nicht hochgeladen markieren (synchron, damit die Sperre nicht über ein await reicht)
    private func forgetUploads() {
        lock.withLock {
            manifest = [:]
            fields = [:]
            saveManifest()
            saveFields()
        }
    }

    /// Ergebnis des Hochladens verbuchen; gibt erneut zu sendende Datensätze zurück.
    private func noteSent(_ e: CKSyncEngine.Event.SentRecordZoneChanges)
        -> ([CKSyncEngine.PendingRecordZoneChange], Bool) {
        lock.withLock {
            for r in e.savedRecords { fields[r.recordID.recordName] = Self.systemFields(r) }
            for id in e.deletedRecordIDs { fields[id.recordName] = nil }
            var retry: [CKSyncEngine.PendingRecordZoneChange] = []
            var zoneMissing = false
            for f in e.failedRecordSaves {
                let name = f.record.recordID.recordName
                switch f.error.code {
                case .serverRecordChanged:
                    // Unsere Datei gewinnt immer (nur dieses Gerät schreibt sie): neue Marke übernehmen
                    if let server = f.error.serverRecord { fields[name] = Self.systemFields(server) }
                    retry.append(.saveRecord(f.record.recordID))
                case .unknownItem:
                    fields[name] = nil
                    retry.append(.saveRecord(f.record.recordID))
                case .zoneNotFound:
                    zoneMissing = true
                    fields[name] = nil
                    retry.append(.saveRecord(f.record.recordID))
                default:
                    break // Netz, Kontingent …: CKSyncEngine versucht es selbst erneut
                }
            }
            saveFields()
            return (retry, zoneMissing)
        }
    }

    // MARK: Dateien

    /// Datensatz für eine eigene Datei; nil, wenn sie nicht mehr da ist (dann entfällt das Hochladen).
    private func record(for id: CKRecord.ID) -> CKRecord? {
        let url = dir.appendingPathComponent(id.recordName)
        guard FileManager.default.fileExists(atPath: url.path) else { return nil }
        lock.lock()
        let cached = fields[id.recordName]
        lock.unlock()
        let record = cached.flatMap(Self.record(fromSystemFields:))
            ?? CKRecord(recordType: Self.recordType, recordID: id)
        record[Self.assetField] = CKAsset(fileURL: url)
        return record
    }

    /// Datei eines anderen Geräts an dieses Gerät ablegen.
    private func receive(_ record: CKRecord) {
        let name = record.recordID.recordName
        guard let p = Self.parse(name), p.from != me, p.to == me, let target = mirrorURL(name),
              let asset = record[Self.assetField] as? CKAsset, let src = asset.fileURL else { return }
        // Nicht mehr lesen als ein Paket groß sein darf (wie im Kern, folder.rs MAX_PACKAGE_FILE)
        let size: Int? = try? src.resourceValues(forKeys: [.fileSizeKey]).fileSize
        guard let size, size <= Self.maxFileSize, let data = try? Data(contentsOf: src) else { return }
        try? data.write(to: target, options: .atomic)
    }

    private func removeForeign(_ name: String) {
        guard let p = Self.parse(name), p.from != me, let target = mirrorURL(name) else { return }
        try? FileManager.default.removeItem(at: target)
    }

    /// Höchstgröße einer Datei aus CloudKit (64 MB, wie ein Paket über WLAN oder den Ordner)
    static let maxFileSize = 64 * 1024 * 1024

    private func saveManifest() {
        (manifest as NSDictionary).write(to: manifestURL, atomically: true)
    }

    private func saveFields() {
        (fields as NSDictionary).write(to: fieldsURL, atomically: true)
    }

    // MARK: Hilfen

    /// `<von>__<an>.<endung>` → (von, an); nur Pakete und Hallo-Nachrichten. Beide Teile müssen
    /// Gerätekennungen sein (UUID in Kleinbuchstaben, wie der Kern sie vergibt): Der Name wird
    /// als Dateiname im Spiegelordner benutzt, und „/“, „\“ oder „..“ führten aus ihm hinaus
    /// (Sicherheitsprüfung 14.12.2026, F-6dcd53d2aa).
    static func parse(_ name: String) -> (from: String, to: String)? {
        guard !name.hasPrefix("."), !name.contains("/"), !name.contains("\\"), !name.contains(".."),
              let dot = name.lastIndex(of: "."),
              extensions.contains(String(name[name.index(after: dot)...])) else { return nil }
        let stem = name[..<dot]
        guard let sep = stem.range(of: "__") else { return nil }
        let from = String(stem[..<sep.lowerBound])
        let to = String(stem[sep.upperBound...])
        guard isDeviceID(from), isDeviceID(to) else { return nil }
        return (from, to)
    }

    /// Gerätekennung: UUID in der Form, die der Kern vergibt (36 Zeichen, Kleinbuchstaben)
    static func isDeviceID(_ s: String) -> Bool {
        guard s.count == 36, let u = UUID(uuidString: s) else { return false }
        return u.uuidString.lowercased() == s
    }

    /// Ziel im Spiegelordner, nur wenn der Name gültig ist und die Datei direkt darin liegt.
    private func mirrorURL(_ name: String) -> URL? {
        guard Self.parse(name) != nil else { return nil }
        let url = dir.appendingPathComponent(name).standardizedFileURL
        guard url.deletingLastPathComponent().path == dir.standardizedFileURL.path else { return nil }
        return url
    }

    static func recordID(_ name: String) -> CKRecord.ID {
        CKRecord.ID(recordName: name, zoneID: zoneID)
    }

    static func systemFields(_ record: CKRecord) -> Data {
        let coder = NSKeyedArchiver(requiringSecureCoding: true)
        record.encodeSystemFields(with: coder)
        coder.finishEncoding()
        return coder.encodedData
    }

    static func record(fromSystemFields data: Data) -> CKRecord? {
        guard let coder = try? NSKeyedUnarchiver(forReadingFrom: data) else { return nil }
        coder.requiresSecureCoding = true
        defer { coder.finishDecoding() }
        return CKRecord(coder: coder)
    }
}
