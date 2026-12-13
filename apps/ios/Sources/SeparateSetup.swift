import SwiftUI

// Getrennt eingerichtet: Ein gekoppeltes Gerät hat ein eigenes Schuljahr oder eigens angelegte
// Personen. Der Kern übernimmt dann nichts (sonst gäbe es Einträge doppelt). Hier entscheidet
// die Lehrkraft, welches Gerät seine Daten behält; das andere wird geleert und neu gekoppelt.

private enum SeparateSetupText {
    static let title = "Getrennt eingerichtet"
    static let explain = "NoKuS hat nichts zusammengeführt, damit nichts doppelt entsteht. Entscheide, welches Gerät seine Daten behält. Auf dem anderen wählst du „Daten vom anderen Gerät übernehmen“: Es wird geleert und neu gekoppelt. Die Wahl erscheint dort, sobald es die Daten von hier geholt hat – über iCloud kann das ein paar Minuten dauern; „Jetzt abgleichen“ dort beschleunigt es."
    static let take = "Daten vom anderen Gerät übernehmen …"
    static var confirmTitle: String { "Alles auf diesem \(Device.name) löschen?" }
    static var confirmText: String {
        "Was nur auf diesem \(Device.name) steht, geht verloren. Leg vorher bei Bedarf eine Sicherung an (Einstellungen › Sicherung erstellen). Danach koppelst du dieses \(Device.name) neu mit dem anderen Gerät."
    }
    static let confirm = "Löschen und neu koppeln"
}

/// Meldung als Hinweis, sobald der Abgleich es feststellt (einmal je Sitzung).
struct SeparateSetupAlert: ViewModifier {
    @Bindable var model: AppModel
    @State private var confirming = false

    private var showing: Binding<Bool> {
        Binding(
            get: { model.separateSetup != nil && !model.separateSetupDismissed && !confirming },
            set: { if !$0 && !confirming { model.separateSetupDismissed = true } }
        )
    }

    func body(content: Content) -> some View {
        content
            .alert(SeparateSetupText.title, isPresented: showing) {
                Button(SeparateSetupText.take) { confirming = true }
                Button("Später", role: .cancel) { model.separateSetupDismissed = true }
            } message: {
                Text(SeparateSetupText.explain)
            }
            .alert(SeparateSetupText.confirmTitle, isPresented: $confirming) {
                Button(SeparateSetupText.confirm, role: .destructive) { model.joinOtherDevice() }
                Button("Abbrechen", role: .cancel) { model.separateSetupDismissed = true }
            } message: {
                Text(SeparateSetupText.confirmText)
            }
            // Verschiedene Fassungen: deutlich sagen, welches Gerät zu aktualisieren ist
            .alert("Abgleich angehalten", isPresented: Binding(
                get: { model.versionStop != nil && !model.versionStopDismissed && model.separateSetup == nil },
                set: { if !$0 { model.versionStopDismissed = true } }
            )) {
                Button("OK", role: .cancel) { model.versionStopDismissed = true }
            } message: {
                Text(model.versionStop ?? "")
            }
    }
}

/// Dieselbe Wahl oben auf der Seite „Abgleich“, solange der Zustand besteht.
struct SeparateSetupSection: View {
    @Bindable var model: AppModel
    @State private var confirming = false

    var body: some View {
        Section {
            Label {
                VStack(alignment: .leading, spacing: 4) {
                    Text(SeparateSetupText.title).bold()
                    Text(SeparateSetupText.explain)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            } icon: {
                Image(systemName: "exclamationmark.triangle")
                    .foregroundStyle(Theme.late)
            }
            Button(SeparateSetupText.take, role: .destructive) { confirming = true }
        } footer: {
            if let detail = model.separateSetup, !detail.isEmpty {
                Text(detail)
            }
        }
        .alert(SeparateSetupText.confirmTitle, isPresented: $confirming) {
            Button(SeparateSetupText.confirm, role: .destructive) { model.joinOtherDevice() }
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text(SeparateSetupText.confirmText)
        }
    }
}
