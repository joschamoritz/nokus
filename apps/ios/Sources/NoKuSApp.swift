import SwiftUI
import UniformTypeIdentifiers

@main
struct NoKuSApp: App {
    @State private var model = AppModel()
    @State private var lock = AppLock()
    /// Abdeckung bei Sperre und beim Verlassen in eigenem Fenster über Blättern und Dialogen (H1)
    @State private var cover = CoverWindows()
    /// Sicherung, die aus Dateien, Mail oder AirDrop geöffnet wurde (Dateityp de.nokus.backup)
    @State private var openedBackup: URL?
    @Environment(\.scenePhase) private var scenePhase

    init() {
        // Schultage und Stundenzeiten gelten in deutscher Zeit; `ISODay` rechnet ebenfalls in
        // Europe/Berlin. Ohne diese Festlegung stünde in einer anderen Zeitzone (Reise, Simulator,
        // App-Prüfung in den USA) über der Montagsliste „Sonntag“.
        if let berlin = TimeZone(identifier: "Europe/Berlin") { NSTimeZone.default = berlin }
        // iCloud-Push: Engine schon beim Start (auch im Hintergrund), damit Pakete der anderen
        // Geräte sofort im Spiegelordner liegen; eingelesen werden sie erst nach dem Entsperren
        if !ScreenshotMode.isOn { CloudKitSync.startAtLaunch() }
    }

    /// Gesperrt im Sinne der Abdeckung. Ohne Gerätecode bleibt nur das erfundene Beispiel offen;
    /// eigene Daten bleiben gesperrt.
    private var coverLocked: Bool { lock.locked && !(model.isDemo && lock.passcodeMissing) }

    var body: some Scene {
        WindowGroup {
            RootView(model: model)
                // Unter der Sperre weder Tasten (Werteleiste 1–5) noch VoiceOver (L1)
                .disabled(coverLocked)
                .accessibilityHidden(coverLocked)
                .overlay {
                    // Rückfall, falls das Abdeckfenster fehlt; das Fenster (CoverWindows) liegt darüber
                    // und deckt auch Blätter, Dialoge und das Teilen-Blatt ab (H1)
                    if coverLocked || scenePhase != .active {
                        LockCover(lock: lock, showUnlock: lock.locked && scenePhase == .active,
                                  onDemo: { Task { await model.startDemo() } })
                    }
                }
                .onAppear { cover.start(lock: lock, model: model) }
                .onChange(of: coverLocked) { _, _ in cover.update() }
                // Sichtschutz geht an: offenes Teilen-Blatt schließen (M4)
                .onChange(of: model.privacyOn) { _, on in
                    if on { SharePresentations.dismissAll() }
                }
                .task {
                    if ScreenshotMode.isOn {
                        lock.unlockForScreenshots()
                        await model.startDemo()
                        return
                    }
                    // Datenbank und Abgleich erst nach dem Entsperren (B1): siehe onChange(of: lock.locked)
                    await lock.unlock()
                }
                // Entsperrt (beim Start oder nach der Sperre im Hintergrund): beim ersten Mal die
                // Datenbank öffnen, dann den aufgeschobenen Abgleich nachholen
                .onChange(of: lock.locked) { _, locked in
                    if !locked { afterUnlock() }
                }
                // Antippen einer .nokus-backup-Datei: Wiederherstellen mit Passwort, erst nach dem Entsperren
                .onOpenURL { url in
                    guard url.pathExtension.lowercased() == "nokus-backup" else { return }
                    openedBackup = url
                }
                // Ohne scenePhase-Bedingung (L6): Beim Wechsel in eine andere App (z. B. Passwort holen)
                // bleibt das Blatt offen; das Abdeckfenster verdeckt es, solange die App nicht aktiv ist.
                .sheet(isPresented: Binding(get: { openedBackup != nil && !lock.locked },
                                            set: { if !$0 { closeOpenedBackup() } })) {
                    if let url = openedBackup {
                        BackupRestoreSheet(model: model, file: url)
                    }
                }
                .onChange(of: scenePhase) { _, phase in
                    switch phase {
                    case .background:
                        lock.didEnterBackground()
                        // Eigene Einträge noch an die anderen Geräte geben, dann Takt anhalten.
                        // Gesperrt nichts abgleichen (B1); ohne geöffnete Datenbank tut es ohnehin nichts.
                        model.stopAutoSync()
                        // Gerät schon gesperrt: Die Datenbank ist mit Dateischutz `.complete` nicht
                        // lesbar, ein Abgleich schlüge nur fehl (Datenbankprüfung 19.12.2026, M9)
                        if !lock.locked && UIApplication.shared.isProtectedDataAvailable {
                            model.syncBeforeBackground()
                        }
                    case .active:
                        lock.becameActive()
                        cover.update()
                        // Gesperrt wartet der Abgleich auf das Entsperren (onChange(of: lock.locked))
                        if !lock.locked { afterUnlock() }
                    default:
                        break
                    }
                }
        }
    }

    /// Nach dem Entsperren und bei jeder Rückkehr in die entsperrte App: beim ersten Mal die
    /// Datenbank öffnen (B1), dann abgleichen. Die Abgleiche prüfen selbst, ob die Datenbank
    /// bereit ist und kein Beispiel offen ist, und laufen nicht doppelt.
    private func afterUnlock() {
        guard !ScreenshotMode.isOn else { return }
        model.unlocked()
        // iCloud-Abgleich: Push von CloudKit, wenn ein anderes Gerät etwas hochlädt
        if CloudKitSync.enabled { UIApplication.shared.registerForRemoteNotifications() }
        model.startAutoSync()
        Task { await model.syncObsidian() }
        Task {
            await model.syncWithPc()
            await model.syncWebUntis()
        }
    }

    /// Die Kopie im Posteingang der App (Documents/Inbox) nicht liegen lassen
    private func closeOpenedBackup() {
        if let url = openedBackup, url.path.contains("/Inbox/") {
            try? FileManager.default.removeItem(at: url)
        }
        openedBackup = nil
    }
}

struct RootView: View {
    @Bindable var model: AppModel

    var body: some View {
        switch model.phase {
        case .loading:
            ProgressView(model.preparingDemo ? "Beispiel wird vorbereitet" : "Datenbank wird geöffnet")
        case .failed(let message):
            StartFailedView(model: model, message: message)
        case .setup:
            SetupView(model: model)
        case .ready:
            VStack(spacing: 0) {
                if model.isDemo, !ScreenshotMode.isOn { DemoBand(model: model) }
                MainView(model: model)
            }
            .overlay {
                if model.setupJustFinished {
                    SetupFinishedMoment {
                        withAnimation(.easeOut(duration: 0.3)) { model.setupJustFinished = false }
                    }
                    .transition(.opacity)
                }
            }
        }
    }
}

/// Startfehler mit Ausweg: erneut versuchen, eine Sicherung übernehmen oder neu beginnen.
/// Neu beginnen löscht nichts, die alte Datenbank wird zur Seite gelegt.
struct StartFailedView: View {
    let model: AppModel
    let message: String
    @State private var pickingBackup = false
    @State private var restoreFile: URL?
    @State private var confirmFresh = false
    @State private var confirmCopy = false

    /// Datenbank aus einer neueren App-Fassung (z. B. nach einem TestFlight-Test)
    private var tooNew: Bool { message.contains("SchemaTooNew") || message.contains("App aktualisieren") }

    var body: some View {
        ContentUnavailableView {
            Label("NoKuS kann nicht starten", systemImage: "lock.trianglebadge.exclamationmark")
        } description: {
            VStack(spacing: 8) {
                Text(message)
                if tooNew {
                    Text("Deine Daten stammen aus einer neueren Fassung von NoKuS. Aktualisiere die App im App Store oder in TestFlight – die Daten bleiben dabei erhalten.")
                } else {
                    Text("Deine Daten sind nicht verloren. Versuch es erneut oder übernimm deine letzte Sicherung.")
                }
            }
        } actions: {
            VStack(spacing: 12) {
                Button("Erneut versuchen") { model.load() }
                    .buttonStyle(.borderedProminent)
                if !tooNew, let copy = model.latestAutoCopy {
                    Button("Kopie vom \(copy.formatted(date: .long, time: .omitted)) übernehmen …") {
                        confirmCopy = true
                    }
                }
                Button("Sicherung übernehmen …") { pickingBackup = true }
                if !tooNew {
                    Button("Neu beginnen …", role: .destructive) { confirmFresh = true }
                }
            }
        }
        .fileImporter(isPresented: $pickingBackup, allowedContentTypes: [.data]) { result in
            if case .success(let url) = result { restoreFile = url }
        }
        .sheet(item: Binding(get: { restoreFile.map(PickedFile.init) }, set: { restoreFile = $0?.url })) { f in
            BackupRestoreSheet(model: model, file: f.url)
        }
        .confirmationDialog("Automatische Kopie übernehmen?", isPresented: $confirmCopy, titleVisibility: .visible) {
            Button("Kopie übernehmen") { model.restoreAutoCopy() }
        } message: {
            Text("Was nach der Kopie eingetragen wurde, fehlt in ihr. Der bisherige Stand wird nicht gelöscht, sondern auf diesem \(Device.name) zur Seite gelegt. Richte danach den Abgleich neu ein: Das gekoppelte Gerät liefert dabei Neueres nach.")
        }
        .confirmationDialog("Mit leeren Daten neu beginnen?", isPresented: $confirmFresh, titleVisibility: .visible) {
            Button("Neu beginnen", role: .destructive) { model.startFresh() }
        } message: {
            Text("Die bisherige Datenbank wird nicht gelöscht, sondern auf diesem \(Device.name) zur Seite gelegt. Eine Sicherung kannst du auch danach noch übernehmen.")
        }
    }
}

/// Band über allem, solange das Beispiel offen ist.
struct DemoBand: View {
    let model: AppModel

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: "sparkles")
            VStack(alignment: .leading, spacing: 2) {
                Text("Beispiel · alle Namen und Noten sind erfunden").bold()
                Text("Probier alles aus. Abgleich und Sicherung sind gesperrt; beim nächsten Öffnen beginnt das Beispiel frisch.")
                    .font(.caption)
                    .opacity(0.85)
            }
            Spacer()
            Button("Beispiel beenden") { model.endDemo() }
                .buttonStyle(.borderedProminent)
                .tint(.white.opacity(0.25))
        }
        .font(.subheadline)
        .foregroundStyle(.white)
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(Theme.accent)
    }
}
