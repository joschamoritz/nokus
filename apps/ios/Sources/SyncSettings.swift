import SwiftUI
import Network
import VisionKit
import UniformTypeIdentifiers
import CoreImage.CIFilterBuiltins

// Abgleich zwischen iPad, iPhone und PC (Sync.md): Kopplung per QR-Code (jedes Gerät mit
// jedem, Änderungen wandern auch über ein drittes Gerät weiter), Weg Cloud-Ordner oder WLAN,
// Liste „Bitte entscheiden“. Die Logik liegt im Kern; hier nur Oberfläche, Ordnerfreigabe,
// Bonjour-Suche, QR-Code und Kamera.

/// Art dieses Geräts; geht beim Koppeln als Name an das andere Gerät.
enum Device {
    /// „iPhone“ oder „iPad“ aus der Modellkennung (z. B. iPhone17,1); im Simulator aus der
    /// Umgebung. Ohne UIDevice, damit es auch außerhalb des Main-Actors geht.
    static let name: String = {
        var id = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] ?? ""
        if id.isEmpty {
            var u = utsname()
            uname(&u)
            id = withUnsafeBytes(of: &u.machine) { raw in
                String(decoding: raw.prefix { $0 != 0 }, as: UTF8.self)
            }
        }
        return id.hasPrefix("iPhone") ? "iPhone" : "iPad"
    }()
    static var isPhone: Bool { name == "iPhone" }

    /// iPad oder iPhone (sonst PC). Ältere Kopplungen tragen den Namen, den man beim Scannen
    /// eingegeben hat – das waren immer PCs.
    static func isApple(_ p: PairingRecord) -> Bool {
        p.label.hasPrefix("iPad") || p.label.hasPrefix("iPhone")
    }
}

enum SyncMode: String, CaseIterable, Identifiable {
    case off, folder, wlan
    static let key = "syncMode"
    var id: String { rawValue }
    var title: String {
        switch self {
        case .off: "Aus"
        case .folder: "Cloud-Ordner (verschlüsselt)"
        case .wlan: "WLAN"
        }
    }
    static var current: SyncMode {
        SyncMode(rawValue: UserDefaults.standard.string(forKey: key) ?? "") ?? .off
    }
}

enum SyncPaths {
    /// Stand vor dem letzten Abgleich – neben der Datenbank (geschützt, nicht im Backup)
    static func snapshot() throws -> URL {
        try StorageLocation.databaseURL().deletingLastPathComponent()
            .appendingPathComponent("vor-abgleich.db")
    }

    /// Entfernt den Stand vor dem Abgleich samt Begleitdateien. Ergebnis: Fehlerbeschreibung
    /// oder `nil`, wenn nichts mehr davon da ist.
    static func removeSnapshot() -> String? {
        guard let snap = try? snapshot() else { return "Speicherort nicht erreichbar" }
        let fm = FileManager.default
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let path = snap.path + suffix
            guard fm.fileExists(atPath: path) else { continue }
            do {
                try fm.removeItem(atPath: path)
            } catch {
                return error.localizedDescription
            }
        }
        return nil
    }
}

/// Freigegebener Abgleichordner (dauerhafte, sicherheitsbegrenzte Freigabe).
enum SyncFolder {
    private static let key = "syncFolderBookmark"
    static let cloudAcceptedKey = "syncCloudAccepted"

    static func save(_ url: URL) throws {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        UserDefaults.standard.set(try url.bookmarkData(), forKey: key)
    }

    static func clear() { UserDefaults.standard.removeObject(forKey: key) }

    static func resolve() -> URL? {
        guard let data = UserDefaults.standard.data(forKey: key) else { return nil }
        var stale = false
        guard let url = try? URL(resolvingBookmarkData: data, bookmarkDataIsStale: &stale) else { return nil }
        if stale { try? save(url) }
        return url
    }
}

/// Hallo-Nachrichten nach dem Koppeln (je Partnergerät), bis sie angekommen sind.
enum PendingHello {
    private static let key = "syncPendingHellos"
    private static let oldKey = "syncPendingHello"

    static var all: [String: Data] {
        get { (UserDefaults.standard.dictionary(forKey: key) as? [String: Data]) ?? [:] }
        set { UserDefaults.standard.set(newValue, forKey: key) }
    }

    static func set(_ hello: Data, for peer: String) {
        var a = all
        a[peer] = hello
        all = a
    }

    static func take(for peer: String) -> Data? {
        var a = all
        defer { all = a }
        return a.removeValue(forKey: peer)
    }

    /// Hallo aus älteren Versionen (nur eine Kopplung) dem einzigen PC zuordnen.
    static func migrate(pairings: [PairingRecord]) {
        guard let old = UserDefaults.standard.data(forKey: oldKey) else { return }
        UserDefaults.standard.removeObject(forKey: oldKey)
        if let pc = pairings.first(where: { !Device.isApple($0) }) { set(old, for: pc.peer) }
    }
}

// MARK: - Abläufe

extension AppModel {
    /// Gekoppelte Geräte (PC, iPad, iPhone)
    var syncPairings: [PairingRecord] {
        perform { try $0.pairings() } ?? []
    }

    func refreshPcConflicts() {
        pcConflicts = perform { try $0.syncConflicts() } ?? []
    }

    /// Automatischer Abgleich im Ordner-Modus höchstens so oft (Sekunden).
    static let autoSyncInterval: TimeInterval = 15

    /// Abgleich mit allen gekoppelten Geräten auf dem eingestellten Weg. Automatisch (beim
    /// Öffnen höchstens alle 15 Sekunden, im Takt bei Änderungen, beim Verlassen) nur im Ordner-Modus;
    /// von Hand immer. Im WLAN gleicht NoKuS nur mit dem PC ab (er wartet im Netz).
    func syncWithPc(manual: Bool = false, force: Bool = false) async {
        // Im Beispiel kein Abgleich (der Kern sperrt ihn ohnehin)
        // In der Einrichtung nur, wenn dieses Gerät die Daten eines anderen übernehmen soll
        let allowed: Bool
        switch phase {
        case .ready: allowed = true
        case .setup: allowed = joiningDevice
        default: allowed = false
        }
        guard allowed, !isDemo, let store, !pcSyncRunning else { return }
        let mode = SyncMode.current
        let cloudKit = CloudKitSync.enabled
        let pairings = syncPairings
        PendingHello.migrate(pairings: pairings)
        // Mit iCloud (CloudKit) laufen iPad und iPhone dort; der PC weiter über Ordner oder WLAN.
        // Jedes Gerätepaar nur über einen Weg.
        let applePeers = pairings.filter { Device.isApple($0) }.map(\.peer)
        let otherPeers = pairings.filter { !Device.isApple($0) }.map(\.peer)
        // Ohne Kopplung lohnt nur der Ordner oder iCloud: Dort kann die Hallo-Nachricht eines
        // Geräts liegen, das gerade den hier gezeigten QR-Code gescannt hat.
        guard mode != .off || cloudKit, !pairings.isEmpty || mode == .folder || cloudKit else {
            refreshPcConflicts()
            return
        }
        if !manual {
            guard mode == .folder || cloudKit else { return refreshPcConflicts() }
            if !force, let last = pcSyncLast, Date.now.timeIntervalSince(last) < Self.autoSyncInterval { return }
        }
        pcSyncRunning = true
        defer { pcSyncRunning = false }
        do {
            let snap = try SyncPaths.snapshot().path
            var result = SyncResult(receivedRows: 0, receivedDeletes: 0, conflicts: 0, notices: 0,
                                    written: 0, removed: 0, snapshot: false, paired: nil,
                                    pendingDownloads: [], errors: [], separateSetup: false)
            switch mode {
            case .folder:
                guard let dir = SyncFolder.resolve() else {
                    if cloudKit { break }
                    pcSyncInfo = "Bitte zuerst den Abgleichordner wählen."
                    return
                }
                let scoped = dir.startAccessingSecurityScopedResource()
                defer { if scoped { dir.stopAccessingSecurityScopedResource() } }
                for p in pairings where !cloudKit || !applePeers.contains(p.peer) {
                    // Hallo behalten, bis der Prüfcode hier bestätigt ist: Erst dann steht fest,
                    // dass das andere Gerät es bekommen hat (es zeigte denselben Code). Erneut
                    // schreiben schadet nicht (L3, Gegenprüfung 14.12.2026).
                    guard let hello = PendingHello.all[p.peer] else { continue }
                    if p.confirmed {
                        _ = PendingHello.take(for: p.peer)
                    } else {
                        try writeSyncHello(dir: dir.path, hello: hello)
                    }
                }
                let only: [String]? = cloudKit ? otherPeers : nil
                let r = try await Task.detached {
                    try store.syncFolderOnly(dir: dir.path, snapshot: snap, only: only)
                }.value
                Self.add(r, to: &result)
                for path in r.pendingDownloads {
                    try? FileManager.default.startDownloadingUbiquitousItem(at: URL(fileURLWithPath: path))
                }
                result.pendingDownloads += r.pendingDownloads
            case .wlan:
                let pcs = pairings.filter { !Device.isApple($0) }
                if pcs.isEmpty && !cloudKit {
                    pcSyncInfo = "Im WLAN gleicht NoKuS nur mit dem PC ab. iPad und iPhone untereinander: Cloud-Ordner oder iCloud wählen."
                    return
                }
                for pc in pcs {
                    let peer = pc.peer
                    do {
                        let (host, port) = try await PcFinder.find(peer: peer)
                        // Hallo nur, solange der Prüfcode hier unbestätigt ist, und bis dahin
                        // behalten: Ein Gerät, das sich als PC ausgibt, könnte es sonst schlucken
                        // (L3, Gegenprüfung 14.12.2026). Erneut schicken schadet nicht.
                        if pc.confirmed { _ = PendingHello.take(for: peer) }
                        let hello = pc.confirmed ? nil : PendingHello.all[peer]
                        let r = try await Task.detached {
                            try store.syncWlan(host: host, port: port, peer: peer, hello: hello, snapshot: snap)
                        }.value
                        Self.add(r, to: &result)
                    } catch NokusError.SeparateSetup(let message) {
                        result.separateSetup = true
                        result.errors.append(pcs.count > 1 ? "\(pc.label): \(message)" : message)
                    } catch {
                        result.errors.append(pcs.count > 1 ? "\(pc.label): \(error.localizedDescription)" : error.localizedDescription)
                    }
                }
            case .off:
                break
            }
            if cloudKit {
                do {
                    // Sicherung nur einmal je Abgleich: vor dem ersten Zusammenführen
                    let taken = result.snapshot
                    let r = try await CloudKitSync.sync(store: store, peers: applePeers,
                                                        snapshot: taken ? nil : snap)
                    // Hat ein früherer Weg dieses Durchgangs die Sicherung angelegt, weiß der
                    // Kern hier nichts von ihr und kann sie nach Löschungen nicht verwerfen. Sie
                    // enthielte über iCloud gelöschte Personen weiter, „zurückholen“ brächte sie
                    // wieder: Bei jeder übernommenen Löschung verwerfen (lieber ein Rückweg
                    // weniger als Daten, die gelöscht sein müssen; Sicherheitsprüfung
                    // 14.12.2026, X-49d0c8f8f2).
                    if taken && r.receivedDeletes > 0 {
                        if let problem = SyncPaths.removeSnapshot() {
                            result.errors.append("Stand vor dem Abgleich ließ sich nicht entfernen: \(problem)")
                        } else {
                            result.snapshot = false
                        }
                    }
                    Self.add(r, to: &result)
                } catch {
                    result.errors.append("iCloud: \(error.localizedDescription)")
                }
            }
            // Stand nach dem Abgleich merken: Der Takt gleicht erst wieder ab, wenn er sich ändert
            syncSeenStamp = currentSyncStamp(store)
            pcSyncLast = .now
            pcSyncInfo = Self.describe(result)
            versionStop = result.errors.first { $0.contains("Abgleich angehalten") }
            separateSetup = result.separateSetup
                ? result.errors.first { $0.contains("getrennt eingerichtet") } ?? ""
                : nil
            // Nur neu laden, wenn etwas angekommen ist – sonst stört der Takt beim Eintragen nicht
            if result.receivedRows + result.receivedDeletes > 0 || result.paired != nil {
                reload()
                recheckWebUntis()
                syncGeneration += 1
            }
            refreshPcConflicts()
        } catch {
            pcSyncInfo = error.localizedDescription
        }
    }

    private static func add(_ r: SyncResult, to out: inout SyncResult) {
        out.receivedRows += r.receivedRows
        out.receivedDeletes += r.receivedDeletes
        out.conflicts += r.conflicts
        out.notices += r.notices
        out.snapshot = out.snapshot || r.snapshot
        out.paired = out.paired ?? r.paired
        out.errors += r.errors
        out.separateSetup = out.separateSetup || r.separateSetup
    }

    private static func describe(_ r: SyncResult) -> String {
        var parts: [String] = []
        let n = r.receivedRows + r.receivedDeletes
        parts.append(n == 0 ? "Nichts Neues" : "\(n) Änderungen übernommen")
        if let p = r.paired { parts.append("gekoppelt mit \(p.label) – Prüfcode vergleichen und bestätigen") }
        if r.conflicts > 0 { parts.append("\(r.conflicts) bitte entscheiden") }
        if r.notices > 0 { parts.append("\(r.notices) Hinweise") }
        if !r.pendingDownloads.isEmpty { parts.append("iCloud lädt noch") }
        parts.append(contentsOf: r.errors)
        return parts.joined(separator: " · ")
    }

    // MARK: Takt

    /// Nachsehen, ob sich etwas geändert hat (billig, ohne Entschlüsseln)
    static let autoCheckInterval: TimeInterval = 5
    /// Spätestens so oft trotzdem abgleichen
    static let autoSyncMax: TimeInterval = 60

    /// Solange die App vorn ist (nur Ordner-Modus): alle 5 Sekunden nachsehen und abgleichen,
    /// sobald ein anderes Gerät etwas in den Ordner gelegt hat oder hier gespeichert wurde.
    /// Eigene Änderungen werden entprellt: erst, wenn 5 Sekunden lang nichts dazukam.
    func startAutoSync() {
        autoSyncTask?.cancel()
        autoSyncTask = Task { [weak self] in
            var previous: SyncStampRecord?
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(Self.autoCheckInterval))
                guard !Task.isCancelled, let model = self else { return }
                previous = await model.autoSyncTick(previous: previous)
            }
        }
    }

    /// Ein Schritt des Takts; gibt den gesehenen Stand zurück.
    private func autoSyncTick(previous: SyncStampRecord?) async -> SyncStampRecord? {
        guard Self.autoSyncOn, case .ready = phase, !isDemo, !pcSyncRunning, let store else { return nil }
        let stamp = currentSyncStamp(store)
        let since = syncLastTry.map { Date.now.timeIntervalSince($0) } ?? .infinity
        var due = since >= Self.autoSyncMax
        if let stamp, let seen = syncSeenStamp {
            if stamp.folder != seen.folder { due = true }
            // eigene Änderung, die seit dem letzten Nachsehen ruht
            if stamp.local != seen.local, stamp.local == previous?.local { due = true }
        } else {
            // noch kein erfolgreicher Abgleich: nicht öfter als beim Öffnen versuchen
            due = since >= Self.autoSyncInterval
        }
        guard due else { return stamp }
        syncLastTry = .now
        await syncWithPc(force: true)
        return syncSeenStamp ?? stamp
    }

    /// Automatischer Abgleich möglich: Cloud-Ordner gewählt oder iCloud (CloudKit) an
    static var autoSyncOn: Bool {
        (SyncMode.current == .folder && SyncFolder.resolve() != nil) || CloudKitSync.enabled
    }

    /// Stand von Datenbank, Cloud-Ordner und CloudKit-Spiegel (Ordnerzugriff nur kurz freigeben)
    private func currentSyncStamp(_ store: NokusStore) -> SyncStampRecord? {
        var dirs: [String] = []
        if SyncMode.current == .folder, let dir = SyncFolder.resolve() {
            let scoped = dir.startAccessingSecurityScopedResource()
            defer { if scoped { dir.stopAccessingSecurityScopedResource() } }
            guard let s = try? store.syncStamp(dir: dir.path) else { return nil }
            dirs.append(s.folder)
        }
        if CloudKitSync.enabled, let dir = try? CloudKitSync.mirrorDir(),
           let s = try? store.syncStamp(dir: dir.path) {
            dirs.append(s.folder)
        }
        guard let local = try? store.syncStamp(dir: nil) else { return nil }
        return SyncStampRecord(local: local.local, folder: dirs.joined(separator: "|"))
    }

    func stopAutoSync() {
        autoSyncTask?.cancel()
        autoSyncTask = nil
    }

    /// Beim Verlassen der App: eigene Änderungen noch in den Ordner legen, damit die anderen
    /// Geräte sie bekommen (iOS gibt dafür einige Sekunden).
    func syncBeforeBackground() {
        guard Self.autoSyncOn, case .ready = phase, !isDemo else { return }
        let box = BackgroundTaskBox()
        box.id = UIApplication.shared.beginBackgroundTask(withName: "NoKuS-Abgleich") {
            // iOS ruft das auf dem Hauptthread auf
            MainActor.assumeIsolated { box.end() }
        }
        Task {
            await syncWithPc(force: true)
            box.end()
        }
    }
}

/// Kennung der Hintergrundzeit; genau einmal beenden.
@MainActor
private final class BackgroundTaskBox {
    var id: UIBackgroundTaskIdentifier = .invalid

    func end() {
        guard id != .invalid else { return }
        UIApplication.shared.endBackgroundTask(id)
        id = .invalid
    }
}

// MARK: - PC im WLAN finden (Bonjour)

enum PcFinder {
    struct NotFound: LocalizedError {
        var errorDescription: String? {
            "Der PC ist im WLAN nicht zu finden. Läuft dort „Mit iPad/iPhone abgleichen“, und sind beide im selben Netz? Schul-WLANs trennen Geräte oft voneinander – dann nimm den Cloud-Ordner."
        }
    }

    /// Einmal fortsetzen, auch wenn mehrere Rückmeldungen kommen.
    private final class Once<T>: @unchecked Sendable {
        private var cont: CheckedContinuation<T, Error>?
        private let lock = NSLock()
        init(_ c: CheckedContinuation<T, Error>) { cont = c }
        func resume(_ r: Result<T, Error>) {
            lock.lock(); let c = cont; cont = nil; lock.unlock()
            c?.resume(with: r)
        }
    }

    static func find(peer: String, timeout: TimeInterval = 6) async throws -> (String, UInt16) {
        let endpoint = try await browse(peer: peer, timeout: timeout)
        return try await resolve(endpoint, timeout: timeout)
    }

    private static func browse(peer: String, timeout: TimeInterval) async throws -> NWEndpoint {
        try await withCheckedThrowingContinuation { c in
            let once = Once(c)
            let browser = NWBrowser(for: .bonjourWithTXTRecord(type: syncServiceType(), domain: nil),
                                    using: .tcp)
            browser.browseResultsChangedHandler = { results, _ in
                // Der PC trägt seine Gerätekennung im TXT-Eintrag „id“
                let match = results.first { r in
                    if case .bonjour(let txt) = r.metadata { return txt["id"] == peer }
                    return false
                }
                if let match {
                    browser.cancel()
                    once.resume(.success(match.endpoint))
                }
            }
            browser.stateUpdateHandler = { state in
                if case .failed(let e) = state { browser.cancel(); once.resume(.failure(e)) }
            }
            browser.start(queue: .global())
            DispatchQueue.global().asyncAfter(deadline: .now() + timeout) {
                browser.cancel()
                once.resume(.failure(NotFound()))
            }
        }
    }

    private static func resolve(_ endpoint: NWEndpoint, timeout: TimeInterval) async throws -> (String, UInt16) {
        try await withCheckedThrowingContinuation { c in
            let once = Once(c)
            let params = NWParameters.tcp
            if let ip = params.defaultProtocolStack.internetProtocol as? NWProtocolIP.Options {
                ip.version = .v4
            }
            let conn = NWConnection(to: endpoint, using: params)
            conn.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    if let ep = conn.currentPath?.remoteEndpoint, case let .hostPort(host, port) = ep {
                        once.resume(.success((hostString(host), port.rawValue)))
                    } else {
                        once.resume(.failure(NotFound()))
                    }
                    conn.cancel()
                case .failed(let e):
                    conn.cancel()
                    once.resume(.failure(e))
                default:
                    break
                }
            }
            conn.start(queue: .global())
            DispatchQueue.global().asyncAfter(deadline: .now() + timeout) {
                conn.cancel()
                once.resume(.failure(NotFound()))
            }
        }
    }

    private static func hostString(_ host: NWEndpoint.Host) -> String {
        switch host {
        case .ipv4(let a):
            return String(a.debugDescription.split(separator: "%").first ?? "")
        case .ipv6(let a):
            return a.debugDescription
        case .name(let n, _):
            return n
        @unknown default:
            return "\(host)"
        }
    }
}

// MARK: - Einstellungen

struct SyncSettingsView: View {
    @Bindable var model: AppModel
    @AppStorage(SyncMode.key) private var modeRaw = SyncMode.off.rawValue
    @AppStorage(SyncFolder.cloudAcceptedKey) private var cloudAccepted = false
    @State private var pairings: [PairingRecord] = []
    @State private var pairingSheet = false
    @State private var showCodeSheet = false
    @State private var cloudSheet = false
    @State private var pickingFolder = false
    @State private var folderName = SyncFolder.resolve()?.lastPathComponent
    @State private var unpairing: PairingRecord?
    @State private var confirmRestore = false
    @State private var confirmJoin = false
    @AppStorage(CloudKitSync.enabledKey) private var cloudKitRaw = false
    /// iCloud-Schalter wartet auf die Bestätigung des Cloud-Hinweises
    @State private var cloudKitAfterHint = false
    /// Warum iCloud nicht eingeschaltet wurde (kein Konto, eingeschränkt)
    @State private var cloudKitProblem: String?

    private var mode: SyncMode { SyncMode(rawValue: modeRaw) ?? .off }
    private var cloudKitOn: Bool { CloudKitSync.available && cloudKitRaw }

    private func setCloudKit(_ on: Bool) {
        guard on else {
            cloudKitRaw = false
            cloudKitProblem = nil
            // Ausgeschaltet: Spiegel stilllegen und die Pakete aus iCloud entfernen (D2, 20.12.2026).
            // Beim Wiedereinschalten lädt NoKuS alles neu hoch.
            CloudKitSync.reset()
            Task {
                cloudKitProblem = await CloudKitSync.removeFromCloud()
            }
            return
        }
        Task {
            // Ohne iCloud-Konto bliebe der Schalter an, ohne dass je etwas ankommt
            if let problem = await CloudKitSync.accountProblem() {
                cloudKitProblem = problem
                return
            }
            cloudKitProblem = nil
            cloudKitRaw = true
            // Push von CloudKit: Änderungen der anderen Geräte kommen ohne Warten
            UIApplication.shared.registerForRemoteNotifications()
            model.startAutoSync()
            await model.syncWithPc(manual: true)
            pairings = model.syncPairings
        }
    }

    var body: some View {
        Form {
            if model.separateSetup != nil {
                SeparateSetupSection(model: model)
            }
            // Überblick: welcher Weg wofür ist
            Section {
                SyncRouteRow(icon: "ipad.and.iphone", title: "iPad und iPhone",
                             detail: CloudKitSync.available ? "über iCloud, fast sofort" : "über den Cloud-Ordner",
                             on: cloudKitOn || (!CloudKitSync.available && mode == .folder))
                SyncRouteRow(icon: "desktopcomputer", title: "PC",
                             detail: mode == .off ? "noch kein Weg gewählt" : (mode == .wlan ? "im WLAN" : "über den Cloud-Ordner"),
                             on: mode != .off)
                SyncRouteRow(icon: "qrcode", title: "Koppeln",
                             detail: pairings.isEmpty ? "noch kein Gerät gekoppelt" : "\(pairings.count) \(pairings.count == 1 ? "Gerät" : "Geräte") gekoppelt",
                             on: !pairings.isEmpty)
            } header: {
                Text("So hängt es zusammen")
            } footer: {
                Text("Jedes Gerät einmal per QR-Code koppeln, dann den Weg wählen. Alles ist Ende-zu-Ende verschlüsselt; Änderungen wandern auch über ein drittes Gerät weiter.")
            }

            Section {
                ForEach(pairings, id: \.peer) { p in
                    VStack(alignment: .leading, spacing: 2) {
                        HStack {
                            Label(p.label, systemImage: Device.isApple(p)
                                  ? (p.label.hasPrefix("iPhone") ? "iphone" : "ipad") : "desktopcomputer")
                            Spacer()
                            Text("Prüfcode \(p.checkCode)").font(.subheadline.monospacedDigit())
                                .foregroundStyle(.secondary)
                                // Ziffern einzeln vorlesen, nicht als eine große Zahl
                                .accessibilityLabel(Text("Prüfcode ") + Text(p.checkCode).speechSpellsOutCharacters())
                        }
                        if p.confirmed {
                            Text(Self.lastSyncText(p.lastSync)).font(.caption).foregroundStyle(.secondary)
                        } else {
                            Text("Prüfcode noch nicht bestätigt – es wird nicht abgeglichen. Steht auf dem anderen Gerät derselbe Prüfcode, bestätige ihn hier und dort.")
                                .font(.caption).foregroundStyle(.secondary)
                            Button("Prüfcode stimmt überein") {
                                // Angezeigten Prüfcode mitschicken: Hat sich der Schlüssel
                                // inzwischen geändert, bestätigt der Kern nicht (F3)
                                if model.perform({ try $0.confirmPairing(peer: p.peer, checkCode: p.checkCode) }) != nil {
                                    // Der andere zeigte denselben Code, hat das Hallo also bekommen
                                    _ = PendingHello.take(for: p.peer)
                                }
                                pairings = model.syncPairings
                                if AppModel.autoSyncOn {
                                    Task { await model.syncWithPc(manual: true); pairings = model.syncPairings }
                                }
                            }
                            .font(.subheadline)
                            .buttonStyle(.borderless)
                        }
                        if Self.stale(p.lastSync) {
                            Text("Seit über zwei Monaten kein Abgleich. Ist das Gerät nicht mehr in Gebrauch, hebe die Kopplung auf (nach links wischen) – sonst bewahrt NoKuS Löschmarken für dieses Gerät auf.")
                                .font(.caption).foregroundStyle(Theme.neg)
                        }
                    }
                    .swipeActions {
                        Button("Aufheben", role: .destructive) { unpairing = p }
                    }
                    .contextMenu {
                        Button("Kopplung aufheben …", role: .destructive) { unpairing = p }
                    }
                }
                Button(pairings.isEmpty ? "QR-Code scannen …" : "Weiteres Gerät: QR-Code scannen …") { pairingSheet = true }
                    .bold(pairings.isEmpty)
                Button("QR-Code für ein anderes Gerät zeigen …") { showCodeSheet = true }
            } header: {
                Text("1 · Geräte koppeln")
            } footer: {
                Text("PC: dort „Mit iPad oder iPhone koppeln“ wählen und den QR-Code hier scannen. \(Device.isPhone ? "iPad" : "iPhone"): hier den QR-Code zeigen und dort scannen. Beide Geräte zeigen danach denselben Prüfcode; bestätige ihn auf beiden, erst dann wird abgeglichen.")
            }

            if CloudKitSync.available {
                Section {
                    Toggle("iCloud zwischen iPad und iPhone", isOn: Binding(
                        get: { cloudKitOn },
                        set: { on in
                            if on && !cloudAccepted {
                                cloudSheet = true
                                cloudKitAfterHint = true
                            } else {
                                setCloudKit(on)
                            }
                        }))
                } header: {
                    Text("2 · iPad und iPhone")
                } footer: {
                    VStack(alignment: .leading, spacing: 4) {
                        if let cloudKitProblem {
                            Text(cloudKitProblem).foregroundStyle(Theme.neg)
                        }
                        Text("Über deine private iCloud, fast sofort nach jeder Änderung. Dort liegen nur Ende-zu-Ende-verschlüsselte Pakete; Apple kann sie nicht lesen. Auf beiden Geräten einschalten.")
                    }
                }
            }

            Section {
                Picker("Weg zum PC", selection: Binding(
                    get: { mode },
                    set: { new in
                        if new == .folder && !cloudAccepted { cloudSheet = true } else { modeRaw = new.rawValue }
                    })) {
                    ForEach(SyncMode.allCases) { Text($0.title).tag($0) }
                }
                if mode == .folder {
                    if let folderName {
                        LabeledContent("Ordner", value: folderName)
                    }
                    Button(folderName == nil ? "Ordner wählen …" : "Anderen Ordner wählen …") { pickingFolder = true }
                }
            } header: {
                Text(CloudKitSync.available ? "3 · PC" : "2 · PC und andere Geräte")
            } footer: {
                switch mode {
                case .off: Text("Ohne Weg gleicht dieses \(Device.name) nicht mit dem PC ab.")
                case .folder: Text("Wähle auf allen Geräten denselben Ordner, z. B. iCloud Drive/NoKuS oder OneDrive. Dort liegen nur verschlüsselte Dateien. NoKuS gleicht beim Öffnen und Verlassen ab und, solange es offen ist, wenige Sekunden nach jeder Änderung.")
                case .wlan: Text("Am PC „Mit iPad/iPhone abgleichen“ starten, dann hier „Jetzt abgleichen“. Beide Geräte müssen im selben Netz sein; Schul-WLANs trennen Geräte oft voneinander. Kein öffentliches WLAN.")
                }
            }

            if !pairings.isEmpty, mode != .off || cloudKitOn {
                Section {
                    Button {
                        Task { await model.syncWithPc(manual: true); pairings = model.syncPairings }
                    } label: {
                        if model.pcSyncRunning {
                            HStack { ProgressView(); Text("Gleiche ab …") }
                        } else {
                            Text("Jetzt abgleichen").bold()
                        }
                    }
                    .disabled(model.pcSyncRunning || (mode == .folder && folderName == nil && !cloudKitOn))
                    if let info = model.pcSyncInfo {
                        Text(info).font(.subheadline).foregroundStyle(.secondary)
                    }
                    if let t = model.pcSyncLast {
                        LabeledContent("Zuletzt", value: t.formatted(.dateTime.hour().minute()))
                    }
                }
            }

            Section {
                NavigationLink {
                    SyncConflictsView(model: model)
                } label: {
                    LabeledContent("Bitte entscheiden und Hinweise", value: "\(model.pcConflicts.count)")
                }
                Button("Stand vor dem letzten Abgleich zurückholen …", role: .destructive) { confirmRestore = true }
                // Wie am PC jederzeit, nicht erst, wenn dieses Gerät „Getrennt eingerichtet“ bemerkt
                // hat: Welches Gerät seine Daten behält, entscheidet die Lehrkraft.
                if model.separateSetup == nil {
                    Button("Daten vom anderen Gerät übernehmen …", role: .destructive) { confirmJoin = true }
                }
            } header: {
                Text("Wenn etwas nicht passt")
            } footer: {
                Text("Vor jedem Zusammenführen legt NoKuS eine Kopie des eigenen Stands an. Zurückholen ersetzt alles auf diesem \(Device.name) durch diese Kopie und schaltet den Abgleich aus. „Daten vom anderen Gerät übernehmen“ leert dieses \(Device.name); danach koppelst du es neu, und das andere Gerät schickt alles. Nötig, wenn beide Geräte getrennt eingerichtet wurden.")
            }
        }
        .alert("Alles auf diesem \(Device.name) löschen?", isPresented: $confirmJoin) {
            Button("Löschen und neu koppeln", role: .destructive) { model.joinOtherDevice() }
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text("Was nur auf diesem \(Device.name) steht, geht verloren. Leg vorher bei Bedarf eine Sicherung an (Einstellungen › Sicherung erstellen). Danach koppelst du dieses \(Device.name) neu mit dem anderen Gerät.")
        }
        .navigationTitle("Abgleich")
        .onAppear {
            pairings = model.syncPairings
            model.refreshPcConflicts()
        }
        .onChange(of: model.syncGeneration) { pairings = model.syncPairings }
        .sheet(isPresented: $pairingSheet, onDismiss: { pairings = model.syncPairings }) {
            PairingSheet(model: model)
        }
        .sheet(isPresented: $showCodeSheet, onDismiss: { pairings = model.syncPairings }) {
            ShowPairingCodeSheet(model: model)
        }
        .sheet(isPresented: $cloudSheet, onDismiss: { cloudKitAfterHint = false }) {
            CloudHintSheet(title: cloudKitAfterHint ? "iCloud" : "Cloud-Ordner") {
                cloudAccepted = true
                if cloudKitAfterHint {
                    setCloudKit(true)
                } else {
                    modeRaw = SyncMode.folder.rawValue
                }
            }
        }
        .fileImporter(isPresented: $pickingFolder, allowedContentTypes: [.folder]) { result in
            if case .success(let url) = result {
                do {
                    try SyncFolder.save(url)
                    folderName = url.lastPathComponent
                } catch {
                    model.message = error.localizedDescription
                }
            }
        }
        .confirmationDialog("Kopplung mit \(unpairing?.label ?? "") aufheben?",
                            isPresented: Binding(get: { unpairing != nil }, set: { if !$0 { unpairing = nil } }),
                            titleVisibility: .visible) {
            Button("Aufheben", role: .destructive) {
                if let p = unpairing {
                    model.perform { try $0.unpair(peer: p.peer) }
                    _ = PendingHello.take(for: p.peer)
                }
                unpairing = nil
                pairings = model.syncPairings
            }
        } message: {
            Text("Danach gleicht dieses \(Device.name) nicht mehr direkt mit diesem Gerät ab. Die Daten auf allen Geräten bleiben.")
        }
        .confirmationDialog("Stand vor dem letzten Abgleich zurückholen?", isPresented: $confirmRestore, titleVisibility: .visible) {
            Button("Zurückholen", role: .destructive) { _ = model.restorePcSyncSnapshot() }
        } message: {
            Text("Alles, was seit dem letzten Abgleich auf diesem \(Device.name) geändert wurde, geht verloren.")
        }
    }

    /// „vor 5 Min. abgeglichen“; RFC-3339-Zeit aus dem Kern.
    /// Gekoppeltes Gerät seit über 60 Tagen still: vermutlich nicht mehr in Gebrauch
    static func stale(_ iso: String?) -> Bool {
        guard let iso, let date = ISO8601DateFormatter().date(from: iso) else { return false }
        return Date.now.timeIntervalSince(date) > 60 * 86400
    }

    static func lastSyncText(_ iso: String?) -> String {
        guard let iso else { return "noch nicht abgeglichen" }
        guard let date = ISO8601DateFormatter().date(from: iso) else { return "abgeglichen" }
        if Date.now.timeIntervalSince(date) < 60 { return "gerade abgeglichen" }
        return "\(date.formatted(.relative(presentation: .named))) abgeglichen"
    }
}

/// Eine Zeile im Überblick „So hängt es zusammen“.
private struct SyncRouteRow: View {
    let icon: String
    let title: String
    let detail: String
    let on: Bool

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: icon)
                .frame(width: 28)
                .foregroundStyle(Theme.accent)
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(.subheadline.weight(.semibold))
                Text(detail).font(.subheadline).foregroundStyle(Theme.text2)
            }
            Spacer()
            Image(systemName: on ? "checkmark.circle.fill" : "circle")
                .foregroundStyle(on ? Theme.pos : Theme.text3)
                .accessibilityLabel(Text(on ? "eingerichtet" : "nicht eingerichtet"))
        }
        .accessibilityElement(children: .combine)
    }
}

/// Hinweis zum Cloud-Ordner (Sync.md, Abschnitt 3); muss bestätigt werden.
private struct CloudHintSheet: View {
    var title = "Cloud-Ordner"
    let accept: () -> Void
    @State private var consent = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text("Die Handreichung des Landes NRW untersagt Kopien schulischer Daten in Cloud-Diensten wie iCloud oder OneDrive. NoKuS legt dort nur Ende-zu-Ende-verschlüsselte Pakete ab; der Anbieter kann sie nicht lesen.")
                    // Datenschutzprüfung 20.12.2026, D4: Anbieter, Verbindungsdaten, Drittland
                    Text(title == "iCloud"
                         ? "Anbieter ist Apple. Apple erhält die Verbindungs- und Kontodaten (Apple-ID, Zeitpunkt und Größe der Pakete); Speicherorte können außerhalb der EU liegen. Schaltest du iCloud wieder aus, entfernt NoKuS die Pakete aus iCloud."
                         : "Der Anbieter des Ordners erhält die Verbindungs- und Kontodaten (z. B. Zeitpunkt und Größe der Dateien); seine Speicherorte können außerhalb der EU liegen.")
                    Text("Ob das an deiner Schule zulässig ist, entscheidet die Schulleitung mit der behördlichen Datenschutzbeauftragten bzw. dem behördlichen Datenschutzbeauftragten. Hole die Zustimmung vorher ein und nenne den Dienst in deiner Genehmigung nach § 2 Abs. 2 VO-DV I.")
                    Text("Ohne Zustimmung nutze den Abgleich im WLAN.").bold()
                }
                Section {
                    Toggle("Die Zustimmung liegt vor", isOn: $consent)
                }
            }
            .navigationTitle(title)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Einschalten") { accept(); dismiss() }.disabled(!consent)
                }
            }
        }
    }
}

/// Prüfcode bestätigen: Erst wenn er auf beiden Geräten gleich ist und auf beiden bestätigt
/// wurde, gehen Daten hin und her (Sicherheitsprüfung 14.12.2026). Wer den QR-Code nur
/// abfotografiert, hat einen anderen Prüfcode.
private struct CheckCodeConfirmSection: View {
    let model: AppModel
    @Binding var pairing: PairingRecord?

    var body: some View {
        if let p = pairing {
            Section {
                if p.confirmed {
                    Label("Prüfcode bestätigt", systemImage: "checkmark")
                } else {
                    Button("Prüfcode stimmt überein") {
                        if let fresh = model.perform({ try $0.confirmPairing(peer: p.peer, checkCode: p.checkCode) }) {
                            _ = PendingHello.take(for: p.peer)
                            pairing = fresh
                            if AppModel.autoSyncOn {
                                Task { await model.syncWithPc(manual: true) }
                            }
                        } else if let now = model.syncPairings.first(where: { $0.peer == p.peer }) {
                            // Prüfcode hat sich geändert: den jetzigen zeigen
                            pairing = now
                        }
                    }
                    .bold()
                }
            } footer: {
                Text(p.confirmed
                     ? "Bestätige den Prüfcode auch auf dem anderen Gerät, dann gleichen beide ab."
                     : "Erst wenn du den Prüfcode auf beiden Geräten bestätigst, gehen Daten hin und her.")
            }
        }
    }
}

/// Koppeln: QR-Code am PC oder an einem anderen iPad/iPhone scannen (oder Code einfügen),
/// danach Prüfcode zeigen. Neue QR-Codes enthalten den Namen des Geräts; den Namen hier
/// braucht es nur für ältere Codes.
private struct PairingSheet: View {
    let model: AppModel
    @State private var label = "PC"
    @State private var manual = ""
    @State private var done: PairingRecord?
    @State private var error: String?
    @Environment(\.dismiss) private var dismiss

    private var canScan: Bool { DataScannerViewController.isSupported && DataScannerViewController.isAvailable }

    var body: some View {
        NavigationStack {
            Form {
                if let done {
                    // Moment nach dem Koppeln: dieselbe Marke wie am anderen Gerät, ohne Bewegung
                    PairedMark()
                    Section {
                        LabeledContent("Gekoppelt mit", value: done.label)
                        LabeledContent("Prüfcode") { Text(done.checkCode).speechSpellsOutCharacters() }
                            .font(.title2.monospacedDigit())
                    } footer: {
                        Text("Auf dem anderen Gerät muss derselbe Prüfcode stehen. Wenn nicht: Kopplung aufheben und neu koppeln. Das andere Gerät zeigt den Prüfcode, sobald zum ersten Mal abgeglichen wurde.")
                    }
                    CheckCodeConfirmSection(model: model, pairing: $done)
                } else {
                    if canScan {
                        Section("QR-Code am PC oder am anderen Gerät scannen") {
                            QRScannerView { code in accept(code) }
                                .accessibilityLabel("Kamera zum Scannen des QR-Codes")
                                .frame(height: 320)
                                .listRowInsets(EdgeInsets())
                        }
                    }
                    Section {
                        TextField("NOKUS-PAIR:…", text: $manual, axis: .vertical)
                            .textInputAutocapitalization(.characters)
                            .autocorrectionDisabled()
                        Button("Übernehmen") { accept(manual) }.disabled(manual.isEmpty)
                    } header: {
                        Text(canScan ? "Oder Code einfügen" : "Code einfügen")
                    }
                    if let error {
                        Section { Text(error).foregroundStyle(Theme.neg) }
                    }
                }
            }
            .navigationTitle("Gerät koppeln")
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(done == nil ? "Abbrechen" : "Fertig") { dismiss() }
                }
            }
        }
    }

    private func accept(_ code: String) {
        guard done == nil, let store = model.store else { return }
        do {
            let r = try store.acceptPairing(qr: code.trimmingCharacters(in: .whitespacesAndNewlines),
                                            label: label.isEmpty ? "PC" : label)
            PendingHello.set(r.hello, for: r.pairing.peer)
            done = r.pairing
            error = nil
            // Im Ordner-Modus gleich abgleichen: Das Hallo landet im Ordner, das andere Gerät
            // schließt die Kopplung beim nächsten Abgleich ab.
            if AppModel.autoSyncOn {
                Task { await model.syncWithPc(manual: true) }
            }
        } catch {
            self.error = error.localizedDescription
        }
    }
}

/// QR-Code dieses Geräts zeigen, damit ein anderes iPad/iPhone (oder ein PC mit älterer
/// Version) ihn scannt. Die Antwort kommt über den Cloud-Ordner; NoKuS schaut alle 3 Sekunden.
private struct ShowPairingCodeSheet: View {
    let model: AppModel
    @State private var code: String?
    @State private var image: UIImage?
    @State private var done: PairingRecord?
    @State private var error: String?
    @State private var before: Set<String> = []
    @State private var poll: Task<Void, Never>?
    @Environment(\.dismiss) private var dismiss

    /// Die Antwort des anderen Geräts kommt über den Cloud-Ordner oder iCloud
    private var folderReady: Bool { AppModel.autoSyncOn }

    var body: some View {
        NavigationStack {
            Form {
                if let done {
                    // Moment nach dem Koppeln: dieselbe Marke wie am anderen Gerät, ohne Bewegung
                    PairedMark()
                    Section {
                        LabeledContent("Gekoppelt mit", value: done.label)
                        LabeledContent("Prüfcode") { Text(done.checkCode).speechSpellsOutCharacters() }
                            .font(.title2.monospacedDigit())
                    } footer: {
                        Text("Auf dem anderen Gerät muss derselbe Prüfcode stehen. Wenn nicht: Kopplung aufheben und neu koppeln.")
                    }
                    CheckCodeConfirmSection(model: model, pairing: $done)
                } else if !folderReady {
                    Section {
                        Text("Zum Koppeln mit einem anderen iPad oder iPhone schalte zuerst auf beiden Geräten „iCloud zwischen iPad und iPhone“ ein oder wähle den Weg „Cloud-Ordner“ mit demselben Ordner. Mit dem PC koppelst du, indem du hier den QR-Code des PCs scannst.")
                    }
                } else {
                    Section {
                        if let image {
                            Image(uiImage: image)
                                .interpolation(.none)
                                .resizable()
                                .scaledToFit()
                                .frame(maxWidth: 280)
                                .frame(maxWidth: .infinity)
                                .accessibilityLabel("QR-Code zum Koppeln")
                        } else {
                            ProgressView()
                        }
                        HStack {
                            ProgressView()
                            Text("Warte auf das andere Gerät …").foregroundStyle(.secondary)
                        }
                    } header: {
                        Text("Am anderen Gerät scannen")
                    } footer: {
                        Text("Dort: Einstellungen → Abgleich → QR-Code scannen. Der Code gilt 15 Minuten. Beide Geräte brauchen iCloud oder denselben Cloud-Ordner.")
                    }
                    if let code {
                        Section("Code als Text") {
                            Text(code).font(.caption.monospaced()).textSelection(.enabled)
                        }
                    }
                }
                if let error {
                    Section { Text(error).foregroundStyle(Theme.neg) }
                }
            }
            .navigationTitle("QR-Code zeigen")
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(done == nil ? "Abbrechen" : "Fertig") { dismiss() }
                }
            }
        }
        .onAppear(perform: start)
        .onDisappear {
            poll?.cancel()
            if done == nil, code != nil { model.perform { try $0.cancelPairing() } }
        }
    }

    private func start() {
        guard folderReady, code == nil, let store = model.store else { return }
        do {
            before = Set(model.syncPairings.map { "\($0.peer)|\($0.checkCode)" })
            let c = try store.startPairing(label: Device.isPhone ? "iPad" : "iPhone")
            code = c
            image = Self.qrImage(c)
        } catch {
            self.error = error.localizedDescription
            return
        }
        poll = Task {
            while !Task.isCancelled, done == nil {
                try? await Task.sleep(for: .seconds(3))
                await model.syncWithPc(manual: true)
                if let fresh = model.syncPairings.first(where: { !before.contains("\($0.peer)|\($0.checkCode)") }) {
                    done = fresh
                }
            }
        }
    }

    static func qrImage(_ text: String) -> UIImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let out = filter.outputImage?.transformed(by: CGAffineTransform(scaleX: 8, y: 8)),
              let cg = CIContext().createCGImage(out, from: out.extent) else { return nil }
        return UIImage(cgImage: cg)
    }
}

/// Kamera mit QR-Erkennung (VisionKit).
private struct QRScannerView: UIViewControllerRepresentable {
    let onCode: (String) -> Void

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let vc = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])],
                                           qualityLevel: .balanced,
                                           recognizesMultipleItems: false,
                                           isHighFrameRateTrackingEnabled: false,
                                           isHighlightingEnabled: true)
        vc.delegate = context.coordinator
        return vc
    }

    func updateUIViewController(_ vc: DataScannerViewController, context: Context) {
        if !vc.isScanning && !context.coordinator.done { try? vc.startScanning() }
    }

    func makeCoordinator() -> Coordinator { Coordinator(onCode: onCode) }

    @MainActor
    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let onCode: (String) -> Void
        var done = false
        init(onCode: @escaping (String) -> Void) { self.onCode = onCode }

        func dataScanner(_ dataScanner: DataScannerViewController, didAdd addedItems: [RecognizedItem],
                         allItems: [RecognizedItem]) {
            for item in addedItems {
                guard !done, case .barcode(let b) = item, let s = b.payloadStringValue,
                      s.uppercased().hasPrefix("NOKUS-PAIR") else { continue }
                done = true
                dataScanner.stopScanning()
                onCode(s)
            }
        }
    }
}

// MARK: - Bitte entscheiden

struct SyncConflictsView: View {
    @Bindable var model: AppModel

    var body: some View { content.privacyGuarded(model, "„Bitte entscheiden“") }

    @ViewBuilder private var content: some View {
        List {
            let decide = model.pcConflicts.filter(\.needsDecision)
            let notes = model.pcConflicts.filter { !$0.needsDecision }
            if model.pcConflicts.isEmpty {
                Text("Nichts zu entscheiden.").foregroundStyle(.secondary)
            }
            if !decide.isEmpty {
                Section {
                    ForEach(decide, id: \.id) { c in
                        VStack(alignment: .leading, spacing: 10) {
                            ConflictHead(record: c)
                            // Beide Werte nebeneinander, am iPhone untereinander
                            ViewThatFits(in: .horizontal) {
                                HStack(alignment: .top, spacing: 8) {
                                    ConflictValueBox(title: "Hier", value: c.localValue)
                                    ConflictValueBox(title: "Anderes Gerät", value: c.remoteValue)
                                }
                                VStack(spacing: 8) {
                                    ConflictValueBox(title: "Hier", value: c.localValue)
                                    ConflictValueBox(title: "Anderes Gerät", value: c.remoteValue)
                                }
                            }
                            ViewThatFits(in: .horizontal) {
                                HStack {
                                    keepButtons(c)
                                }
                                VStack(alignment: .leading, spacing: 8) {
                                    keepButtons(c)
                                }
                            }
                        }
                        .padding(.vertical, 4)
                    }
                } header: {
                    Text("Bitte entscheiden")
                } footer: {
                    Text("Diese Werte wurden seit dem letzten Abgleich auf beiden Geräten verschieden eingetragen. Deine Entscheidung geht beim nächsten Abgleich an die anderen Geräte.")
                }
            }
            if !notes.isEmpty {
                Section("Hinweise") {
                    ForEach(notes, id: \.id) { c in
                        ConflictHead(record: c)
                        .swipeActions {
                            Button("Ausblenden") { dismissNote(c) }
                        }
                        .contextMenu {
                            Button("Ausblenden") { dismissNote(c) }
                        }
                    }
                }
            }
        }
        .navigationTitle("Abgleich")
        .onAppear { model.refreshPcConflicts() }
    }

    @ViewBuilder private func keepButtons(_ c: ConflictRecord) -> some View {
        Button("Hier behalten") { resolve(c, keepLocal: true) }
            .buttonStyle(.bordered)
        Button("Vom anderen Gerät übernehmen") { resolve(c, keepLocal: false) }
            .buttonStyle(.bordered)
    }

    private func resolve(_ c: ConflictRecord, keepLocal: Bool) {
        model.perform { try $0.resolveConflict(id: c.id, keepLocal: keepLocal) }
        model.refreshPcConflicts()
        model.reload()
    }

    private func dismissNote(_ c: ConflictRecord) {
        model.perform { try $0.dismissConflict(id: c.id) }
        model.refreshPcConflicts()
    }
}

/// Kopf eines Konflikts: Symbol und Kurztitel je Art, „seit …“, Betreff und Erklärung
private struct ConflictHead: View {
    let record: ConflictRecord

    private var kind: (title: String, symbol: String) {
        switch record.kind {
        case "grade": ("Verschieden eingetragen", "arrow.triangle.branch")
        case "changed_here_deleted_there": ("Hier geändert, dort gelöscht", "square.and.pencil")
        case "deleted_here_changed_there": ("Hier gelöscht, dort geändert", "trash")
        case "orphan": ("Ohne Zuordnung", "questionmark.folder")
        case "duplicate": ("Doppelt", "square.on.square")
        case "timetable": ("Stundenplan", "calendar")
        default: ("Abgleich", "arrow.triangle.2.circlepath")
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Label(kind.title, systemImage: kind.symbol)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(Theme.text2)
                Spacer(minLength: 8)
                if let since = ConflictDate.since(record.created) {
                    Text(since)
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(Theme.text3)
                }
            }
            Text(record.subject).font(.headline)
            if !record.text.isEmpty {
                Text(record.text).font(.subheadline).foregroundStyle(Theme.text2)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// Ein Wert in seinem Kasten („Hier“ | „Anderes Gerät“); kurze Werte in Mono
private struct ConflictValueBox: View {
    let title: String
    let value: String

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title)
                .font(.caption.weight(.semibold))
                .foregroundStyle(Theme.text3)
            if value.isEmpty {
                Text("leer").font(.body).foregroundStyle(Theme.text3)
            } else if value.count <= 12 {
                // Notenzeichen mit echtem Minus, andere kurze Werte (Daten, Zahlen) unverändert
                Text(value.count <= 3 ? Theme.glyph(value) : value)
                    .font(.title3.monospaced().weight(.semibold))
            } else {
                Text(value).font(.subheadline)
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(Theme.lineStrong, lineWidth: 1))
        .accessibilityElement(children: .combine)
    }
}

/// `created` aus dem Kern: `OffsetDateTime` in UTC, z. B. „2026-12-13 14:05:22.123 +00:00:00“
/// (ältere Einträge auch nur „2026-10-01“). Anzeige „seit 13.12., 15:05“ in Ortszeit.
private enum ConflictDate {
    private static let parser: DateFormatter = {
        let f = DateFormatter()
        f.calendar = Calendar(identifier: .gregorian)
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = TimeZone(identifier: "UTC")
        f.dateFormat = "yyyy-MM-dd HH:mm:ss"
        return f
    }()

    private static func shower(_ format: String) -> DateFormatter {
        let f = DateFormatter()
        f.calendar = Calendar(identifier: .gregorian)
        f.locale = Locale(identifier: "de_DE")
        f.timeZone = TimeZone(identifier: "Europe/Berlin")
        f.dateFormat = format
        return f
    }

    private static let withTime = shower("dd.MM., HH:mm")
    private static let dayOnly = shower("dd.MM.")

    static func since(_ raw: String) -> String? {
        let s = raw.replacingOccurrences(of: "T", with: " ")
        if s.count >= 19, let d = parser.date(from: String(s.prefix(19))) {
            return "seit \(withTime.string(from: d))"
        }
        if s.count >= 10, let d = ISODay.date(String(s.prefix(10))) {
            return "seit \(dayOnly.string(from: d))"
        }
        return nil
    }
}
