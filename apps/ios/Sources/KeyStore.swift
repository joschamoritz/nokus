import Foundation
import Security

/// Datenschlüssel im Schlüsselbund: nur auf diesem Gerät, nur entsperrt, nie in iCloud.
enum KeyStore {
    private static let service = "de.nokus.app.datakey"
    private static let account = "default"

    enum KeyError: LocalizedError {
        case random(OSStatus)
        case keychain(OSStatus)

        var errorDescription: String? {
            switch self {
            case .random(let s): "Zufallsschlüssel konnte nicht erzeugt werden (\(s))."
            case .keychain(errSecInteractionNotAllowed):
                "Der Schlüsselbund ist gerade gesperrt. Entsperre das Gerät und öffne NoKuS erneut. Es wurde nichts gelöscht."
            case .keychain(let s): "Schlüsselbund-Fehler (\(s)). Es wurde nichts gelöscht."
            }
        }
    }

    /// Liefert den vorhandenen Datenschlüssel oder legt beim ersten Start einen neuen an.
    static func dataKey(length: Int) throws -> Data {
        if let existing = try read() { return existing }
        let bytes = try randomKey(length: length)
        try write(bytes)
        return bytes
    }

    /// Zufallsschlüssel, der nur im Speicher lebt (Beispiel-Datenbank: nach dem Beenden unlesbar).
    static func randomKey(length: Int) throws -> Data {
        var bytes = Data(count: length)
        let status = bytes.withUnsafeMutableBytes {
            SecRandomCopyBytes(kSecRandomDefault, length, $0.baseAddress!)
        }
        guard status == errSecSuccess else { throw KeyError.random(status) }
        return bytes
    }

    /// Entfernt den Datenschlüssel („Alles löschen“). Ohne Schlüssel ist die alte Datenbank unlesbar.
    static func delete() throws {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw KeyError.keychain(status) }
    }

    private static func read() throws -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        switch status {
        case errSecSuccess: return item as? Data
        case errSecItemNotFound: return nil
        default: throw KeyError.keychain(status)
        }
    }

    private static func write(_ key: Data) throws {
        let attributes: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecValueData as String: key,
            // Nur auf diesem Gerät, nicht in Backups oder iCloud-Schlüsselbund.
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            kSecAttrSynchronizable as String: false,
        ]
        let status = SecItemAdd(attributes as CFDictionary, nil)
        guard status == errSecSuccess else { throw KeyError.keychain(status) }
    }
}
