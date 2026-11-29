import Observation
import UIKit

/// Erkennt, ob der Bildschirm gespiegelt oder aufgezeichnet wird (AirPlay, Kabel, Bildschirmaufnahme).
/// Dann schaltet der Sichtschutz automatisch ein (DESIGN.md, Sichtschutz).
@MainActor
@Observable
final class PrivacyMonitor {
    private(set) var screenShared = false
    private var observers: [NSObjectProtocol] = []

    init() {
        refresh()
        let center = NotificationCenter.default
        let names: [Notification.Name] = [
            UIScreen.capturedDidChangeNotification,
            UIScene.willConnectNotification,
            UIScene.didDisconnectNotification,
        ]
        for name in names {
            observers.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.refresh() }
            })
        }
    }

    func refresh() {
        let external = UIApplication.shared.openSessions.contains {
            $0.role == .windowExternalDisplayNonInteractive
        }
        let captured = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .contains { $0.traitCollection.sceneCaptureState == .active }
        screenShared = external || captured
    }
}
