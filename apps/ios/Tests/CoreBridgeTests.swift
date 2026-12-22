import XCTest

/// Prüft die Brücke Swift ↔ Rust. Ohne Gastgeber-App: Die Bindings sind direkt in dieses Testpaket
/// übersetzt (project.yml). Auf dem GitHub-Mac laufen dieselben Dateien als Swift-Paket nativ auf
/// macOS (scripts/test-bridge-macos.sh), weil der iOS-Simulator dort am 20.–22.12.2026 hing.
/// Deshalb nur Foundation und XCTest verwenden, nichts aus UIKit oder SwiftUI.
final class CoreBridgeTests: XCTestCase {
    func testKernVersionIstGesetzt() {
        XCTAssertFalse(coreVersion().isEmpty)
    }

    func testVerschluesselteDatenbankOeffnenUndStatusLesen() throws {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString)
            .appendingPathExtension("db")
        defer { try? FileManager.default.removeItem(at: url) }

        let key = Data(repeating: 7, count: Int(keyLength()))
        let store = try NokusStore.open(path: url.path, key: key)
        let status = try store.status()
        XCTAssertGreaterThanOrEqual(status.schemaVersion, 1)
        XCTAssertFalse(status.cipherVersion.isEmpty, "SQLCipher ist nicht aktiv")
    }

    /// M2: Stunde laden, Anwesenheit, Eindruck, Weiterspringen, Rückgängig (erfundene Namen).
    func testUnterrichtsablauf() throws {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString)
            .appendingPathExtension("db")
        defer { try? FileManager.default.removeItem(at: url) }

        let store = try NokusStore.open(path: url.path, key: Data(repeating: 3, count: Int(keyLength())))
        let year = try store.createSchoolYear(label: "2026/27", start: "2026-08-01", end: "2027-07-31",
                                              secondHalfStart: "2027-02-01", land: "NW")
        _ = try store.applyTimetable(schoolYearId: year.id, validFrom: "2026-11-30", assignments: [
            SlotAssignment(courseLabel: "Testkurs", weekday: 0, start: "08:00", end: "09:30",
                           periods: [1, 2], pattern: "all", room: "A1"),
        ])
        let course = try XCTUnwrap(store.courses(schoolYearId: year.id).first)
        _ = try store.addMembers(courseId: course.id, names: [
            NameProposal(lastName: "Alpha", firstName: "Anna", line: 1, notes: []),
            NameProposal(lastName: "Beta", firstName: "Ben", line: 2, notes: []),
            NameProposal(lastName: "Gamma", firstName: "Gina", line: 3, notes: []),
        ], validFrom: "2026-11-30")

        let lesson = try XCTUnwrap(store.lessonsOn(day: "2026-11-30").first)
        var roster = try store.roster(lessonId: lesson.id)
        XCTAssertEqual(roster.entries.count, 3)
        let (anna, ben, gina) = (roster.entries[0].personId, roster.entries[1].personId, roster.entries[2].personId)

        _ = try store.cycleAttendance(lessonId: lesson.id, personId: ben, lateMinutes: 0)
        XCTAssertThrowsError(try store.setImpression(lessonId: lesson.id, personId: ben, value: "+", comment: nil),
                             "Wer fehlt, bekommt keinen Eindruck")

        let token = try store.setImpression(lessonId: lesson.id, personId: anna, value: "++", comment: nil)
        XCTAssertEqual(try store.nextPerson(lessonId: lesson.id, afterPersonId: anna, seatOrder: false), gina)

        roster = try store.roster(lessonId: lesson.id)
        XCTAssertEqual(roster.entries.first { $0.personId == anna }?.impression, "++")
        XCTAssertEqual(roster.entries.first { $0.personId == ben }?.attendance, "absent")

        try store.undo(token: token)
        roster = try store.roster(lessonId: lesson.id)
        XCTAssertNil(roster.entries.first { $0.personId == anna }?.impression)

        // Notenbuch: Vorlage, Leistung, Wert, Vorschlag
        let book = try store.gradebook(courseId: course.id, half: 1, part: 0, today: "2026-11-30")
        let node = try XCTUnwrap(book.nodes.first { $0.kind == "assessments" })
        let ka = try store.addAssessment(nodeId: node.id, label: "KA 1", day: "2026-11-30", scale: "grades_tendency")
        try store.setScore(assessmentId: ka, personId: gina, raw: "2-", status: "value")
        let row = try XCTUnwrap(store.gradebook(courseId: course.id, half: 1, part: 0, today: "2026-11-30").rows.first { $0.personId == gina })
        XCTAssertNotNil(row.proposal)
        XCTAssertFalse(row.explanation.isEmpty)

        // Sicherung und Wiederherstellung mit anderem Geräteschlüssel
        let backup = url.deletingPathExtension().appendingPathExtension("nokus-backup")
        let target = url.deletingPathExtension().appendingPathExtension("restored.db")
        defer {
            try? FileManager.default.removeItem(at: backup)
            try? FileManager.default.removeItem(at: target)
        }
        try store.exportBackup(path: backup.path, password: "Testpasswort")
        XCTAssertThrowsError(try restoreBackup(backupPath: backup.path, password: "falsch!!", targetPath: target.path,
                                               key: Data(repeating: 4, count: Int(keyLength()))))
        try restoreBackup(backupPath: backup.path, password: "Testpasswort", targetPath: target.path,
                          key: Data(repeating: 4, count: Int(keyLength())))
        let restored = try NokusStore.open(path: target.path, key: Data(repeating: 4, count: Int(keyLength())))
        XCTAssertEqual(try restored.schoolYears().count, 1)
    }

    func testFalscherSchluesselWirdAbgelehnt() throws {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString)
            .appendingPathExtension("db")
        defer { try? FileManager.default.removeItem(at: url) }

        _ = try NokusStore.open(path: url.path, key: Data(repeating: 1, count: Int(keyLength())))
        XCTAssertThrowsError(try NokusStore.open(path: url.path, key: Data(repeating: 2, count: Int(keyLength()))))
    }
}
