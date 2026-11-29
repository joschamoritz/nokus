import SwiftUI

@main
struct NoKuSApp: App {
    @State private var model = AppModel()
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            RootView(model: model)
                .task {
                    model.load()
                    await model.syncWebUntis()
                }
                .onChange(of: scenePhase) { _, phase in
                    if phase == .active { Task { await model.syncWebUntis() } }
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
