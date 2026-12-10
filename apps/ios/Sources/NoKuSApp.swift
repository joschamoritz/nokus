import SwiftUI

@main
struct NoKuSApp: App {
    @State private var model = AppModel()
    @State private var lock = AppLock()
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            RootView(model: model)
                .overlay {
                    // Ohne Gerätecode bleibt nur das erfundene Beispiel offen; eigene Daten bleiben gesperrt
                    let demoWithoutCode = model.isDemo && lock.passcodeMissing
                    if (lock.locked && !demoWithoutCode) || scenePhase != .active {
                        LockCover(lock: lock, showUnlock: lock.locked && scenePhase == .active,
                                  onDemo: { Task { await model.startDemo() } })
                    }
                }
                .task {
                    model.load()
                    if ScreenshotMode.isOn {
                        lock.unlockForScreenshots()
                        await model.startDemo()
                        return
                    }
                    await lock.unlock()
                    // iCloud-Abgleich: Push von CloudKit, wenn ein anderes Gerät etwas hochlädt
                    if CloudKitSync.enabled { UIApplication.shared.registerForRemoteNotifications() }
                    Task { await model.syncObsidian() }
                    await model.syncWithPc()
                    model.startAutoSync()
                    await model.syncWebUntis()
                }
                .onChange(of: scenePhase) { _, phase in
                    switch phase {
                    case .background:
                        lock.didEnterBackground()
                        // Eigene Einträge noch an die anderen Geräte geben, dann Takt anhalten
                        model.stopAutoSync()
                        model.syncBeforeBackground()
                    case .active:
                        lock.becameActive()
                        model.startAutoSync()
                        Task { await model.syncObsidian() }
                        Task {
                            await model.syncWithPc()
                            await model.syncWebUntis()
                        }
                    default:
                        break
                    }
                }
        }
    }
}

struct RootView: View {
    @Bindable var model: AppModel

    var body: some View {
        switch model.phase {
        case .loading:
            ProgressView(model.preparingDemo ? "Beispiel wird vorbereitet" : "Datenbank wird geöffnet")
        case .failed(let message):
            ContentUnavailableView("NoKuS kann nicht starten", systemImage: "lock.trianglebadge.exclamationmark", description: Text(message))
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
