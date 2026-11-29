import SwiftUI

/// Hauptansicht nach der Einrichtung: Seitenleiste mit Heute und Kursen (UX-Konzept, Abschnitt 2).
/// Eine Stunde antippen öffnet die Stundenansicht; das Notenbuch folgt mit M3.
struct MainView: View {
    @Bindable var model: AppModel

    enum Item: Hashable {
        case today
        case course(String)
        case settings
    }

    @State private var selection: Item? = .today
    @State private var day = Date.now

    var body: some View {
        NavigationSplitView {
            List(selection: $selection) {
                Section("Heute") {
                    Label("Stunden", systemImage: "calendar").tag(Item.today)
                }
                Section("Kurse") {
                    ForEach(model.courses, id: \.id) { c in
                        Text(c.label).tag(Item.course(c.id))
                    }
                }
                Section {
                    Label("Einstellungen", systemImage: "gearshape").tag(Item.settings)
                }
            }
            .navigationTitle("NoKuS")
        } detail: {
            switch selection {
            case .course(let id):
                if let c = model.courses.first(where: { $0.id == id }) {
                    CourseDetail(model: model, course: c)
                }
            case .settings:
                SettingsView(model: model)
            default:
                NavigationStack {
                    TodayView(model: model, day: $day)
                }
            }
        }
        .tint(Theme.accent)
    }
}

private struct TodayView: View {
    @Bindable var model: AppModel
    @Binding var day: Date

    var body: some View {
        let lessons = model.lessons(on: day)
        List {
            Section {
                DatePicker("Tag", selection: $day, displayedComponents: .date)
            }
            Section {
                if lessons.isEmpty {
                    Text("An diesem Tag hast du keinen Unterricht.")
                        .foregroundStyle(.secondary)
                }
                ForEach(lessons, id: \.id) { l in
                    NavigationLink {
                        LessonView(app: model, lessonId: l.id)
                    } label: {
                    HStack(alignment: .firstTextBaseline) {
                        Text(Labels.periods(l.periods))
                            .monospacedDigit().bold()
                            .frame(width: 56, alignment: .leading)
                        VStack(alignment: .leading) {
                            Text(l.courseLabel).font(.headline)
                            Text("\(l.start)–\(l.end) · \(l.room)")
                                .font(.subheadline).foregroundStyle(.secondary)
                        }
                        Spacer()
                        if l.status != "planned" {
                            Text([Labels.status(l.status), l.statusNote].compactMap { $0 }.joined(separator: " · "))
                                .font(.subheadline).foregroundStyle(Theme.neg)
                        }
                    }
                    }
                }
            }
        }
        .navigationTitle(day.formatted(.dateTime.weekday(.wide).day().month(.wide).locale(Locale(identifier: "de_DE"))))
    }
}

private struct CourseDetail: View {
    @Bindable var model: AppModel
    let course: CourseInfo
    @State private var importing = false

    var body: some View {
        let members = model.members(of: course)
        List {
            Section("\(members.count) Personen") {
                ForEach(members, id: \.personId) { m in
                    Text("\(m.lastName), \(m.firstName)")
                }
            }
        }
        .navigationTitle(course.label)
        .toolbar {
            Button("Namen einfügen") { importing = true }
        }
        .sheet(isPresented: $importing) {
            NamesImportView(model: model, course: course)
        }
    }
}

private struct SettingsView: View {
    @Bindable var model: AppModel

    var body: some View {
        Form {
            Section("Schuljahr") {
                if let y = model.schoolYear {
                    LabeledContent("Schuljahr", value: y.label)
                    LabeledContent("Bundesland", value: y.land)
                }
                Button("Stundenplan oder Listen ergänzen") { model.restartSetup() }
            }
            Section("Datenbank") {
                LabeledContent("Kern", value: model.coreVersion)
                if let s = model.status {
                    LabeledContent("Verschlüsselung", value: "SQLCipher \(s.cipherVersion)")
                    LabeledContent("Schema-Version", value: "\(s.schemaVersion)")
                    LabeledContent("Änderungen im Protokoll", value: "\(s.opCount)")
                }
            }
            Section {
                Text("Die Regeln in NoKuS gelten für Schulen in Nordrhein-Westfalen.")
                    .foregroundStyle(.secondary)
            }
        }
        .navigationTitle("Einstellungen")
    }
}
