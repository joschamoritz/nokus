import SwiftUI
import UIKit

/// „Feedback und Wünsche senden“: öffnet eine vorausgefüllte E-Mail im Mailprogramm der Lehrkraft.
/// NoKuS verschickt selbst nichts; mitgegeben werden nur App-Version, Gerät und System
/// (keine Daten aus NoKuS), sichtbar im Text der Mail. PC: `feedback.rs`, gleiche Adresse.
enum FeedbackMail {
    static let address = "nokus@signifikation.de"

    /// z. B. „NoKuS 0.9.1 (52) · iPad · iPadOS 27.1“
    @MainActor
    static var footer: String {
        let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "–"
        let device = UIDevice.current
        return "NoKuS \(SettingsView.appVersion) (\(build)) · \(Device.name) · \(device.systemName) \(device.systemVersion)"
    }

    @MainActor
    static var url: URL? {
        var parts = URLComponents()
        parts.scheme = "mailto"
        parts.path = address
        parts.queryItems = [
            URLQueryItem(name: "subject", value: "NoKuS – Feedback"),
            URLQueryItem(name: "body", value: "\r\n\r\n\r\n--\r\n\(footer)"),
        ]
        return parts.url
    }
}

/// Zeile in den Einstellungen; ohne Mailprogramm zeigt sie die Adresse zum Kopieren.
struct FeedbackRow: View {
    @Environment(\.openURL) private var openURL
    @State private var noMail = false

    var body: some View {
        Button {
            guard let url = FeedbackMail.url else {
                noMail = true
                return
            }
            openURL(url) { accepted in
                if !accepted { noMail = true }
            }
        } label: {
            Label("Feedback und Wünsche senden", systemImage: "envelope")
        }
        .alert("Kein Mailprogramm gefunden", isPresented: $noMail) {
            Button("Adresse kopieren") { UIPasteboard.general.string = FeedbackMail.address }
            Button("Schließen", role: .cancel) {}
        } message: {
            Text("Schreib gern an \(FeedbackMail.address).")
        }
    }
}
