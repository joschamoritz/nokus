import SwiftUI

/// Selbstdokumentation für die Genehmigung nach § 2 Abs. 2 VO-DV I: Ansicht und PDF zum Teilen.
/// Der Inhalt kommt aus dem Kern und zeigt den tatsächlichen Stand (Datenarten, Geräte, Abgleich).
struct SelfDocView: View {
    let model: AppModel
    @State private var doc: SelfDocInfo?
    @State private var file: URL?

    var body: some View {
        List {
            if let doc {
                Section {
                    Text(doc.subtitle).font(.subheadline).foregroundStyle(.secondary)
                    if let file {
                        ShareLink(item: file, preview: Export.preview(file)) { Label("PDF teilen", systemImage: "square.and.arrow.up") }
                    } else {
                        Button { file = SelfDocPDF.make(doc) } label: {
                            Label("Als PDF erstellen", systemImage: "doc.richtext")
                        }
                        .bold()
                    }
                } footer: {
                    Text("Lege das PDF deinem Antrag bei. Was unten leer bleibt, und die Unterschriften ergänzt du von Hand.")
                }
                Section {
                    SettingField(model: model, key: "selfdoc_teacher", label: "Lehrkraft", prompt: "Vor- und Nachname", changed: load)
                    SettingField(model: model, key: "selfdoc_school", label: "Schule", prompt: "Name der Schule", changed: load)
                    SettingField(model: model, key: "selfdoc_place", label: "Ort", prompt: "für die Unterschriftszeile", changed: load)
                    SettingField(model: model, key: "selfdoc_dpo", label: "Datenschutzbeauftragte/r", prompt: "der Schule, Name und Kontakt", changed: load)
                    ForEach(doc.devices, id: \.ownerKey) { d in
                        VStack(alignment: .leading, spacing: 6) {
                            Text(d.label).font(.callout.weight(.medium))
                            Picker("Eigentum", selection: Binding(
                                get: { d.owner },
                                set: { v in
                                    model.perform { try $0.setSetting(key: d.ownerKey, value: v.isEmpty ? nil : v) }
                                    load()
                                })) {
                                Text("offen").tag("")
                                Text("privat").tag("privat")
                                Text("dienstlich").tag("dienstlich")
                            }
                            .pickerStyle(.segmented)
                            SettingField(model: model, key: d.nameKey, label: "Bezeichnung", prompt: "z. B. Modell oder Inventarnummer", changed: load)
                        }
                    }
                } header: {
                    Text("Angaben für die Dokumentation")
                } footer: {
                    Text("Wird mit dem gekoppelten Gerät abgeglichen. Leere Felder bleiben im Dokument als Zeile zum Ausfüllen.")
                }
                ForEach(doc.sections, id: \.heading) { s in
                    Section(s.heading) {
                        ForEach(s.paragraphs, id: \.self) { Text($0).font(.callout) }
                        ForEach(s.rows, id: \.left) { r in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(r.left).font(.callout.weight(.medium))
                                Text(r.right).font(.callout).foregroundStyle(Theme.text2)
                            }
                        }
                        ForEach(s.after, id: \.self) { Text($0).font(.callout).foregroundStyle(Theme.text2) }
                        ForEach(s.checklist, id: \.self) { Label($0, systemImage: "square").font(.callout) }
                    }
                }
                Section { Text(doc.footer).font(.footnote).foregroundStyle(.secondary) }
            }
            if let m = model.message { Text(m).foregroundStyle(Theme.neg) }
        }
        .navigationTitle("Selbstdokumentation")
        .onAppear(perform: load)
        .onDisappear { if let file { try? FileManager.default.removeItem(at: file) } }
    }

    private func load() {
        let mode = SyncMode.current
        var service = ""
        if mode == .folder, let dir = SyncFolder.resolve() {
            let p = dir.path
            service = p.contains("Mobile Documents") ? "iCloud Drive"
                : p.localizedCaseInsensitiveContains("OneDrive") ? "OneDrive"
                : p.localizedCaseInsensitiveContains("Nextcloud") ? "Nextcloud"
                : dir.lastPathComponent
        }
        let minutes = UserDefaults.standard.object(forKey: AppLock.minutesKey) as? Int ?? 5
        doc = model.perform {
            // iCloud (CloudKit) läuft neben dem Weg zum PC und gehört in die Anlage (Art. 30 DSGVO)
            try $0.selfDocumentation(device: Device.name, syncMode: mode.rawValue, cloudService: service,
                                     cloudKit: CloudKitSync.enabled,
                                     lockMinutes: UInt32(max(0, minutes)), helloMinutes: nil, today: ISODay.string(.now))
        }
        // Inhalt hat sich geändert: altes PDF verwerfen
        if let f = file { try? FileManager.default.removeItem(at: f) }
        file = nil
    }
}

/// Textfeld für eine abgeglichene Einstellung; sichert beim Bestätigen oder Verlassen.
private struct SettingField: View {
    let model: AppModel
    let key: String
    let label: String
    let prompt: String
    var changed: () -> Void
    @State private var text = ""
    @State private var saved = ""
    @FocusState private var focused: Bool

    var body: some View {
        LabeledContent(label) {
            TextField(prompt, text: $text)
                .multilineTextAlignment(.trailing)
                .focused($focused)
                .onSubmit(save)
                .onChange(of: focused) { _, f in if !f { save() } }
        }
        .onAppear {
            saved = (model.perform { try $0.setting(key: key) } ?? nil) ?? ""
            text = saved
        }
    }

    private func save() {
        let v = text.trimmingCharacters(in: .whitespaces)
        guard v != saved else { return }
        model.perform { try $0.setSetting(key: key, value: v.isEmpty ? nil : v) }
        saved = v
        changed()
    }
}

/// PDF (A4) aus der Selbstdokumentation: Zeilen grob umbrechen und auf Seiten verteilen.
enum SelfDocPDF {
    enum Line {
        case heading(String)
        case text(String)
        case row(String, String)
        case check(String)
        case gap
    }

    @MainActor
    static func make(_ doc: SelfDocInfo) -> URL? {
        var lines: [Line] = []
        for s in doc.sections {
            lines.append(.gap)
            lines.append(.heading(s.heading))
            for p in s.paragraphs { lines.append(.text(p)) }
            for r in s.rows { lines.append(.row(r.left, r.right)) }
            for p in s.after { lines.append(.text(p)) }
            for c in s.checklist { lines.append(.check(c)) }
        }
        // Höhe grob schätzen: rund 95 Zeichen je Zeile bei 9,5 pt
        func height(_ l: Line) -> Int {
            switch l {
            case .heading: return 2
            case .gap: return 1
            case .text(let t), .check(let t): return t.count / 95 + 1
            case .row(let a, let b): return max(a.count / 45, b.count / 50) + 1
            }
        }
        var pages: [[Line]] = [[]]
        var used = 0
        let perPage = 58
        for l in lines {
            let h = height(l)
            if used + h > perPage, !(pages.last?.isEmpty ?? true) {
                pages.append([])
                used = 0
            }
            pages[pages.count - 1].append(l)
            used += h
        }
        let views = pages.enumerated().map { i, chunk in
            SelfDocPage(doc: doc, lines: chunk, page: i + 1, pages: pages.count)
        }
        return Export.pdf(name: "NoKuS Selbstdokumentation \(ISODay.string(.now)).pdf", size: Export.a4, pages: views)
    }
}

private struct SelfDocPage: View {
    let doc: SelfDocInfo
    let lines: [SelfDocPDF.Line]
    let page: Int
    let pages: Int

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            if page == 1 {
                Text(doc.title).font(.system(size: 18, weight: .bold))
                Text(doc.subtitle).font(.system(size: 11)).padding(.bottom, 6)
            }
            ForEach(Array(lines.enumerated()), id: \.offset) { _, l in
                switch l {
                case .heading(let t):
                    Text(t).font(.system(size: 11, weight: .semibold)).padding(.top, 2)
                case .text(let t):
                    Text(t).font(.system(size: 9.5)).fixedSize(horizontal: false, vertical: true)
                case .row(let a, let b):
                    HStack(alignment: .top, spacing: 10) {
                        Text(a).font(.system(size: 9.5, weight: .medium)).frame(width: 220, alignment: .leading)
                        Text(b).font(.system(size: 9.5))
                        Spacer(minLength: 0)
                    }
                    .fixedSize(horizontal: false, vertical: true)
                case .check(let t):
                    Text("☐  \(t)").font(.system(size: 9.5)).fixedSize(horizontal: false, vertical: true)
                case .gap:
                    Spacer().frame(height: 4)
                }
            }
            Spacer(minLength: 0)
            HStack(spacing: 6) {
                PDFMark()
                Text(doc.footer)
                Spacer()
                Text("Seite \(page) von \(pages)")
            }
            .font(.system(size: 7.5)).foregroundStyle(.gray)
        }
        .foregroundStyle(.black)
        .padding(40)
    }
}
