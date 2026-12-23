import LocalAuthentication
import Observation
import SwiftUI
import UIKit

/// App-Sperre (v0.1 Umfang, Sicherheit): Face ID oder Gerätecode beim Start und nach einer
/// einstellbaren Zeit im Hintergrund (höchstens 15 Minuten).
@MainActor
@Observable
final class AppLock {
    static let minutesKey = "lockMinutes"
    static let choices = [0, 1, 5, 15]

    private(set) var locked = true
    private(set) var authenticating = false
    private(set) var error: String?
    /// Auf dem Gerät ist kein Code eingerichtet: eigene Daten bleiben gesperrt,
    /// nur das erfundene Beispiel ist erreichbar (App-Store-Prüfung, Guideline 2.1).
    private(set) var passcodeMissing = false
    /// Zeitpunkt des Wechsels in den Hintergrund: monotone Uhr (läuft im Ruhezustand weiter,
    /// lässt sich in den Einstellungen nicht verstellen) und zur Gegenprobe die Wanduhr
    @ObservationIgnored private var backgroundAt: (mono: ContinuousClock.Instant, wall: Date)?

    /// Minuten im Hintergrund bis zur Sperre (0 = sofort), Standard 5
    static var minutes: Int {
        let v = UserDefaults.standard.object(forKey: minutesKey) as? Int ?? 5
        return min(max(v, 0), 15)
    }

    /// Nur für die Store-Bildschirmfotos im Simulator (siehe `ScreenshotMode`); auf Geräten wirkungslos.
    func unlockForScreenshots() {
        guard ScreenshotMode.isOn else { return }
        locked = false
        error = nil
    }

    func didEnterBackground() {
        if backgroundAt == nil { backgroundAt = (ContinuousClock.now, .now) }
    }

    /// Sperre fällig? Schon beim Zurückkommen in den Vordergrund entscheiden (aus `CoverWindows`,
    /// bevor die Szene aktiv wird), damit die Abdeckung kein einziges Bild lang fehlt (L2).
    func relockIfDue() {
        if let t = backgroundAt, Self.lockRequired(since: t) {
            locked = true
        }
        backgroundAt = nil
    }

    func becameActive() {
        relockIfDue()
        if locked { Task { await unlock() } }
    }

    /// Sperre nötig? Gemessen wird mit der monotonen Uhr, denn die Wanduhr lässt sich am Gerät
    /// zurückstellen (Sicherheitsprüfung 14.12.2026, F-455c97f887). Im Zweifel sperren:
    /// wenn eine der beiden Uhren rückwärts gelaufen ist oder eine von ihnen die Frist erreicht hat.
    private static func lockRequired(since t: (mono: ContinuousClock.Instant, wall: Date)) -> Bool {
        let limit = Double(minutes * 60)
        let mono = t.mono.duration(to: ContinuousClock.now)
        let monoSeconds = Double(mono.components.seconds) + Double(mono.components.attoseconds) / 1e18
        let wallSeconds = Date.now.timeIntervalSince(t.wall)
        guard monoSeconds.isFinite, wallSeconds.isFinite, monoSeconds >= 0, wallSeconds >= 0 else { return true }
        return monoSeconds >= limit || wallSeconds >= limit
    }

    func unlock() async {
        guard locked, !authenticating else { return }
        authenticating = true
        defer { authenticating = false }
        let context = LAContext()
        var nsError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &nsError) else {
            passcodeMissing = (nsError as? LAError)?.code == .passcodeNotSet
            error = passcodeMissing
                ? "Auf diesem \(Device.name) ist kein Code eingerichtet. Für eigene Daten braucht NoKuS einen Gerätecode, damit sie geschützt sind (Einstellungen → Face ID & Code)."
                : (nsError?.localizedDescription ?? "Entsperren ist nicht möglich.")
            return
        }
        passcodeMissing = false
        do {
            if try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: "NoKuS entsperren") {
                locked = false
                error = nil
            }
        } catch let e as LAError where e.code == .userCancel || e.code == .appCancel || e.code == .systemCancel {
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }
}

/// Bildschirmfotos für den App Store: Startargument `-screenshots`, **nur im Simulator** wirksam
/// (UI-Test `UITests/ScreenshotTests.swift`, Workflow `screenshots.yml`). Öffnet direkt das
/// erfundene Beispiel ohne Sperre und ohne Beispiel-Band. Auf einem Gerät ist es immer aus.
enum ScreenshotMode {
    static var isOn: Bool {
        #if targetEnvironment(simulator)
        return ProcessInfo.processInfo.arguments.contains("-screenshots")
        #else
        return false
        #endif
    }

    /// Vorgaben des UI-Tests über Umgebungsvariablen: So öffnet die App eine Ansicht selbst, und der
    /// Test muss das Notenbuch nicht abfragen (das lief am iPhone in Timeouts, 21.12.2026).
    private static func value(_ key: String) -> String? {
        isOn ? ProcessInfo.processInfo.environment[key] : nil
    }
    /// Notenbuch dieser Lerngruppe gleich beim Start öffnen
    static var course: String? { value("SCREENSHOT_COURSE") }
    /// Dazu „So wurde gerechnet“ der ersten Person
    static var explain: Bool { value("SCREENSHOT_EXPLAIN") != nil }
    /// Tagesansicht am letzten Tag mit drei Stunden statt am nächsten Unterrichtstag
    static var fullDay: Bool { value("SCREENSHOT_FULL_DAY") != nil }
}

/// Deckt die App ab, solange sie gesperrt oder nicht im Vordergrund ist
/// (auch das Vorschaubild im App-Umschalter zeigt so keine Namen).
struct LockCover: View {
    let lock: AppLock
    let showUnlock: Bool
    /// Ohne Gerätecode: Beispiel öffnen (nur erfundene Daten, eigene Datenbank)
    var onDemo: (() -> Void)?

    var body: some View {
        // Die Marke sitzt genau in der Mitte, wie auf dem Startbildschirm; der Rest hängt darunter
        ZStack(alignment: Alignment(horizontal: .center, vertical: .markCenter)) {
            Rectangle().fill(.background)
                .alignmentGuide(.markCenter) { $0[VerticalAlignment.center] }
            VStack(spacing: 16) {
                NoKuSMark()
                    .frame(width: 72)
                    .foregroundStyle(Theme.accent)
                    .alignmentGuide(.markCenter) { $0[VerticalAlignment.center] }
                NoKuSWordmark(size: 28)
                if showUnlock {
                    if let e = lock.error {
                        Text(e).font(.callout).foregroundStyle(Theme.neg)
                            .multilineTextAlignment(.center).frame(maxWidth: 420)
                    }
                    Button {
                        Task { await lock.unlock() }
                    } label: {
                        Label("Entsperren", systemImage: "faceid")
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(lock.authenticating)
                    if lock.passcodeMissing, let onDemo {
                        Text("Ohne Gerätecode kannst du NoKuS mit erfundenen Daten ausprobieren.")
                            .font(.callout).foregroundStyle(.secondary)
                            .multilineTextAlignment(.center).frame(maxWidth: 420)
                            .padding(.top, 8)
                        Button {
                            onDemo()
                        } label: {
                            Label("Beispiel ansehen", systemImage: "sparkles")
                        }
                        .buttonStyle(.bordered)
                    }
                }
            }
            .padding()
        }
        .ignoresSafeArea()
        // Fehler beim Entsperren auch ansagen (kein Personenbezug)
        .onChange(of: lock.error) {
            if let e = lock.error { AccessibilityNotification.Announcement(e).post() }
        }
    }
}

// MARK: - Abdeckung in eigenem Fenster (Sicherheitsprüfung 14.12.2026, H1)

/// Abdeckung bei Sperre und beim Verlassen der App in einem eigenen Fenster über allem.
/// Vorher lag `LockCover` als Overlay in `RootView` und damit unter Blättern, Dialogen, Popovers
/// und dem Teilen-Blatt: Die blieben bedienbar und standen im Vorschaubild des App-Umschalters.
/// Je Fenster-Szene ein Fenster auf Stufe `.alert + 1`, sichtbar solange gesperrt oder die Szene
/// nicht aktiv ist. Ein- und Ausblenden geschieht direkt in den Szenen-Meldungen, nicht erst im
/// nächsten SwiftUI-Durchlauf, damit beim Verlassen und Zurückkehren kein Bild ohne Abdeckung entsteht (L2).
@MainActor
final class CoverWindows {
    private var lock: AppLock?
    private var model: AppModel?
    /// Je Szene Fenster und Aktiv-Zustand; geschlossene Szenen fallen heraus
    private let covers = NSMapTable<UIWindowScene, LockCoverEntry>.weakToStrongObjects()
    private let observers = ObserverBag()

    /// Die Sperre verlangt Abdeckung. Ohne Gerätecode bleibt nur das erfundene Beispiel offen.
    private var lockCovers: Bool {
        guard let lock, let model else { return true }
        return lock.locked && !(model.isDemo && lock.passcodeMissing)
    }

    /// Einmal beim ersten Erscheinen der App (`NoKuSApp`); danach nur noch `update()`.
    func start(lock: AppLock, model: AppModel) {
        guard self.lock == nil else { update(); return }
        self.lock = lock
        self.model = model
        let center = NotificationCenter.default
        let names: [Notification.Name] = [
            UIScene.willConnectNotification,
            UIScene.didActivateNotification,
            UIScene.willDeactivateNotification,
            UIScene.didEnterBackgroundNotification,
            UIScene.willEnterForegroundNotification,
            UIScene.didDisconnectNotification,
        ]
        for name in names {
            observers.tokens.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
                let scene = note.object as? UIWindowScene
                let noteName = note.name
                MainActor.assumeIsolated { self?.sceneChanged(noteName, scene) }
            })
        }
        update()
    }

    /// Nach Änderungen an Sperre oder Beispiel (aus `NoKuSApp`): alle Szenen neu setzen
    func update() {
        for scene in UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }) {
            _ = entry(for: scene)
            apply(scene)
        }
    }

    private func sceneChanged(_ name: Notification.Name, _ scene: UIWindowScene?) {
        guard let scene else { return }
        if name == UIScene.didDisconnectNotification {
            covers.object(forKey: scene)?.window.isHidden = true
            covers.removeObject(forKey: scene)
            return
        }
        if name == UIScene.willEnterForegroundNotification {
            // Sperre entscheiden, bevor die Szene aktiv wird (L2)
            lock?.relockIfDue()
        }
        if let e = entry(for: scene) {
            if name == UIScene.didActivateNotification {
                e.state.active = true
            } else if name != UIScene.willConnectNotification {
                e.state.active = false
            }
        }
        apply(scene)
    }

    private func entry(for scene: UIWindowScene) -> LockCoverEntry? {
        if let e = covers.object(forKey: scene) { return e }
        guard let lock, let model else { return nil }
        let state = LockCoverState(active: scene.activationState == .foregroundActive)
        let window = LockCoverWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        let host = UIHostingController(rootView: LockCoverContent(lock: lock, model: model, state: state))
        // Deckend, auch bevor SwiftUI das erste Mal gezeichnet hat
        host.view.backgroundColor = .systemBackground
        // VoiceOver bleibt in der Abdeckung (L1)
        host.view.accessibilityViewIsModal = true
        window.rootViewController = host
        window.isHidden = true
        let e = LockCoverEntry(window: window, state: state)
        covers.setObject(e, forKey: scene)
        return e
    }

    private func apply(_ scene: UIWindowScene) {
        guard let e = covers.object(forKey: scene) else { return }
        let locked = lockCovers
        let show = locked || !e.state.active
        if show && locked {
            // Keine Tastatur über der Sperre: Eingaben in Blättern darunter beenden (L1)
            for w in scene.windows where w !== e.window { w.endEditing(true) }
        }
        if show == !e.window.isHidden { return }
        e.window.isHidden = !show
    }
}

/// Fenster der Abdeckung: wird nie Schlüsselfenster, Tastatur und Fokus bleiben bei der App.
final class LockCoverWindow: UIWindow {
    override var canBecomeKey: Bool { false }
}

/// Aktiv-Zustand einer Szene für die Abdeckung (Entsperren-Knopf nur in der aktiven Szene)
@MainActor
@Observable
final class LockCoverState {
    var active: Bool
    init(active: Bool) { self.active = active }
}

final class LockCoverEntry {
    let window: UIWindow
    let state: LockCoverState
    init(window: UIWindow, state: LockCoverState) {
        self.window = window
        self.state = state
    }
}

/// Inhalt des Abdeckfensters: dieselbe `LockCover` wie bisher, mit Entsperren und Beispiel.
private struct LockCoverContent: View {
    let lock: AppLock
    let model: AppModel
    let state: LockCoverState

    var body: some View {
        LockCover(lock: lock, showUnlock: lock.locked && state.active,
                  onDemo: { Task { await model.startDemo() } })
    }
}
