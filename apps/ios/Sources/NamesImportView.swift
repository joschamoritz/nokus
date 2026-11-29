import SwiftUI
import UniformTypeIdentifiers

/// Namensliste einfügen oder Noten42-Datei wählen → Vorschau mit Hinweisen → übernehmen.
struct NamesImportView: View {
    @Bindable var model: AppModel
    let course: CourseInfo
    @Environment(\.dismiss) private var dismiss

    @State private var text = ""
    @State private var lastNameFirst = true
    @State private var validFrom = Date.now
    @State private var added: UInt32?
    @State private var pickingNoten42 = false
    @State private var noten42Data: Data?
    @State private var noten42: Noten42Preview?
    @State private var takeGender = false
    @State private var noten42Added: UInt32?

    private var proposals: [NameProposal] {
        previewNames(text: text, lastNameFirst: lastNameFirst)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Button("Noten42-Datei wählen") { pickingNoten42 = true }
                    if let p = noten42 {
                        LabeledContent("Jahrgang", value: "\(p.level) · \(p.term)")
                        LabeledContent("Eigener Kurs", value: p.ownCourse ?? "nicht eindeutig")
                        LabeledContent("Personen", value: "\(p.people.count)")
                        Toggle("Geschlecht übernehmen", isOn: $takeGender)
                        Button("\(p.people.count) Personen übernehmen") {
                            guard let data = noten42Data else { return }
                            noten42Added = model.perform {
                                try $0.importNoten42(courseId: course.id, data: data, takeGender: takeGender, validFrom: ISODay.string(validFrom))
                            }
                            model.reload()
                        }
                        .bold()
                        if let n = noten42Added {
                            Label(n == 0
                                  ? "Alle Personen waren schon in der Lerngruppe."
                                  : "\(n) Personen aufgenommen (bereits vorhandene übersprungen)",
                                  systemImage: "checkmark.circle")
                                .foregroundStyle(Theme.pos)
                        }
                    }
                    if let m = model.message {
                        Label(m, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.neg)
                    }
                } header: {
                    Text("Aus Noten42 (Oberstufe)")
                } footer: {
                    Text("Übernommen werden nur Name, Vorname und die Noten42-Kennung, auf Wunsch das Geschlecht. Geburtsdatum, E-Mail-Adressen und Noten liest NoKuS nicht. Lösche die Datei danach aus iCloud und Downloads.")
                }
                Section {
                    TextEditor(text: $text)
                        .frame(minHeight: 160)
                        .font(.body.monospaced())
                    Picker("Reihenfolge ohne Komma", selection: $lastNameFirst) {
                        Text("Nachname Vorname").tag(true)
                        Text("Vorname Nachname").tag(false)
                    }
                    DatePicker("Mitglied ab", selection: $validFrom, displayedComponents: .date)
                } header: {
                    Text("Liste einfügen")
                } footer: {
                    Text("Eine Person pro Zeile. „Nachname, Vorname“ wird immer richtig erkannt. Nummerierung und Kopfzeilen werden übersprungen.")
                }
                if !proposals.isEmpty {
                    Section("Vorschau · \(proposals.count) Personen") {
                        ForEach(proposals, id: \.line) { p in
                            VStack(alignment: .leading) {
                                Text("\(p.lastName), \(p.firstName)")
                                ForEach(p.notes, id: \.self) { n in
                                    Text(n).font(.caption).foregroundStyle(Theme.neg)
                                }
                            }
                        }
                    }
                    Section {
                        Button("Übernehmen") {
                            added = model.perform {
                                try $0.addMembers(courseId: course.id, names: proposals, validFrom: ISODay.string(validFrom))
                            }
                            model.reload()
                        }
                        .bold()
                        if let n = added {
                            Label("\(n) Personen aufgenommen (bereits vorhandene übersprungen)", systemImage: "checkmark.circle")
                        }
                    }
                }
            }
            .fileImporter(isPresented: $pickingNoten42, allowedContentTypes: [UTType(filenameExtension: "not") ?? .data, .data]) { result in
                guard case .success(let url) = result else { return }
                let data: Data? = model.perform { _ in
                    let scoped = url.startAccessingSecurityScopedResource()
                    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                    return try Data(contentsOf: url)
                }
                guard let data else { return }
                noten42Data = data
                noten42Added = nil
                noten42 = model.perform { _ in try previewNoten42(data: data) }
            }
            .navigationTitle(course.label)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } }
            }
        }
        .tint(Theme.accent)
    }
}
