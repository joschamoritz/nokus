import SwiftUI

/// Lerngruppen des Vorjahres ins aktuelle Schuljahr fortführen (9b → 10b): Personen und
/// Dauerkürzel wandern mit, Noten, Stunden und Fehlzeiten bleiben im alten Jahr.
struct ContinuationSection: View {
    let model: AppModel

    private struct Item: Identifiable {
        let info: ContinuationInfo
        var take: Bool
        var label: String
        var id: String { info.courseId }
    }

    @State private var items: [Item] = []
    @State private var result: String?

    var body: some View {
        Group {
            if !items.isEmpty {
                Section {
                    ForEach($items) { $item in
                        VStack(alignment: .leading, spacing: 6) {
                            Toggle(isOn: $item.take) {
                                VStack(alignment: .leading) {
                                    Text(item.info.label)
                                    Text(item.info.continuedTo.isEmpty
                                         ? "\(item.info.members) Personen"
                                         : "schon fortgeführt als \(item.info.continuedTo)")
                                        .font(.caption).foregroundStyle(.secondary)
                                }
                            }
                            if item.take {
                                LabeledContent("Neuer Name") {
                                    TextField("z. B. 10b Deutsch", text: $item.label)
                                        .multilineTextAlignment(.trailing)
                                }
                            }
                        }
                    }
                    Button("Ausgewählte fortführen", action: apply)
                        .bold()
                        .disabled(!items.contains { $0.take })
                    if let result {
                        Label(result, systemImage: "checkmark.circle")
                    }
                } header: {
                    Text("Aus dem Schuljahr \(items[0].info.schoolYearLabel) fortführen")
                } footer: {
                    Text("Übernommen werden Fach, Notenskala, das Kürzel-Präfix und alle Personen, die am Ende des Schuljahres dabei waren – mit ihren Dauerkürzeln. Heißt die Lerngruppe schon so (z. B. aus dem Stundenplan), werden die Personen dort ergänzt. Wer neu dazukommt oder gegangen ist, trägst du danach unter der Lerngruppe ein.")
                }
            }
        }
        .onAppear(perform: load)
    }

    private func load() {
        guard let y = model.schoolYear else { return }
        let list = model.perform { try $0.continuationCandidates(schoolYearId: y.id) } ?? []
        items = list.map {
            // Nichts vorauswählen: Fortführen nimmt die Personen mit und verlängert ihre Löschfrist
            Item(info: $0, take: false,
                 label: $0.continuedTo.isEmpty ? $0.suggestion : $0.continuedTo)
        }
    }

    private func apply() {
        guard let y = model.schoolYear else { return }
        var courses = 0
        var people: UInt32 = 0
        for item in items where item.take {
            guard let r = model.perform({
                try $0.continueCourse(courseId: item.info.courseId, schoolYearId: y.id,
                                      label: item.label, validFrom: y.start)
            }) else { return }
            courses += 1
            people += r.added
        }
        result = "\(courses) Lerngruppen fortgeführt, \(people) Personen übernommen"
        model.reload()
        load()
    }
}
