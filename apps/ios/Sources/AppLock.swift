import LocalAuthentication
import Observation
import SwiftUI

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

    func becameActive() {
        if let t = backgroundAt, Self.lockRequired(since: t) {
            locked = true
        }
        backgroundAt = nil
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
    }
}
