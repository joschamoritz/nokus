import XCTest

/// Bildschirmfotos für den App Store (iPad 13", quer). Läuft nur über das Schema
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
        XCUIDevice.shared.orientation = .landscapeLeft
        app = XCUIApplication()
        app.launchArguments = ["-screenshots", "-AppleLanguages", "(de)", "-AppleLocale", "de_DE"]
        app.launch()

        let course9b = element("sidebar.course.9b Deutsch")
        guard course9b.waitForExistence(timeout: 90) else {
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

    // MARK: Hilfen

    private func element(_ id: String) -> XCUIElement {
        app.descendants(matching: .any)[id].firstMatch
    }

    @discardableResult
    private func tap(_ e: XCUIElement, _ what: String) -> Bool {
        guard e.waitForExistence(timeout: 15) else {
            XCTFail("nicht gefunden: \(what)")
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
        Thread.sleep(forTimeInterval: 2.5)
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
