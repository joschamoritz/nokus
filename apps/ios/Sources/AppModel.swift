import Foundation
import SwiftUI
import Observation

/// Zentraler Zustand der App: öffnet die verschlüsselte Datenbank und hält das aktuelle Schuljahr.
@MainActor
@Observable
final class AppModel {
    enum Phase {
        case loading
        case failed(String)
        case setup
        case ready
    }

    private(set) var phase: Phase = .loading
    private(set) var store: NokusStore?
    private(set) var schoolYear: SchoolYearInfo?
    /// Alle Schuljahre (nach Beginn) und das laufende (ohne Wahl der Lehrkraft)
    private(set) var schoolYears: [SchoolYearInfo] = []
    private(set) var runningSchoolYearId: String?
    /// Gewähltes Schuljahr dieses Geräts; leer = immer das laufende
    static let selectedYearKey = "selectedSchoolYear"
    private(set) var courses: [CourseInfo] = []
    private(set) var status: StoreStatus?
    /// Sichtschutz von Hand (gilt in Übersicht, Stunde und Notenbuch)
    var privacyManual = false
    /// Erkennt geteilten Bildschirm (Spiegelung, Aufnahme, externer Bildschirm). Genau eine Instanz
    /// für die ganze App; die Ansichten lesen sie über `app.privacy` (M3, keine Beobachter je Ansicht).
    let privacy = PrivacyMonitor()
    /// Sichtschutz an: von Hand oder weil der Bildschirm geteilt wird
    var privacyOn: Bool { privacyManual || privacy.screenShared }
    /// Letzte Fehlermeldung für einen Hinweis in der Oberfläche
    var message: String?
    /// Obsidian-Ordner wird gerade im Hintergrund gelesen (nicht doppelt starten)
    var obsidianReading = false
    /// Einrichtung abgeschlossen, auch wenn der Stundenplan noch fehlt („Später einrichten“)
    static let setupFinishedKey = "setupFinished"
    /// Einrichtung über ein anderes Gerät: Abgleich schon vor dem ersten eigenen Schuljahr erlaubt
    var joiningDevice = false

    let coreVersion = NoKuS.coreVersion()

    /// Die echte Datenbank darf geöffnet werden: erst nach dem ersten erfolgreichen Entsperren
    /// (Sicherheitsprüfung 14.12.2026, B1). Vorher bleibt sie zu, auch wenn das Entsperren scheitert.
    private(set) var storeAllowed = false

    /// Nach dem ersten erfolgreichen Entsperren: Datenbank öffnen. Ein offenes Beispiel
    /// (ohne Gerätecode gestartet) bleibt offen; „Beispiel beenden“ öffnet dann die echten Daten.
    func unlocked() {
        guard !storeAllowed else { return }
        storeAllowed = true
        if !isDemo { load() }
    }

    func load() {
        // Ein liegengebliebenes Beispiel (App im Beispiel beendet) wegräumen
        isDemo = false
        try? StorageLocation.deleteDemo()
        // Ohne Entsperren bleibt die echte Datenbank zu (B1)
        guard storeAllowed else {
            store = nil
            phase = .loading
            return
        }
        // Zur Seite gelegte Datenbanken (Startfehler) nach der Frist löschen
        StorageLocation.purgeSetAside(olderThanDays: StorageLocation.setAsideDays)
        // Exporte von früher (z. B. nach einem Absturz) nicht im temporären Ordner liegen lassen
        Export.purgeTemp()
        do {
            let key = try KeyStore.dataKey(length: Int(keyLength()))
            let url = try StorageLocation.databaseURL()
            let store = try NokusStore.open(path: url.path, key: key)
            // Einmal am Tag prüfen, wöchentlich eine Kopie (H3). Beschädigt: nicht weiterarbeiten,
            // der Startbildschirm bietet die Rettung an
            _ = try store.dailyCheck()
            // Name für andere Geräte beim Koppeln („iPad“ oder „iPhone“)
            try? store.setDeviceName(name: Device.name)
            self.store = store
            reload()
        } catch {
            phase = .failed(error.localizedDescription)
        }
    }

    /// Liest Schuljahr, Lerngruppen und Status neu.
    func reload() {
        guard let store else { return }
        do {
            let today = ISODay.string(.now)
            // Im Beispiel gilt die Wahl aus den echten Daten nicht
            let preferred = isDemo ? nil : UserDefaults.standard.string(forKey: Self.selectedYearKey)
            schoolYears = try store.schoolYears()
            runningSchoolYearId = try store.currentSchoolYear(today: today, preferred: nil)?.id
            // Ist das gewählte Jahr inzwischen das laufende, die Wahl vergessen: Sonst bliebe
            // das Gerät dort stehen, wenn das nächste Schuljahr beginnt.
            if let p = preferred, p == runningSchoolYearId {
                UserDefaults.standard.removeObject(forKey: Self.selectedYearKey)
            }
            schoolYear = try store.currentSchoolYear(today: today, preferred: preferred)
            if let y = schoolYear {
                courses = try store.courses(schoolYearId: y.id)
                // Eine laufende Einrichtung nicht beenden, nur weil schon Lerngruppen da sind.
                if case .setup = phase {} else {
                    let finished = UserDefaults.standard.bool(forKey: Self.setupFinishedKey)
                    phase = courses.isEmpty && !finished ? .setup : .ready
                }
            } else {
                courses = []
                phase = .setup
            }
            status = try store.status()
            if isDemo {
                // Im Beispiel nichts aus den echten App-Einstellungen übernehmen
                var map: [String: Int] = [:]
                for c in try store.subjectColors() { map[c.subject] = Int(c.palette) }
                subjectColors = map
                webUntisLink = ""
            } else {
                try loadSubjectColors(store)
                try migrateWebUntisLink(store)
            }
            retentionDue = try store.retentionOverview(today: ISODay.string(.now))
                .filter(\.due).reduce(0) { $0 + Int($1.persons) }
            refreshOpen()
        } catch {
            message = error.localizedDescription
        }
    }

    func finishSetup() {
        reload()
        if schoolYear != nil {
            UserDefaults.standard.set(true, forKey: Self.setupFinishedKey)
            if case .setup = phase, !isDemo { setupJustFinished = true }
            phase = .ready
        }
    }

    /// Einmal im Leben der App: Nach der Einrichtung baut sich die Marke kurz auf.
    var setupJustFinished = false

    // MARK: Schuljahre

    /// Ein anderes Schuljahr als das laufende ist geöffnet (zum Nachsehen oder Vorbereiten).
    var viewingOtherYear: Bool {
        guard let y = schoolYear, let r = runningSchoolYearId else { return false }
        return y.id != r
    }

    /// Schuljahr wählen; `nil` = immer das laufende.
    func selectSchoolYear(_ id: String?) {
        if let id, id != runningSchoolYearId {
            UserDefaults.standard.set(id, forKey: Self.selectedYearKey)
        } else {
            UserDefaults.standard.removeObject(forKey: Self.selectedYearKey)
        }
        reload()
        // Ansichten mit eigenem Zwischenstand (Stunden, Notenbuch) neu laden lassen
        syncGeneration += 1
    }

    /// Das Schuljahr ist vorbei (letzter Tag vor heute).
    func isPast(_ y: SchoolYearInfo) -> Bool {
        y.end < ISODay.string(.now)
    }

    /// Ein Tag innerhalb des geöffneten Schuljahres: heute, sonst sein erster bzw. letzter Tag.
    /// Für Mitgliederlisten und den Starttag der Stundenansicht.
    var yearDay: Date {
        guard let y = schoolYear,
              let start = ISODay.date(y.start), let end = ISODay.date(y.end) else { return .now }
        let today = Calendar.current.startOfDay(for: .now)
        if today < start { return start }
        if today > end { return end }
        return .now
    }

    // MARK: Getrennt eingerichtet

    /// Ein gekoppeltes Gerät wurde getrennt eingerichtet; der Kern hat nichts übernommen.
    /// Enthält die Meldung des Kerns (ohne Namen).
    var separateSetup: String?
    /// In dieser Sitzung mit „Später“ weggeklickt: Der Takt meldet es sonst jede Minute neu.
    var separateSetupDismissed = false
    /// Abgleich angehalten, weil ein Gerät eine ältere Fassung von NoKuS hat (Meldung des Kerns,
    /// sagt, welches Gerät zu aktualisieren ist)
    var versionStop: String?
    /// In dieser Sitzung weggeklickt
    var versionStopDismissed = false
    /// Nach „Daten vom anderen Gerät übernehmen“: Die Einrichtung öffnet gleich das Koppeln.
    var startJoining = false

    /// Dieses Gerät leeren und die Daten eines anderen übernehmen (nach Bestätigung).
    func joinOtherDevice() {
        resetAll()
        guard case .setup = phase else { return }
        joiningDevice = true
        startJoining = true
    }

    /// Startfehler: Datenbank zur Seite legen (nicht löschen) und leer neu beginnen. Der Schlüssel
    /// bleibt, damit die zur Seite gelegte Datenbank lesbar bleibt; neu angelegt wird er nur, wenn
    /// er fehlt. Ist der Schlüsselbund nur gesperrt, bricht der Vorgang ab, ohne etwas zu ändern.
    func startFresh() {
        guard !isDemo else { return }
        do {
            _ = try KeyStore.dataKey(length: Int(keyLength()))
        } catch {
            phase = .failed(error.localizedDescription)
            return
        }
        store = nil
        do {
            try StorageLocation.setAside()
            UserDefaults.standard.removeObject(forKey: Self.setupFinishedKey)
            UserDefaults.standard.removeObject(forKey: Self.selectedYearKey)
        } catch {
            phase = .failed("Neu beginnen fehlgeschlagen: \(error.localizedDescription)")
            return
        }
        phase = .loading
        load()
    }

    /// Zeitpunkt der jüngsten automatischen Wochenkopie auf diesem Gerät, für den Startbildschirm.
    var latestAutoCopy: Date? {
        guard let db = try? StorageLocation.databaseURL(),
              let stamp = NoKuS.latestAutoCopy(dbPath: db.path) else { return nil }
        return Date(timeIntervalSince1970: TimeInterval(stamp))
    }

    /// Startfehler: die jüngste lesbare Wochenkopie übernehmen (H3). Der bisherige Stand wird zur
    /// Seite gelegt, nicht gelöscht. Danach ist das Gerät neu wie nach einer Sicherung.
    func restoreAutoCopy() {
        guard !isDemo else { return }
        do {
            let key = try KeyStore.dataKey(length: Int(keyLength()))
            let db = try StorageLocation.databaseURL()
            store = nil // Datenbank schließen, bevor sie ersetzt wird
            _ = try NoKuS.restoreAutoCopy(dbPath: db.path, key: key)
            deviations = []
            lastCalendar = nil
            lastSync = nil
            phase = .loading
            load()
        } catch {
            phase = .failed("Zurückholen fehlgeschlagen: \(error.localizedDescription)")
        }
    }

    /// „Alles löschen“: Datenbank und Schlüssel entfernen, danach leer neu starten.
    func resetAll() {
        // Im Beispiel würde das die echten Daten treffen
        guard !isDemo else { return }
        store = nil
        deviations = []
        lastCalendar = nil
        lastSync = nil
        pcConflicts = []
        schoolYear = nil
        courses = []
        status = nil
        phase = .loading
        // Vor `reset()` merken: Pakete in iCloud gehören mit zu „alles“ (D2, 20.12.2026)
        let cloudKitWasOn = CloudKitSync.enabled
        do {
            try StorageLocation.deleteAll()
            try KeyStore.delete()
            UserDefaults.standard.removeObject(forKey: "webuntisLink")
            UserDefaults.standard.removeObject(forKey: "subjectColors")
            UserDefaults.standard.removeObject(forKey: SyncMode.key)
            UserDefaults.standard.removeObject(forKey: Self.setupFinishedKey)
            UserDefaults.standard.removeObject(forKey: Self.selectedYearKey)
            SyncFolder.clear()
            PendingHello.all = [:]
            CloudKitSync.reset()
            if cloudKitWasOn {
                // Ohne Netz bleibt nur Chiffrat ohne Schlüssel liegen; die Datenschutzerklärung
                // nennt den Weg über die iOS-Einstellungen.
                Task { _ = await CloudKitSync.removeFromCloud() }
            }
            try? FileManager.default.removeItem(at: SyncPaths.snapshot())
            subjectColors = [:]
        } catch {
            phase = .failed("Löschen fehlgeschlagen: \(error.localizedDescription)")
            return
        }
        separateSetup = nil
        separateSetupDismissed = false
        load()
    }

    // MARK: Beispiel

    /// Das erfundene Beispiel ist geöffnet (eigene Datenbank, echte Daten bleiben unberührt).
    private(set) var isDemo = false
    /// Das Beispiel wird gerade angelegt (Hinweis statt „Datenbank wird geöffnet“).
    private(set) var preparingDemo = false

    /// „Beispiel ansehen“: legt das Beispiel frisch zum heutigen Datum an und öffnet es.
    /// Die echte Datenbank wird nur geschlossen, nicht verändert.
    func startDemo() async {
        store = nil
        deviations = []
        lastCalendar = nil
        lastSync = nil
        pcConflicts = []
        privacyManual = false
        preparingDemo = true
        phase = .loading
        defer { preparingDemo = false }
        // der Oberfläche Zeit geben, „Beispiel wird vorbereitet“ zu zeigen
        try? await Task.sleep(for: .milliseconds(100))
        do {
            try StorageLocation.deleteDemo()
            let url = try StorageLocation.demoURL()
            let key = try KeyStore.randomKey(length: Int(keyLength()))
            let demo = try NokusStore.open(path: url.path, key: key)
            try demo.buildDemo(today: ISODay.string(.now))
            isDemo = true
            store = demo
            reload()
        } catch {
            load()
            message = "Das Beispiel ließ sich nicht anlegen: \(error.localizedDescription)"
        }
    }

    /// „Beispiel beenden“: Beispiel wegwerfen und die echten Daten öffnen
    /// (ohne Schuljahr startet die Einrichtung).
    func endDemo() {
        store = nil
        deviations = []
        lastCalendar = nil
        lastSync = nil
        pcConflicts = []
        schoolYear = nil
        courses = []
        privacyManual = false
        phase = .loading
        load()
    }

    /// Führt eine Aktion am Speicher aus und meldet Fehler als Hinweis.
    @discardableResult
    func perform<T>(_ action: (NokusStore) throws -> T) -> T? {
        guard let store else { return nil }
        do {
            let result = try action(store)
            message = nil
            return result
        } catch {
            message = error.localizedDescription
            return nil
        }
    }

    // MARK: Sicherung

    /// Letzte abgelegte Sicherung dieses Geräts („JJJJ-MM-TT“), nil = noch keine
    var lastBackup: String? {
        _ = backupGeneration
        return isDemo ? nil : (try? store?.lastBackup()) ?? nil
    }
    private var backupGeneration = 0

    /// Sicherung über „Sichern unter …“ abgelegt
    func backupSaved() {
        perform { try $0.backupSaved(today: ISODay.string(.now)) }
        backupGeneration += 1
    }

    /// Keine Sicherung oder die letzte ist älter als 30 Tage
    var backupDue: Bool {
        guard !isDemo, !courses.isEmpty else { return false }
        guard let last = lastBackup.flatMap(ISODay.date) else { return true }
        return Date.now.timeIntervalSince(last) > 30 * 86400
    }

    /// Schreibt eine mit Passwort verschlüsselte Sicherung in einen temporären Ordner.
    func exportBackup(password: String) -> URL? {
        let name = "NoKuS-Sicherung \(ISODay.string(.now)).nokus-backup"
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(name)
        try? FileManager.default.removeItem(at: url)
        guard perform({ try $0.exportBackup(path: url.path, password: password) }) != nil else { return nil }
        Export.protect(url)
        return url
    }

    /// Datei vor App: alles als CSV und Markdown in einer ZIP mit AES-256, im temporären Ordner.
    func exportArchive(password: String) -> URL? {
        let name = "NoKuS-Export \(ISODay.string(.now)).zip"
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(name)
        try? FileManager.default.removeItem(at: url)
        guard perform({
            try $0.exportArchive(path: url.path, password: password, today: ISODay.string(.now))
        }) != nil else { return nil }
        Export.protect(url)
        return url
    }

    /// Ersetzt alle Daten auf diesem Gerät durch die Sicherung.
    func restoreBackup(from picked: URL, password: String) -> Bool {
        guard !isDemo else {
            message = "Im Beispiel ist das Wiederherstellen gesperrt. Beende zuerst das Beispiel."
            return false
        }
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("restore.nokus-backup")
        defer { try? FileManager.default.removeItem(at: tmp) }
        do {
            try? FileManager.default.removeItem(at: tmp)
            let scoped = picked.startAccessingSecurityScopedResource()
            defer { if scoped { picked.stopAccessingSecurityScopedResource() } }
            try FileManager.default.copyItem(at: picked, to: tmp)
            // Fehlt der Schlüssel, wird ein neuer angelegt. Ist der Schlüsselbund nur gesperrt,
            // bricht das Zurückholen ab: Den Schlüssel zu ersetzen, machte die bisherige
            // Datenbank unlesbar, auch wenn das Passwort der Sicherung danach falsch ist.
            let key = try KeyStore.dataKey(length: Int(keyLength()))
            let db = try StorageLocation.databaseURL()
            store = nil // Datenbank schließen, bevor sie ersetzt wird
            try NoKuS.restoreBackup(backupPath: tmp.path, password: password, targetPath: db.path, key: key)
            deviations = []
            lastCalendar = nil
            lastSync = nil
            phase = .loading
            load()
            return true
        } catch {
            if store == nil { load() }
            message = error.localizedDescription
            return false
        }
    }

    // MARK: Abgleich mit PC, iPad und iPhone (Zustand; Abläufe in SyncSettings.swift)

    /// Offene Einträge „Bitte entscheiden“ und Hinweise aus dem Abgleich
    var pcConflicts: [ConflictRecord] = []
    var pcSyncRunning = false
    /// Ergebnis oder Fehler des letzten Abgleichs
    var pcSyncInfo: String?
    var pcSyncLast: Date?
    /// Zählt hoch, wenn ein Abgleich etwas übernommen hat (offene Ansichten laden dann neu)
    var syncGeneration = 0
    /// Takt des automatischen Abgleichs, solange die App vorn ist
    @ObservationIgnored var autoSyncTask: Task<Void, Never>?
    /// Stand von Datenbank und Ordner nach dem letzten Abgleich (für den Takt)
    @ObservationIgnored var syncSeenStamp: SyncStampRecord?
    /// Letzter Versuch des Takts (auch erfolglos), damit Fehler nicht alle 5 Sekunden kommen
    @ObservationIgnored var syncLastTry: Date?

    /// Stand vor dem letzten Abgleich zurückholen und den Abgleich ausschalten.
    func restorePcSyncSnapshot() -> Bool {
        do {
            let key = try KeyStore.dataKey(length: Int(keyLength()))
            let db = try StorageLocation.databaseURL()
            let snap = try SyncPaths.snapshot()
            guard FileManager.default.fileExists(atPath: snap.path) else {
                message = "Es gibt noch keinen Stand vor einem Abgleich."
                return false
            }
            store = nil // Datenbank schließen, bevor sie ersetzt wird
            try NoKuS.restoreSyncSnapshot(dbPath: db.path, snapshotPath: snap.path, key: key)
            UserDefaults.standard.set(SyncMode.off.rawValue, forKey: SyncMode.key)
            // Auch iCloud anhalten: sonst kämen die eben verworfenen Änderungen sofort wieder
            UserDefaults.standard.set(false, forKey: CloudKitSync.enabledKey)
            pcConflicts = []
            phase = .loading
            load()
            return true
        } catch {
            if store == nil { load() }
            message = error.localizedDescription
            return false
        }
    }

    // MARK: Lerngruppen: Reihenfolge, Personenzahl, Fächerfarben

    /// Lerngruppen in natürlicher Reihenfolge (6e, 8a, … 10d, EF, Q1, Q2)
    var sortedCourses: [CourseInfo] { CourseName.sorted(courses) }

    /// Fach → Index in `SubjectPalette` (in der Datenbank, wird mit dem PC abgeglichen)
    private(set) var subjectColors: [String: Int] = [:]

    func color(forCourse label: String) -> Color? {
        subjectColors[CourseName.subject(label)].map(SubjectPalette.color)
    }

    func setColor(_ index: Int?, forSubject subject: String) {
        if perform({ try $0.setSubjectColor(subject: subject, palette: index.map(Int64.init)) }) != nil {
            subjectColors[subject] = index
        }
    }

    /// Farben aus der Datenbank lesen; ältere Fassungen hatten sie in den App-Einstellungen.
    private func loadSubjectColors(_ store: NokusStore) throws {
        var map: [String: Int] = [:]
        for c in try store.subjectColors() { map[c.subject] = Int(c.palette) }
        let old = SubjectPalette.loadLegacy()
        if map.isEmpty, !old.isEmpty {
            for (subject, index) in old {
                try store.setSubjectColor(subject: subject, palette: Int64(index))
            }
            map = old
        }
        SubjectPalette.clearLegacy()
        subjectColors = map
    }

    /// Personen, deren Löschfrist erreicht ist (§ 9 Abs. 2 VO-DV I)
    private(set) var retentionDue = 0
    /// Zählt Änderungen an Stunden außerhalb der Stundenansicht (Schnellaktionen)
    var lessonsChanged = 0

    // MARK: „Offen“ (20 Konzept/Offen.md) mit der Abschluss-Prüfliste

    /// Fristen, Halbjahresabschluss, Nachschreiben, Stunden ohne Eintrag, Kursbuch fehlt
    private(set) var openOverview: OpenOverviewInfo?
    var openCount: Int { Int(openOverview?.open ?? 0) }
    /// Kursbuch in NoKuS führen (Thema von Hand, „Kursbuch fehlt“ unter „Offen“)
    private(set) var courseBookOn = false

    /// Sprungziel aus „Offen“: das Notenbuch öffnet Halbjahr und passende Stelle.
    struct ClosingTarget {
        let course: String
        let half: UInt8
        /// 0 = Halbjahr, 1/2 = Quartal darin
        var part: UInt8 = 0
        let kind: String
    }
    var closingTarget: ClosingTarget?
    /// Hochzählen wechselt in der Seitenleiste zu „Offen“ (z. B. aus der Fristenzeile unter „Stunden“).
    var showOpenRequest = 0
    /// Stunde aus „Offen“ öffnen: „Stunden“ springt an den Tag und öffnet sie.
    struct LessonTarget: Equatable {
        let lesson: String
        let date: String
    }
    var openLessonRequest: LessonTarget?

    /// Modul „Pseudonyme für Korrekturen“ (Dauerkürzel, Datenmodell 3a; Standard aus)
    private(set) var pseudonymsOn = false

    func setPseudonyms(_ on: Bool) {
        perform { try $0.setPseudonymsOn(on: on) }
        refreshOpen()
    }

    func refreshOpen() {
        courseBookOn = (try? store?.courseBookOn()) ?? false
        pseudonymsOn = (try? store?.pseudonymsOn()) ?? false
        guard let store, let y = schoolYear, !courses.isEmpty else {
            openOverview = nil
            return
        }
        do {
            openOverview = try store.openOverview(schoolYearId: y.id, today: ISODay.string(.now))
        } catch {
            // Nie still „nichts offen“: Der Fehler erscheint unter „Offen“
            openOverview = OpenOverviewInfo(
                deadlines: [], followUps: [], checklists: [], quarters: [], closing: [], makeups: [],
                unrecorded: [], courseBook: [], courseBookOn: false, open: 1,
                errors: ["„Offen“ ließ sich nicht berechnen: \(error.localizedDescription)"],
                setupHints: [])
        }
    }

    func setCourseBook(_ on: Bool) {
        perform { try $0.setCourseBookOn(on: on) }
        refreshOpen()
    }

    // MARK: WebUntis-Link (in der Datenbank, wird mit dem PC abgeglichen)

    private(set) var webUntisLink = ""

    func setWebUntisLink(_ link: String) {
        let clean = link.trimmingCharacters(in: .whitespacesAndNewlines)
        if perform({ try $0.setSetting(key: "webuntis_link", value: clean.isEmpty ? nil : clean) }) != nil {
            webUntisLink = clean
        }
    }

    /// Ältere Fassungen hatten den Link in den App-Einstellungen: einmal übernehmen.
    private func migrateWebUntisLink(_ store: NokusStore) throws {
        let old = UserDefaults.standard.string(forKey: "webuntisLink") ?? ""
        if try store.setting(key: "webuntis_link") == nil, !old.isEmpty {
            try store.setSetting(key: "webuntis_link", value: old)
        }
        UserDefaults.standard.removeObject(forKey: "webuntisLink")
        webUntisLink = try store.setting(key: "webuntis_link") ?? ""
    }

    var subjects: [String] {
        Array(Set(courses.map { CourseName.subject($0.label) })).sorted()
    }

    // MARK: WebUntis-Abgleich

    /// Abweichungen zwischen gespeicherten Stunden und WebUntis (neuester Abruf)
    private(set) var deviations: [DeviationInfo] = []
    private(set) var lastSync: Date?
    private(set) var syncing = false
    var syncError: String?

    /// Ruft den WebUntis-Kalender ab (höchstens einmal je Stunde, außer `force`) und gleicht ab.
    func syncWebUntis(force: Bool = false) async {
        guard case .ready = phase, store != nil, !syncing else { return }
        let link = webUntisLink
        guard !link.isEmpty else { return }
        if !force, let last = lastSync, Date.now.timeIntervalSince(last) < 3600 { return }
        syncing = true
        defer { syncing = false }
        do {
            let text = try await fetchCalendar(link)
            guard let store else { return }
            deviations = try store.checkWebuntis(icsText: text, today: ISODay.string(.now))
            lastCalendar = text
            lastSync = .now
            syncError = nil
        } catch {
            syncError = "WebUntis nicht erreichbar: \(error.localizedDescription)"
        }
    }

    /// Zuletzt abgerufener WebUntis-Kalender (nur im Arbeitsspeicher), damit die Abweichungen
    /// nach einem Geräteabgleich ohne neuen Abruf neu berechnet werden können.
    @ObservationIgnored private var lastCalendar: String?

    /// Abweichungen mit dem letzten Kalender neu berechnen: Nach einem Abgleich kann ein anderes
    /// Gerät sie schon bestätigt oder ausgeblendet haben (Gerätetest 14.12.2026: auf dem iPad
    /// bestätigt, auf dem iPhone bis zum nächsten stündlichen Abruf weiter angezeigt).
    func recheckWebUntis() {
        guard let text = lastCalendar, !syncing,
              let fresh = perform({ try $0.checkWebuntis(icsText: text, today: ISODay.string(.now)) })
        else { return }
        deviations = fresh
    }

    /// Abweichung bestätigen: Entfall übernehmen, Stunde wieder einplanen oder Raum übernehmen.
    func accept(_ d: DeviationInfo) {
        guard let lesson = d.lessonId else { return dismiss(d) }
        switch d.kind {
        case "missing": perform { try $0.setLessonStatus(lessonId: lesson, status: "cancelled", note: "laut WebUntis") }
        case "back": perform { try $0.setLessonStatus(lessonId: lesson, status: "planned", note: nil) }
        case "room": perform { try $0.setLessonRoom(lessonId: lesson, room: d.room) }
        default: break
        }
        deviations.removeAll { $0.key == d.key }
    }

    /// Abweichung ausblenden (bleibt dauerhaft ausgeblendet).
    func dismiss(_ d: DeviationInfo) {
        perform { try $0.dismissDeviation(key: d.key) }
        deviations.removeAll { $0.key == d.key }
    }

    /// Heute, solange heute noch Unterricht kommt; sonst der nächste Tag mit Unterricht (max. 3 Wochen).
    /// Ohne Angabe ab einem Tag im geöffneten Schuljahr (bei einem alten Jahr: sein letzter Tag).
    func nextTeachingDay(from start: Date? = nil) -> Date {
        let now = start ?? yearDay
        let c = Calendar.current.dateComponents([.hour, .minute], from: now)
        let nowHM = String(format: "%02d:%02d", c.hour ?? 0, c.minute ?? 0)
        for offset in 0..<21 {
            guard let d = Calendar.current.date(byAdding: .day, value: offset, to: now) else { break }
            let open = lessons(on: d).filter { $0.status != "cancelled" }
            if offset == 0 {
                if open.contains(where: { $0.end > nowHM }) { return d }
            } else if !open.isEmpty {
                return d
            }
        }
        return now
    }

    /// Stunde, die gerade läuft oder in den nächsten 10 Minuten beginnt (Startansicht).
    func currentLesson(at now: Date = .now) -> LessonInfo? {
        let hm: (Date) -> String = {
            let c = Calendar.current.dateComponents([.hour, .minute], from: $0)
            return String(format: "%02d:%02d", c.hour ?? 0, c.minute ?? 0)
        }
        let nowHM = hm(now)
        let soonHM = hm(now.addingTimeInterval(10 * 60))
        return lessons(on: now)
            .filter { $0.status != "cancelled" }
            .first { $0.start <= soonHM && $0.end > nowHM }
    }

    /// Nächste Stunde, die nicht entfällt: heute die nächste noch nicht beendete, sonst die erste
    /// am nächsten Unterrichtstag (Schnellzugriff „Laufende Stunde“, wenn gerade keine läuft).
    func nextLesson(at now: Date = .now) -> LessonInfo? {
        let day = nextTeachingDay()
        let c = Calendar.current.dateComponents([.hour, .minute], from: now)
        let nowHM = String(format: "%02d:%02d", c.hour ?? 0, c.minute ?? 0)
        let today = Calendar.current.isDate(day, inSameDayAs: now)
        return lessons(on: day)
            .filter { $0.status != "cancelled" }
            .first { !today || $0.end > nowHM }
    }

    func lessons(on day: Date) -> [LessonInfo] {
        _ = lessonsChanged // Ansichten zeichnen nach Schnellaktionen neu
        return perform { try $0.lessonsOn(day: ISODay.string(day)) } ?? []
    }

    /// Ohne Tag: zu einem Tag im geöffneten Schuljahr (fortgeführte Lerngruppen beginnen erst mit ihm).
    func members(of course: CourseInfo, on day: Date? = nil) -> [MemberInfo] {
        perform { try $0.members(courseId: course.id, on: ISODay.string(day ?? yearDay)) } ?? []
    }
}
