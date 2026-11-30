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
                    if lock.locked || scenePhase != .active {
                        LockCover(lock: lock, showUnlock: lock.locked && scenePhase == .active)
                    }
                }
                .task {
                    model.load()
                    await lock.unlock()
                    model.syncObsidian()
                    await model.syncWithPc()
                    await model.syncWebUntis()
                }
                .onChange(of: scenePhase) { _, phase in
                    switch phase {
                    case .background:
                        lock.didEnterBackground()
                    case .active:
                        lock.becameActive()
                        model.syncObsidian()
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
            ProgressView("Datenbank wird geöffnet")
        case .failed(let message):
            ContentUnavailableView("NoKuS kann nicht starten", systemImage: "lock.trianglebadge.exclamationmark", description: Text(message))
        case .setup:
            SetupView(model: model)
        case .ready:
            MainView(model: model)
        }
    }
}
