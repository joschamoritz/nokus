import XCTest
@testable import NoKuS

/// Prüft die Brücke Swift ↔ Rust im Simulator.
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

    func testFalscherSchluesselWirdAbgelehnt() throws {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString)
            .appendingPathExtension("db")
        defer { try? FileManager.default.removeItem(at: url) }

        _ = try NokusStore.open(path: url.path, key: Data(repeating: 1, count: Int(keyLength())))
        XCTAssertThrowsError(try NokusStore.open(path: url.path, key: Data(repeating: 2, count: Int(keyLength()))))
    }
}
