import SwiftUI

@main
struct NoKuSApp: App {
    @State private var model = StartModel()

    var body: some Scene {
        WindowGroup {
            StartView(model: model)
                .task { model.load() }
        }
    }
}
