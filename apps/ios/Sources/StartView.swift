import SwiftUI

/// M0-Startansicht: zeigt nur, dass Kern und verschlüsselte Datenbank laufen.
/// Wird in M1 durch die Einrichtung ersetzt.
struct StartView: View {
    let model: StartModel

    var body: some View {
        NavigationStack {
            List {
                Section("NoKuS") {
                    LabeledContent("Kern", value: model.coreVersion)
                        .monospacedDigit()
                }
                Section("Datenbank") {
                    switch model.state {
                    case .loading:
                        ProgressView("Datenbank wird geöffnet")
                    case .ready(let status):
                        LabeledContent("Verschlüsselung", value: "SQLCipher \(status.cipherVersion)")
                        LabeledContent("Schema-Version", value: "\(status.schemaVersion)")
                        LabeledContent("Änderungen im Protokoll", value: "\(status.opCount)")
                    case .failed(let message):
                        Text(message)
                            .foregroundStyle(.red)
                    }
                }
                Section {
                    Text("Noch keine Kurse. Die Einrichtung folgt mit M1.")
                        .foregroundStyle(.secondary)
                }
            }
            .navigationTitle("NoKuS")
        }
    }
}
