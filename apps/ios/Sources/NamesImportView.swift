import SwiftUI

/// Namensliste einfügen → Vorschau mit Hinweisen → übernehmen.
struct NamesImportView: View {
    @Bindable var model: AppModel
    let course: CourseInfo
    @Environment(\.dismiss) private var dismiss

    @State private var text = ""
    @State private var lastNameFirst = true
    @State private var validFrom = Date.now
    @State private var added: UInt32?

    private var proposals: [NameProposal] {
        previewNames(text: text, lastNameFirst: lastNameFirst)
    }

    var body: some View {
        NavigationStack {
            Form {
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
                        }
                        .bold()
                        if let n = added {
                            Label("\(n) Personen aufgenommen (bereits vorhandene übersprungen)", systemImage: "checkmark.circle")
                        }
                    }
                }
            }
            .navigationTitle(course.label)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } }
            }
        }
        .tint(Theme.accent)
    }
}
