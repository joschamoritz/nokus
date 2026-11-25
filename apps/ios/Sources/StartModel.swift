import Foundation
import Observation

/// M0: öffnet die verschlüsselte Datenbank und zeigt ihren Zustand.
@MainActor
@Observable
final class StartModel {
    enum State {
        case loading
        case ready(StoreStatus)
        case failed(String)
    }

    private(set) var state: State = .loading
    let coreVersion = NoKuS.coreVersion()
    private var store: NokusStore?

    func load() {
        do {
            let key = try KeyStore.dataKey(length: Int(keyLength()))
            let url = try StorageLocation.databaseURL()
            let store = try NokusStore.open(path: url.path, key: key)
            self.store = store
            state = .ready(try store.status())
        } catch {
            state = .failed(error.localizedDescription)
        }
    }
}
