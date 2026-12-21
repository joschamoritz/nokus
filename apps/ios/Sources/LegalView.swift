import SwiftUI

/// Eine Norm, auf die sich NoKuS stützt (Rechtsquellen in der App.md, wörtlich geprüft am 24./25.11.2026).
struct LegalNorm: Identifiable {
    let id: String
    let title: String
    let source: String
    let text: String
    let inApp: String
}

/// Rechtsgrundlagen aus dem Kern (core/nokus-core/data/legal_<land>.json) – dieselben Texte wie am PC.
/// Je Land des Schuljahres; `nil`, solange die Regeln des Landes nicht geprüft sind.
enum LegalNorms {
    static func basis(_ land: String) -> LegalBasisInfo? {
        legalBasisFor(land: land)
    }

    static func groups(_ land: String) -> [(String, [LegalNorm])] {
        (basis(land)?.groups ?? []).map { g in
            (g.title, g.norms.map { LegalNorm(id: $0.id, title: $0.title, source: $0.source, text: $0.text, inApp: $0.inApp) })
        }
    }

    static func norm(_ id: String, land: String) -> LegalNorm? {
        groups(land).flatMap(\.1).first { $0.id == id }
    }

    /// Kurzzeichen für die Plakette („NRW“, „NI“ …).
    static func badge(_ land: String) -> String {
        LandNames.code(land) == "NW" ? "NRW" : LandNames.code(land)
    }
}

/// Öffentliche Seiten zu NoKuS (in App Store Connect dieselben Adressen eintragen).
/// Vor der Einreichung müssen beide Seiten erreichbar sein (Guideline 2.1(a)).
enum AppLinks {
    static let privacy = URL(string: "https://signifikation.de/nokus/datenschutz")!
    static let support = URL(string: "https://signifikation.de/nokus/")!
}

/// Einstellungen → Datenschutzerklärung, ohne Internet lesbar.
/// Gleicher Inhalt wie die Online-Fassung (AppLinks.privacy); bei Änderungen beide angleichen
/// (Entwurf: 40 Planung/App Store/Datenschutzerklärung.md).
struct PrivacyPolicyView: View {
    private static let sections: [(String, [String])] = [
        ("Kurz gesagt", [
            "NoKuS sammelt keine Daten. Es gibt kein Konto, keinen Server des Anbieters, keine Werbung, kein Tracking und keine Analyse. Alles, was du in NoKuS einträgst, bleibt verschlüsselt auf deinen eigenen Geräten. Der Anbieter der App kann deine Daten weder sehen noch abrufen.",
        ]),
        ("Wer ist für die Daten verantwortlich?", [
            "NoKuS ist ein Werkzeug für Lehrkräfte. Die Daten von Schülerinnen und Schülern (Namen, Anwesenheit, Eindrücke, Leistungen, Noten, Notizen), die du einträgst, verarbeitest du im Rahmen deiner dienstlichen Aufgaben. Verantwortlich im Sinne der DSGVO ist dafür deine Schule bzw. die Schulleitung, nicht der Anbieter der App.",
            "Ob und wie du NoKuS dienstlich nutzen darfst, richtet sich nach dem Schulrecht deines Landes. Je nach Land brauchst du für private Geräte eine Genehmigung der Schulleitung oder zeigst sie der Schule an (in Nordrhein-Westfalen: Genehmigung nach § 2 Abs. 2 VO-DV I). NoKuS erstellt dafür eine Selbstdokumentation nach den Regeln deines Landes.",
        ]),
        ("Wo die Daten liegen", [
            "iPad und iPhone: in einer verschlüsselten Datenbank (SQLCipher, AES-256) im Datenordner der App. Der Schlüssel liegt im Schlüsselbund des Geräts und verlässt es nicht. Die Datenbank ist vom iCloud-Backup ausgenommen. Die App ist mit Face ID, Touch ID oder dem Gerätecode gesperrt.",
            "PC (Windows): in einer verschlüsselten Datenbank im Benutzerordner. Der Schlüssel ist an deine Windows-Anmeldung gebunden.",
            "Die Daten werden nicht an den Anbieter oder an Dritte übertragen.",
        ]),
        ("Wann Daten das Gerät verlassen – nur auf deinen Wunsch", [
            "Abgleich zwischen deinen Geräten (iPad, iPhone, PC): Die Geräte werden paarweise per QR-Code gekoppelt und tauschen Ende-zu-Ende-verschlüsselte Pakete aus, direkt im WLAN oder über einen Ordner, den du selbst auswählst (z. B. iCloud Drive, OneDrive). Dort liegen nur verschlüsselte Dateien mit Zufallsnamen. Zwischen iPad und iPhone geht es auf Wunsch auch über deine private iCloud-Datenbank (CloudKit) mit denselben verschlüsselten Paketen. Der Abgleich ist aus, bis du ihn einrichtest. Ob ein Cloud-Ordner oder iCloud dienstlich zulässig ist, klärst du mit deiner Schule.",
            "Anbieter des Speichers ist dann der jeweilige Dienst, bei iCloud Apple. Er kann die Pakete nicht lesen, den Schlüssel gibt es nur auf deinen Geräten. Er erhält aber die Verbindungs- und Kontodaten, die jede Nutzung seines Dienstes mit sich bringt (z. B. deine Apple-ID, Zeitpunkt und Größe der Pakete), nach seinen eigenen Datenschutzbestimmungen. Seine Speicherorte können außerhalb der EU liegen.",
            "Sicherung und Export: verschlüsselt mit einem Passwort, das du festlegst. Wohin du die Datei speicherst, entscheidest du.",
            "Stundenplan aus WebUntis: Trägst du einen Kalender-Link (iCal) ein, lädt NoKuS diesen Kalender. Der Server deiner Schule bzw. von WebUntis erhält dabei die üblichen Verbindungsdaten (z. B. IP-Adresse). Der Anbieter von NoKuS erhält nichts.",
            "Sonst stellt NoKuS keine Verbindung ins Internet her.",
        ]),
        ("Berechtigungen", [
            "Face ID oder Touch ID: zum Entsperren. Gesichts- und Fingerabdruckdaten verarbeitet allein iOS; NoKuS erfährt nur „entsperrt“ oder „nicht entsperrt“.",
            "Kamera: nur zum Scannen des QR-Codes beim Koppeln mit dem PC oder einem anderen Gerät. Es werden keine Bilder gespeichert.",
            "Lokales Netzwerk: nur, um den gekoppelten PC im WLAN zu finden.",
            "Dateien und Ordner: nur, was du selbst auswählst. Notizen-Ordner werden nur gelesen, nie verändert.",
            "Texterkennung bei Bildschirmfotos von Namenslisten: läuft vollständig auf dem Gerät.",
        ]),
        ("Löschen", [
            "Daten aus abgeschlossenen Schuljahren schlägt NoKuS nach der Löschfrist des Landes zum Löschen vor, das du für das Schuljahr gewählt hast. Du kannst eine eigene, kürzere Frist festlegen; arbeitest du ohne gewähltes Bundesland, gilt deine eigene Frist. Über „Alles löschen“ in den Einstellungen entfernst du alle Daten auf dem Gerät. Beim Löschen der App werden auch ihre Daten gelöscht.",
            "Schaltest du iCloud in NoKuS aus oder wählst „Alles löschen“, entfernt NoKuS auch die verschlüsselten Pakete aus deiner iCloud. Klappt das nicht (etwa ohne Internet) oder hast du die App schon gelöscht, entfernst du sie in den iOS-Einstellungen unter Apple-Konto › iCloud › Speicher verwalten › NoKuS. Dateien in einem Cloud-Ordner löschst du selbst in diesem Ordner.",
        ]),
        ("Deine Rechte", [
            "Der Anbieter verarbeitet über die App keine personenbezogenen Daten und kann deshalb keine Auskunft über Daten in der App geben. Die App ist kostenlos und kommt ohne Konto aus. Den Download aus dem App Store wickelt Apple nach eigenen Datenschutzbestimmungen ab; der Anbieter erhält dabei keine Daten, die dich erkennen lassen.",
            "Schreibst du dem Anbieter eine E-Mail, verarbeitet er deine Adresse und deine Nachricht, um die Anfrage zu beantworten (Art. 6 Abs. 1 Buchst. f DSGVO), und löscht beides, wenn sie erledigt ist. Für solche Daten hast du das Recht auf Auskunft (Art. 15 DSGVO), Berichtigung (Art. 16), Löschung (Art. 17), Einschränkung der Verarbeitung (Art. 18), Datenübertragbarkeit (Art. 20) und Widerspruch (Art. 21). Du kannst dich außerdem bei einer Datenschutz-Aufsichtsbehörde beschweren (Art. 77 DSGVO); zuständig für den Anbieter ist die Landesbeauftragte für Datenschutz und Informationsfreiheit Nordrhein-Westfalen.",
            "Auskunft gegenüber Schülerinnen, Schülern und Eltern über die Daten in der App gibst du als Lehrkraft; NoKuS erstellt dafür eine Auskunft je Person.",
        ]),
    ]

    var body: some View {
        List {
            ForEach(Self.sections, id: \.0) { section in
                Section(section.0) {
                    ForEach(section.1, id: \.self) { Text($0).font(.callout) }
                }
            }
            Section {
                Link(destination: AppLinks.support) {
                    Label("Anbieter und Kontakt", systemImage: "envelope")
                }
                Link(destination: AppLinks.privacy) {
                    Label("Online-Fassung", systemImage: "safari")
                }
            } header: {
                Text("Anbieter und Kontakt")
            } footer: {
                Text("Stand: 20.12.2026")
            }
        }
        .navigationTitle("Datenschutzerklärung")
    }
}

/// Einstellungen → Rechtsgrundlagen.
struct LegalView: View {
    /// Land des Schuljahres (Kürzel wie im Schuljahr, z. B. „NRW“, „NI“)
    var land: String = "NW"
    /// Norm, die hervorgehoben und angesprungen wird (z. B. aus dem Rechenweg)
    var highlight: String?
    /// Auf- und Zuklappen je Norm; ohne Eintrag ist nur die angesprungene offen
    @State private var expanded: [String: Bool] = [:]

    private func isOpen(_ id: String) -> Bool { expanded[id] ?? (id == highlight) }

    private var allNorms: [String] { LegalNorms.groups(land).flatMap { $0.1.map(\.id) } }

    var body: some View {
        let allOpen = !allNorms.isEmpty && allNorms.allSatisfy(isOpen)
        ScrollViewReader { proxy in
            List {
                if let basis = LegalNorms.basis(land) {
                    Section {
                        Text(basis.note)
                            .font(.callout.weight(.medium))
                        Text(basis.disclaimer)
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                    ForEach(LegalNorms.groups(land), id: \.0) { group in
                        Section(group.0) {
                            ForEach(group.1) { n in
                                NormRow(norm: n, badge: LegalNorms.badge(land), highlighted: n.id == highlight,
                                        open: isOpen(n.id)) {
                                    withAnimation { expanded[n.id] = !isOpen(n.id) }
                                }
                                .id(n.id)
                            }
                        }
                    }
                    Section("Quellen und Stand") {
                        ForEach(basis.sources, id: \.self) {
                            Text("\(LegalNorms.badge(land)) · \($0)").font(.footnote)
                        }
                        Text(basis.checked)
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                } else {
                    Section {
                        Text(LandNames.code(land) == LandNames.none
                             ? "Für dieses Schuljahr ist kein Bundesland gewählt."
                             : "Für dieses Bundesland sind die Rechtsgrundlagen noch nicht geprüft.")
                            .font(.callout.weight(.medium))
                        Text("NoKuS zeigt deshalb keine Fristen und keine Vorschriften an. Die Notenverwaltung funktioniert wie gewohnt; Gewichte und Noten legst du fest.")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                }
            }
            .navigationTitle("Rechtsgrundlagen")
            .toolbar {
                if !allNorms.isEmpty {
                    ToolbarItem(placement: .primaryAction) {
                        Button(allOpen ? "Alle zuklappen" : "Alle aufklappen") {
                            withAnimation { for id in allNorms { expanded[id] = !allOpen } }
                        }
                    }
                }
            }
            .onAppear {
                if let highlight { DispatchQueue.main.async { proxy.scrollTo(highlight, anchor: .top) } }
            }
        }
    }
}

private struct NormRow: View {
    let norm: LegalNorm
    let badge: String
    let highlighted: Bool
    let open: Bool
    let toggle: () -> Void

    // Eine Zeile je Norm statt DisclosureGroup: So trifft das Anspringen aus dem Rechenweg sicher
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button(action: toggle) {
                HStack(alignment: .firstTextBaseline) {
                    Text(badge).font(.caption2.weight(.bold))
                        .padding(.horizontal, 5).padding(.vertical, 1)
                        .background(Theme.accentSoft, in: RoundedRectangle(cornerRadius: 4))
                        .foregroundStyle(Theme.accent)
                    Text(norm.title).font(.headline).multilineTextAlignment(.leading)
                    Spacer(minLength: 8)
                    Image(systemName: "chevron.right")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(Theme.text3)
                        .rotationEffect(.degrees(open ? 90 : 0))
                        .accessibilityHidden(true)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(Text(open ? "aufgeklappt" : "zugeklappt"))
            if open {
                Text(norm.text).font(.callout)
                Label(norm.inApp, systemImage: "app.badge.checkmark")
                    .font(.footnote).foregroundStyle(Theme.text2)
                Text(norm.source).font(.caption2).foregroundStyle(Theme.text3)
            }
        }
        .padding(.vertical, 4)
        .listRowBackground(highlighted ? Theme.accentSoft : nil)
    }
}

/// Kurzer Normhinweis mit Link zur Rechtsgrundlagen-Seite (für Rechenweg und gesperrte Gewichte).
struct NormHint: View {
    var land: String = "NW"
    let normId: String
    let summary: String

    var body: some View {
        NavigationLink {
            LegalView(land: land, highlight: normId)
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text("Regel nach \(LegalNorms.badge(land))-Recht · \(LegalNorms.norm(normId, land: land)?.title ?? "")")
                    .font(.footnote.weight(.semibold))
                Text(summary).font(.footnote).foregroundStyle(.secondary)
            }
        }
    }
}
