import SwiftUI

/// Lizenzhinweise der mitgelieferten Bausteine (Prüfung Abhängigkeiten und Lizenzen 20.12.2026).
/// Die Daten erzeugt `scripts/lizenzen.sh` aus den tatsächlich gebauten Abhängigkeiten nach
/// `Lizenzen.json` (Bundle-Ressource); hier wird nur angezeigt, nichts berechnet.
struct ThirdPartyLicenses: Decodable {
    struct Component: Decodable, Hashable {
        let name: String
        let version: String
        let quelle: String
    }

    struct License: Decodable {
        let titel: String
        let spdx: String
        let text: String
        let bausteine: [Component]

        enum CodingKeys: String, CodingKey {
            case titel, text, bausteine
            case spdx = "id"
        }
    }

    let lizenzen: [License]

    static let bundled: ThirdPartyLicenses? = {
        guard let url = Bundle.main.url(forResource: "Lizenzen", withExtension: "json"),
              let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(ThirdPartyLicenses.self, from: data)
    }()
}

/// Liste unter „Über NoKuS → Lizenzen und Hinweise“: je Lizenztext eine Zeile mit den Bausteinen,
/// Antippen zeigt Bausteine, Quelle und den vollständigen Text.
struct LicensesView: View {
    @State private var query = ""

    private var groups: [(offset: Int, element: ThirdPartyLicenses.License)] {
        let all = Array((ThirdPartyLicenses.bundled?.lizenzen ?? []).enumerated())
        let q = query.trimmingCharacters(in: .whitespaces)
        guard !q.isEmpty else { return all }
        return all.filter { group in
            group.element.titel.localizedCaseInsensitiveContains(q)
                || group.element.bausteine.contains { $0.name.localizedCaseInsensitiveContains(q) }
        }
    }

    var body: some View {
        List {
            Section {
                Text("NoKuS nutzt quelloffene Bausteine. Ihre Lizenzen verlangen, dass diese Hinweise mitgeliefert werden.")
                    .font(.footnote)
                    .foregroundStyle(Theme.text2)
            }
            if ThirdPartyLicenses.bundled == nil {
                Section {
                    Text("Die Lizenzhinweise fehlen in dieser Fassung. Sie stehen auch im Quelltext der Bausteine.")
                        .font(.callout)
                }
            } else {
                Section("Bausteine und Lizenzen") {
                    ForEach(groups, id: \.offset) { item in
                        NavigationLink {
                            LicenseDetailView(license: item.element)
                        } label: {
                            LicenseRow(license: item.element)
                        }
                    }
                }
            }
        }
        .navigationTitle("Lizenzen und Hinweise")
        .searchable(text: $query, prompt: "Baustein suchen")
    }
}

private struct LicenseRow: View {
    let license: ThirdPartyLicenses.License

    private var names: String {
        var seen = Set<String>()
        let all = license.bausteine.map(\.name).filter { seen.insert($0).inserted }
        let shown = all.prefix(3).joined(separator: ", ")
        return all.count > 3 ? "\(shown) und \(all.count - 3) weitere" : shown
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(names)
            Text(license.titel)
                .font(.footnote)
                .foregroundStyle(Theme.text2)
        }
        .accessibilityElement(children: .combine)
    }
}

private struct LicenseDetailView: View {
    let license: ThirdPartyLicenses.License

    var body: some View {
        List {
            Section("Bausteine") {
                ForEach(license.bausteine, id: \.self) { component in
                    HStack(alignment: .firstTextBaseline) {
                        if let url = URL(string: component.quelle) {
                            Link(component.name, destination: url)
                        } else {
                            Text(component.name)
                        }
                        Spacer()
                        Text(component.version)
                            .font(.footnote.monospaced())
                            .foregroundStyle(Theme.text2)
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityHint("Öffnet die Quelle im Browser")
                }
            }
            Section("Lizenztext") {
                Text(license.text)
                    .font(.caption.monospaced())
                    .textSelection(.enabled)
            }
        }
        .navigationTitle(license.titel)
        .navigationBarTitleDisplayMode(.inline)
    }
}
