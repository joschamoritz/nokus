import Observation
import SwiftUI
import UIKit

/// Verdeckt Namenslisten bei Sichtschutz (manuell oder geteilter Bildschirm) wie das Notenbuch.
struct PrivacyGuard<Content: View>: View {
    let app: AppModel
    let what: String
    @ViewBuilder let content: () -> Content
    @State private var monitor = PrivacyMonitor()

    var body: some View {
        if app.privacyManual || monitor.screenShared {
            ContentUnavailableView {
                Label("Sichtschutz an", systemImage: "eye.slash")
            } description: {
                Text(monitor.screenShared ? "Der Bildschirm wird geteilt. \(what) bleibt verborgen." : "\(what) ist verborgen.")
            } actions: {
                if app.privacyManual && !monitor.screenShared {
                    Button("Sichtschutz beenden") { app.privacyManual = false }.buttonStyle(.borderedProminent)
                }
            }
        } else {
            content()
        }
    }
}

extension View {
    /// Ganze Ansicht oder ganzes Blatt mit Namen hinter den Sichtschutz legen (B25).
    func privacyGuarded(_ app: AppModel, _ what: String) -> some View {
        PrivacyGuard(app: app, what: what) { self }
    }
}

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
        // Neben der (veralteten) Aufnahme-Meldung auch beim Zurückkehren in die App neu prüfen:
        // Aufnahme und AirPlay starten meist aus dem Kontrollzentrum, danach wird die Szene
        // wieder aktiv. So greift der Sichtschutz auch, falls iOS die Aufnahme-Meldung nicht
        // für jede Änderung von sceneCaptureState schickt (Audit X-0762f8707b).
        let names: [Notification.Name] = [
            UIScreen.capturedDidChangeNotification,
            UIScene.willConnectNotification,
            UIScene.didDisconnectNotification,
            UIScene.didActivateNotification,
            UIScene.willEnterForegroundNotification,
            UIApplication.didBecomeActiveNotification,
            // Aufnahme beginnt, während die App offen ist (Countdown im Kontrollzentrum), B2
            CaptureTraitWatch.changed,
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
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        CaptureTraitWatch.watch(scenes)
        let captured = scenes.contains { $0.traitCollection.sceneCaptureState == .active }
        screenShared = external || captured
    }
}

/// Beobachtet `sceneCaptureState` jeder Fenster-Szene direkt (ab iOS 17) und meldet Änderungen
/// an alle `PrivacyMonitor`. Je Szene genau eine Anmeldung für die ganze App, damit sich beim
/// Öffnen und Schließen von Ansichten keine Anmeldungen ansammeln (Sicherheitsprüfung 14.12.2026, B2).
@MainActor
enum CaptureTraitWatch {
    nonisolated static let changed = Notification.Name("NoKuSSceneCaptureChanged")
    /// Schon angemeldete Szenen (schwach gehalten: geschlossene Szenen fallen heraus)
    private static let watched = NSHashTable<UIWindowScene>.weakObjects()

    static func watch(_ scenes: [UIWindowScene]) {
        for scene in scenes where !watched.contains(scene) {
            watched.add(scene)
            _ = scene.registerForTraitChanges([UITraitSceneCaptureState.self]) { (_: UIWindowScene, _: UITraitCollection) in
                NotificationCenter.default.post(name: CaptureTraitWatch.changed, object: nil)
            }
        }
    }
}
