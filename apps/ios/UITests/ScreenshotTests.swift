import UIKit
import XCTest

/// Bildschirmfotos für den App Store (iPad 13", quer; iPhone 6,9", hoch). Läuft nur über das Schema
/// „NoKuSScreenshots“ im Workflow `screenshots.yml`, nicht bei den normalen Tests.
/// Die App startet mit `-screenshots` im Simulator direkt im erfundenen Beispiel, ohne Sperre.
final class ScreenshotTests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() {
        // Ein fehlender Bildschirm soll die übrigen nicht verhindern
        continueAfterFailure = true
    }

    @MainActor
    func testStoreScreenshots() {
        if UIDevice.current.userInterfaceIdiom == .phone {
            phoneScreenshots()
            return
        }
        XCUIDevice.shared.orientation = .landscapeLeft
        app = XCUIApplication()
        app.launchArguments = ["-screenshots", "-AppleLanguages", "(de)", "-AppleLocale", "de_DE"]
        app.launchEnvironment["TZ"] = "Europe/Berlin"
        app.launch()

        let course9b = element("sidebar.course.9b Deutsch")
        guard course9b.waitForExistence(timeout: 240) else {
            shot("00-Fehler-Start")
            XCTFail("Beispiel wurde nicht geladen")
            return
        }
        pause()
        shot("01-Stunden")

        // Erst alles über die Seitenleiste; eine geöffnete Stunde blendet sie aus (detailOnly).
        // Notenbuch 9b mit Bereichen, dann „So wurde gerechnet“
        if tap(course9b, "9b Deutsch") {
            pause()
            shot("04-Notenbuch")
            if tap(app.buttons["gradebook.proposal"].firstMatch, "Vorschlag") {
                pause()
                shot("05-Rechenweg")
                closeSheet()
            }
        }

        // Oberstufe mit Punkten
        if tap(element("sidebar.course.Q1 Deutsch G3"), "Q1") {
            pause()
            shot("06-Notenbuch-Oberstufe")
        }

        // Offen
        if tap(element("sidebar.open"), "Offen") {
            pause()
            shot("07-Offen")
        }

        // Woche, danach zurück zum Tag
        if tap(element("sidebar.today"), "Stunden"), tap(app.buttons["Woche"].firstMatch, "Woche") {
            pause()
            shot("08-Woche")
            tap(app.buttons["Tag"].firstMatch, "Tag")
            pause()
        }

        // Zuletzt: Stunde öffnen (Liste), dann Sitzplan
        if tap(app.buttons["lesson.row"].firstMatch, "Stunde") {
            pause()
            shot("02-Stunde")
            if tap(app.buttons["Sitzplan"].firstMatch, "Sitzplan") {
                pause()
                shot("03-Sitzplan")
            }
        }
    }

    /// iPhone (6,9", hoch): Die Seitenleiste ist eine eigene Seite; jede Ansicht wird von dort
    /// geöffnet und danach mit „Zurück“ verlassen. Ohne Wochenraster (gibt es am iPhone nicht).
    ///
    /// Die Notenbücher kommen zuletzt und je mit frischem Start: Jede Abfrage bei offenem Notenbuch
    /// lief am 20. und 21.12.2026 in Timeouts. Die App öffnet sie deshalb selbst (`ScreenshotMode`),
    /// der Test wartet nur und fotografiert.
    @MainActor
    private func phoneScreenshots() {
        XCUIDevice.shared.orientation = .portrait
        guard launchPhone(["SCREENSHOT_FULL_DAY": "1"]) else { return }
        let lessonRow = app.buttons["lesson.row"].firstMatch

        // Stunden des Tages
        if !lessonRow.exists { tap(element("sidebar.today"), "Stunden") }
        if lessonRow.waitForExistence(timeout: 30) {
            pause()
            shot("01-Stunden")
        }

        // Offen
        if openFromSidebar("sidebar.open", "Offen") {
            pause()
            shot("07-Offen")
        }

        // Stunde öffnen (Liste), dann Sitzplan
        if openFromSidebar("sidebar.today", "Stunden"), tap(lessonRow, "Stunde") {
            pause()
            shot("02-Stunde")
            if tap(app.buttons["Sitzplan"].firstMatch, "Sitzplan") {
                pause()
                shot("03-Sitzplan")
            }
        }

        // Notenbuch 9b, „So wurde gerechnet“, Oberstufe mit Punkten
        shotAfterStart("04-Notenbuch", ["SCREENSHOT_COURSE": "9b Deutsch"])
        shotAfterStart("05-Rechenweg", ["SCREENSHOT_COURSE": "9b Deutsch", "SCREENSHOT_EXPLAIN": "1"])
        shotAfterStart("06-Notenbuch-Oberstufe", ["SCREENSHOT_COURSE": "Q1 Deutsch G3"])
    }

    /// Frisch starten, feste Zeit warten (Beispiel anlegen, Ansicht aufbauen), fotografieren –
    /// ohne Abfrage. Ob das Bild stimmt, zeigt erst die Durchsicht.
    @MainActor
    private func shotAfterStart(_ name: String, _ environment: [String: String]) {
        launch(environment)
        Thread.sleep(forTimeInterval: 40)
        shot(name)
    }

    @MainActor
    private func launch(_ environment: [String: String]) {
        app = XCUIApplication()
        app.launchArguments = ["-screenshots", "-AppleLanguages", "(de)", "-AppleLocale", "de_DE"]
        app.launchEnvironment["TZ"] = "Europe/Berlin"
        for (key, value) in environment { app.launchEnvironment[key] = value }
        app.launch()
    }

    /// Startet die App (neu) im Beispiel; je nach Startzustand erscheint zuerst die Seitenleiste
    /// oder schon die Tagesliste.
    @MainActor
    private func launchPhone(_ environment: [String: String]) -> Bool {
        launch(environment)

        let course = element("sidebar.course.9b Deutsch")
        let lessonRow = app.buttons["lesson.row"].firstMatch
        let deadline = Date.now.addingTimeInterval(240)
        while !course.exists && !lessonRow.exists && Date.now < deadline {
            Thread.sleep(forTimeInterval: 1)
        }
        guard course.exists || lessonRow.exists else {
            shot("00-Fehler-Start")
            XCTFail("Beispiel wurde nicht geladen")
            return false
        }
        pause()
        return true
    }

    /// iPhone: zurück zur Seitenleiste (falls nötig) und dort einen Eintrag antippen.
    @discardableResult
    private func openFromSidebar(_ id: String, _ what: String) -> Bool {
        let e = element(id)
        if !(e.exists && e.isHittable) {
            backToSidebar()
        }
        return tap(e, what)
    }

    private func backToSidebar() {
        for label in ["NoKuS", "Zurück", "Back"] {
            let b = app.navigationBars.buttons[label].firstMatch
            if b.exists {
                b.tap()
                pause()
                return
            }
        }
        // Rückgriff: vom linken Rand wischen
        let start = app.coordinate(withNormalizedOffset: CGVector(dx: 0.01, dy: 0.5))
        start.press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5)))
        pause()
    }

    // MARK: Hilfen

    /// Mittelpunkt des Elements liegt im Fenster (sicherer als `isHittable`, das bei Elementen
    /// außerhalb des Bildschirms den Test abbricht)
    private func onScreen(_ e: XCUIElement) -> Bool {
        let f = e.frame
        return !f.isEmpty && app.frame.contains(CGPoint(x: f.midX, y: f.midY))
    }

    private func element(_ id: String) -> XCUIElement {
        app.descendants(matching: .any)[id].firstMatch
    }

    @discardableResult
    private func tap(_ e: XCUIElement, _ what: String) -> Bool {
        guard e.waitForExistence(timeout: 15) else {
            XCTFail("nicht gefunden: \(what)")
            return false
        }
        // Außerhalb des Bildschirms nicht tippen: `isHittable` bräche den ganzen Test ab
        guard onScreen(e) else {
            XCTFail("nicht sichtbar: \(what)")
            return false
        }
        // In der Seitenleiste hängt das Kennzeichen teils am Symbol der Zeile, das nicht „hittable“ ist
        if e.isHittable {
            e.tap()
        } else {
            e.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        }
        return true
    }

    private func pause() {
        // Animationen und Nachladen abwarten
        Thread.sleep(forTimeInterval: 4)
    }

    private func closeSheet() {
        let done = app.buttons["Fertig"].firstMatch
        if done.waitForExistence(timeout: 3) {
            done.tap()
        } else {
            app.swipeDown(velocity: .fast)
        }
        pause()
    }

    private func shot(_ name: String) {
        let a = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
    }
}
