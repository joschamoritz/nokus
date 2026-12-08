import SwiftUI
import Network
import VisionKit
import UniformTypeIdentifiers

// Abgleich iPad ↔ PC (Sync.md): Kopplung per QR-Code, Weg Cloud-Ordner oder WLAN,
// Liste „Bitte entscheiden“. Die Logik liegt im Kern; hier nur Oberfläche, Ordnerfreigabe,
// Bonjour-Suche und Kamera.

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

/// Hallo-Nachricht nach dem Koppeln, bis sie beim PC angekommen ist.
enum PendingHello {
    private static let key = "syncPendingHello"
    static var data: Data? {
        get { UserDefaults.standard.data(forKey: key) }
        set { UserDefaults.standard.set(newValue, forKey: key) }
    }
}

// MARK: - Abläufe

extension AppModel {
    var pcPairing: PairingRecord? {
        perform { try $0.pairings() }?.first
    }

    func refreshPcConflicts() {
        pcConflicts = perform { try $0.syncConflicts() } ?? []
    }

    /// Abgleich auf dem eingestellten Weg. Automatisch (beim Öffnen) nur im Ordner-Modus und
    /// höchstens jede Minute; von Hand immer.
    func syncWithPc(manual: Bool = false) async {
        // Im Beispiel kein Abgleich (der Kern sperrt ihn ohnehin)
        guard case .ready = phase, !isDemo, let store, !pcSyncRunning else { return }
        let mode = SyncMode.current
        guard mode != .off, let pairing = pcPairing else {
            refreshPcConflicts()
            return
        }
        if !manual {
            guard mode == .folder else { return refreshPcConflicts() }
            if let last = pcSyncLast, Date.now.timeIntervalSince(last) < 60 { return }
        }
        pcSyncRunning = true
        defer { pcSyncRunning = false }
        do {
            let snap = try SyncPaths.snapshot().path
            let result: SyncResult
            switch mode {
            case .folder:
                guard let dir = SyncFolder.resolve() else {
                    pcSyncInfo = "Bitte zuerst den Abgleichordner wählen."
                    return
                }
                let scoped = dir.startAccessingSecurityScopedResource()
                defer { if scoped { dir.stopAccessingSecurityScopedResource() } }
                if let hello = PendingHello.data {
                    try writeSyncHello(dir: dir.path, hello: hello)
                    PendingHello.data = nil
                }
                result = try await Task.detached {
                    try store.syncFolder(dir: dir.path, snapshot: snap)
                }.value
                for path in result.pendingDownloads {
                    try? FileManager.default.startDownloadingUbiquitousItem(at: URL(fileURLWithPath: path))
                }
            case .wlan:
                let (host, port) = try await PcFinder.find(peer: pairing.peer)
                let hello = PendingHello.data
                result = try await Task.detached {
                    try store.syncWlan(host: host, port: port, peer: pairing.peer, hello: hello, snapshot: snap)
                }.value
                PendingHello.data = nil
            case .off:
                return
            }
            pcSyncLast = .now
            pcSyncInfo = Self.describe(result)
            reload()
            refreshPcConflicts()
        } catch {
            pcSyncInfo = error.localizedDescription
        }
    }

    private static func describe(_ r: SyncResult) -> String {
        var parts: [String] = []
        let n = r.receivedRows + r.receivedDeletes
        parts.append(n == 0 ? "Nichts Neues vom PC" : "\(n) Änderungen vom PC übernommen")
        if r.conflicts > 0 { parts.append("\(r.conflicts) bitte entscheiden") }
        if r.notices > 0 { parts.append("\(r.notices) Hinweise") }
        if !r.pendingDownloads.isEmpty { parts.append("iCloud lädt noch") }
        parts.append(contentsOf: r.errors)
        return parts.joined(separator: " · ")
    }
}

// MARK: - PC im WLAN finden (Bonjour)

enum PcFinder {
    struct NotFound: LocalizedError {
        var errorDescription: String? {
            "Der PC ist im WLAN nicht zu finden. Läuft dort „Mit iPad abgleichen“, und sind beide im selben Netz? Schul-WLANs trennen Geräte oft voneinander – dann nimm den Cloud-Ordner."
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
    @State private var pairing: PairingRecord?
    @State private var pairingSheet = false
    @State private var cloudSheet = false
    @State private var pickingFolder = false
    @State private var folderName = SyncFolder.resolve()?.lastPathComponent
    @State private var confirmUnpair = false
    @State private var confirmRestore = false

    private var mode: SyncMode { SyncMode(rawValue: modeRaw) ?? .off }

    var body: some View {
        Form {
            Section {
                if let p = pairing {
                    LabeledContent(p.label, value: "Prüfcode \(p.checkCode)")
                    Button("Kopplung aufheben …", role: .destructive) { confirmUnpair = true }
                } else {
                    Button("Mit PC koppeln …") { pairingSheet = true }.bold()
                }
            } header: {
                Text("Gekoppelter PC")
            } footer: {
                Text("Am PC in NoKuS „Mit iPad koppeln“ wählen und den QR-Code hier scannen. Beide Geräte zeigen danach denselben Prüfcode. Alles, was zwischen iPad und PC wandert, ist Ende-zu-Ende verschlüsselt.")
            }

            Section {
                Picker("Weg", selection: Binding(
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
                Text("Weg")
            } footer: {
                switch mode {
                case .off: Text("Ohne Abgleich bleiben iPad und PC getrennt.")
                case .folder: Text("Wähle denselben Ordner wie am PC, z. B. iCloud Drive/NoKuS. Dort liegen nur verschlüsselte Dateien. NoKuS gleicht beim Öffnen ab.")
                case .wlan: Text("Am PC „Mit iPad abgleichen“ starten, dann hier „Jetzt abgleichen“. Beide Geräte müssen im selben Netz sein; Schul-WLANs trennen Geräte oft voneinander. Kein öffentliches WLAN.")
                }
            }

            if pairing != nil, mode != .off {
                Section {
                    Button {
                        Task { await model.syncWithPc(manual: true); pairing = model.pcPairing }
                    } label: {
                        if model.pcSyncRunning {
                            HStack { ProgressView(); Text("Gleiche ab …") }
                        } else {
                            Text("Jetzt abgleichen").bold()
                        }
                    }
                    .disabled(model.pcSyncRunning || (mode == .folder && folderName == nil))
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
            }

            Section {
                Button("Stand vor dem letzten Abgleich zurückholen …", role: .destructive) { confirmRestore = true }
            } footer: {
                Text("Vor jedem Zusammenführen legt NoKuS eine Kopie des eigenen Stands an. Zurückholen ersetzt alles auf diesem iPad durch diese Kopie und schaltet den Abgleich aus.")
            }
        }
        .navigationTitle("Abgleich (WLAN oder Cloud)")
        .onAppear {
            pairing = model.pcPairing
            model.refreshPcConflicts()
        }
        .sheet(isPresented: $pairingSheet, onDismiss: { pairing = model.pcPairing }) {
            PairingSheet(model: model)
        }
        .sheet(isPresented: $cloudSheet) {
            CloudHintSheet {
                cloudAccepted = true
                modeRaw = SyncMode.folder.rawValue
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
        .confirmationDialog("Kopplung aufheben?", isPresented: $confirmUnpair, titleVisibility: .visible) {
            Button("Aufheben", role: .destructive) {
                if let p = pairing { model.perform { try $0.unpair(peer: p.peer) } }
                PendingHello.data = nil
                pairing = model.pcPairing
            }
        } message: {
            Text("Danach gleicht dieses iPad nicht mehr mit dem PC ab. Die Daten auf beiden Geräten bleiben.")
        }
        .confirmationDialog("Stand vor dem letzten Abgleich zurückholen?", isPresented: $confirmRestore, titleVisibility: .visible) {
            Button("Zurückholen", role: .destructive) { _ = model.restorePcSyncSnapshot() }
        } message: {
            Text("Alles, was seit dem letzten Abgleich auf diesem iPad geändert wurde, geht verloren.")
        }
    }
}

/// Hinweis zum Cloud-Ordner (Sync.md, Abschnitt 3); muss bestätigt werden.
private struct CloudHintSheet: View {
    let accept: () -> Void
    @State private var consent = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text("Die Handreichung des Landes NRW untersagt Kopien schulischer Daten in Cloud-Diensten wie iCloud oder OneDrive. NoKuS legt dort nur Ende-zu-Ende-verschlüsselte Pakete ab; der Anbieter kann sie nicht lesen.")
                    Text("Ob das an deiner Schule zulässig ist, entscheidet die Schulleitung mit der behördlichen Datenschutzbeauftragten bzw. dem behördlichen Datenschutzbeauftragten. Hole die Zustimmung vorher ein und nenne den Dienst in deiner Genehmigung nach § 2 Abs. 2 VO-DV I.")
                    Text("Ohne Zustimmung nutze den Abgleich im WLAN.").bold()
                }
                Section {
                    Toggle("Die Zustimmung liegt vor", isOn: $consent)
                }
            }
            .navigationTitle("Cloud-Ordner")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Einschalten") { accept(); dismiss() }.disabled(!consent)
                }
            }
        }
    }
}

/// Koppeln: QR-Code am PC scannen (oder Code einfügen), danach Prüfcode zeigen.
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
                    Section {
                        LabeledContent("Gekoppelt mit", value: done.label)
                        LabeledContent("Prüfcode", value: done.checkCode).font(.title2.monospacedDigit())
                    } footer: {
                        Text("Am PC muss derselbe Prüfcode stehen. Wenn nicht: Kopplung aufheben und neu koppeln. Der PC ist gekoppelt, sobald zum ersten Mal abgeglichen wurde.")
                    }
                } else {
                    Section("Name des PCs") {
                        TextField("z. B. Schreibtisch", text: $label)
                    }
                    if canScan {
                        Section("QR-Code am PC scannen") {
                            QRScannerView { code in accept(code) }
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
                        Section { Text(error).foregroundStyle(.red) }
                    }
                }
            }
            .navigationTitle("Mit PC koppeln")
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
            PendingHello.data = r.hello
            done = r.pairing
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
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

    var body: some View {
        List {
            let decide = model.pcConflicts.filter(\.needsDecision)
            let notes = model.pcConflicts.filter { !$0.needsDecision }
            if model.pcConflicts.isEmpty {
                Text("Nichts zu entscheiden.").foregroundStyle(.secondary)
            }
            if !decide.isEmpty {
                Section {
                    ForEach(decide, id: \.id) { c in
                        VStack(alignment: .leading, spacing: 6) {
                            Text(c.subject).font(.headline)
                            Text(c.text).font(.subheadline).foregroundStyle(.secondary)
                            HStack {
                                Button("Hier: \(c.localValue)") { resolve(c, keepLocal: true) }
                                    .buttonStyle(.bordered)
                                Button("Vom PC: \(c.remoteValue)") { resolve(c, keepLocal: false) }
                                    .buttonStyle(.bordered)
                            }
                        }
                        .padding(.vertical, 4)
                    }
                } header: {
                    Text("Bitte entscheiden")
                } footer: {
                    Text("Diese Werte wurden seit dem letzten Abgleich auf beiden Geräten verschieden eingetragen. Deine Entscheidung geht beim nächsten Abgleich an den PC.")
                }
            }
            if !notes.isEmpty {
                Section("Hinweise") {
                    ForEach(notes, id: \.id) { c in
                        VStack(alignment: .leading, spacing: 4) {
                            Text(c.subject).font(.headline)
                            Text(c.text).font(.subheadline).foregroundStyle(.secondary)
                        }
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
