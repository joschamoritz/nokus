import SwiftUI

/// Papierkorb (nur dieses Gerät): gelöschte Leistungen und Gesprächsnotizen der letzten 30 Tage.
struct TrashView: View {
    let app: AppModel
    @State private var items: [TrashInfo] = []
    @State private var confirmEmpty = false

    // Einträge nennen Personen („Notiz zu …“), daher hinter dem Sichtschutz (Audit F-f0798080c0)
    var body: some View { content.privacyGuarded(app, "Der Papierkorb") }

    @ViewBuilder private var content: some View {
        List {
            Section {
                if items.isEmpty {
                    Text("Der Papierkorb ist leer.").foregroundStyle(.secondary)
                }
                ForEach(items, id: \.id) { t in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(t.label)
                            Text("gelöscht \(ISODay.short(t.deletedOn)) · noch \(t.daysLeft) \(t.daysLeft == 1 ? "Tag" : "Tage")")
                                .font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button("Wiederherstellen") {
                            app.perform { try $0.restoreTrash(trashId: t.id) }
                            app.reload()
                            app.refreshOpen()
                            load()
                        }
                        .buttonStyle(.bordered)
                    }
                }
                .onDelete { idx in
                    for i in idx { app.perform { try $0.deleteTrash(trashId: items[i].id) } }
                    load()
                }
            } footer: {
                Text("Gelöschte Leistungen (mit allen Werten) und Gesprächsnotizen bleiben 30 Tage hier und verschwinden dann von selbst. Der Papierkorb gilt nur für dieses Gerät: Gelöscht wird auch am PC, wiederhergestellt wird von hier aus – danach ist der Eintrag auf beiden Geräten wieder da. Nach links wischen löscht endgültig.")
            }
            if !items.isEmpty {
                Section {
                    Button("Papierkorb leeren", role: .destructive) { confirmEmpty = true }
                }
            }
        }
        .navigationTitle("Papierkorb")
        .onAppear(perform: load)
        .confirmationDialog("\(items.count) Einträge endgültig löschen?", isPresented: $confirmEmpty, titleVisibility: .visible) {
            Button("Endgültig löschen", role: .destructive) {
                app.perform { try $0.emptyTrash() }
                load()
            }
        }
    }

    private func load() {
        items = app.perform { try $0.trashList() } ?? []
    }
}

/// Textbausteine für Kommentare: eine Zeile je Baustein, abgeglichen mit dem PC.
struct SnippetsView: View {
    let app: AppModel
    @State private var text = ""
    @State private var saved = false
    @State private var confirmReset = false

    var body: some View {
        Form {
            Section {
                TextEditor(text: $text)
                    .frame(minHeight: 220)
                    .onChange(of: text) { saved = false }
            } footer: {
                Text("Ein Baustein je Zeile, höchstens 120 Zeichen. Sie erscheinen als Knöpfe im Kommentar zu einem Eindruck; Antippen hängt den Baustein an. Bausteine landen im Kommentar und damit in der Auskunft – schreibe sie so, wie Eltern sie lesen dürfen.")
            }
            Section {
                Button("Sichern") {
                    let list = text.components(separatedBy: "\n")
                    if app.perform({ try $0.setSnippets(list: list, reset: false) }) != nil {
                        load()
                        saved = true
                    }
                }
                Button("Vorgabe wiederherstellen") { confirmReset = true }
                if saved {
                    Label("Gesichert", systemImage: "checkmark.circle")
                }
            }
        }
        .navigationTitle("Textbausteine")
        .onAppear(perform: load)
        .confirmationDialog("Eigene Liste verwerfen und die Vorgabe wiederherstellen?", isPresented: $confirmReset, titleVisibility: .visible) {
            Button("Vorgabe wiederherstellen", role: .destructive) {
                app.perform { try $0.setSnippets(list: [], reset: true) }
                load()
            }
        }
    }

    private func load() {
        text = (app.perform { try $0.snippets() } ?? []).joined(separator: "\n")
        saved = false
    }
}

/// Knöpfe mit den Textbausteinen; Antippen hängt den Baustein an `text` an.
struct SnippetChips: View {
    let app: AppModel
    @Binding var text: String
    @State private var list: [String] = []

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(list, id: \.self) { s in
                    Button(s) {
                        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
                        text = t.isEmpty ? s : "\(t); \(s)"
                    }
                    .buttonStyle(.bordered)
                    .buttonBorderShape(.capsule)
                    .font(.subheadline)
                }
            }
        }
        .onAppear { list = app.perform { try $0.snippets() } ?? [] }
    }
}
