import Observation
import SwiftUI
import UIKit

/// Verdeckt Namenslisten bei Sichtschutz (manuell oder geteilter Bildschirm) wie das Notenbuch.
struct PrivacyGuard<Content: View>: View {
    let app: AppModel
    let what: String
    @ViewBuilder let content: () -> Content
    /// App-weiter Bildschirmwächter (M3)
    private var monitor: PrivacyMonitor { app.privacy }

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

/// Erkennt, ob der Bildschirm gespiegelt oder aufgezeichnet wird (AirPlay, Kabel, Bildschirmaufnahme)
/// oder ein Fenster der App auf einem externen Bildschirm liegt (Stage Manager, erweiterter Bildschirm).
/// Dann schaltet der Sichtschutz automatisch ein (DESIGN.md, Sichtschutz).
/// Genau eine Instanz für die ganze App (`AppModel.privacy`), Sicherheitsprüfung 14.12.2026, M3.
@MainActor
@Observable
final class PrivacyMonitor {
    private(set) var screenShared = false
    /// Meldet die Beobachter beim Freigeben wieder ab
    private let observers = ObserverBag()

    init() {
        // Erste Prüfung erst im nächsten Durchlauf: Die Instanz entsteht mit `AppModel` schon beim
        // Start der App, womöglich bevor `UIApplication.shared` bereitsteht
        Task { @MainActor [weak self] in self?.refresh() }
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
            // Bildschirm angeschlossen oder getrennt (Kabel, AirPlay als erweiterter Bildschirm), M2
            UIScreen.didConnectNotification,
            UIScreen.didDisconnectNotification,
        ]
        for name in names {
            observers.tokens.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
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
        // Ein Fenster der App liegt auf einem anderen als dem eingebauten Bildschirm
        // (Stage Manager mit externem Bildschirm): dort sieht die Klasse mit (M2)
        let builtIn = UIScreen.main
        let elsewhere = scenes.contains {
            $0.activationState != .background && $0.activationState != .unattached && $0.screen !== builtIn
        }
        screenShared = external || captured || elsewhere
    }
}

/// Beim Einschalten des Sichtschutzes ein schon offenes Teilen-Blatt schließen (Sicherheitsprüfung
/// 14.12.2026, M4): `ShareLink` zeigt einen `UIActivityViewController`, darüber ggf. Mail oder die
/// Dateien-Vorschau mit Namen und Noten. Schließen nimmt alles darüber mit.
@MainActor
enum SharePresentations {
    static func dismissAll() {
        for scene in UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }) {
            for window in scene.windows {
                var current = window.rootViewController
                while let vc = current {
                    if vc is UIActivityViewController {
                        vc.dismiss(animated: true)
                        break
                    }
                    current = vc.presentedViewController
                }
            }
        }
    }
}

/// Hält Anmeldungen bei `NotificationCenter` und meldet sie ab, sobald der Besitzer freigegeben wird.
final class ObserverBag {
    var tokens: [NSObjectProtocol] = []

    deinit {
        for token in tokens { NotificationCenter.default.removeObserver(token) }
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
