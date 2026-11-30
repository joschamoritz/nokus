import SwiftUI

/// Eine Norm, auf die sich NoKuS stützt (Rechtsquellen in der App.md, wörtlich geprüft am 24./25.11.2026).
struct LegalNorm: Identifiable {
    let id: String
    let title: String
    let source: String
    let text: String
    let inApp: String
}

/// Quellen und ihr Stand.
enum LegalSources {
    static let schulG = "SchulG NRW · BASS 1-1 · Stand 21.07.2026"
    static let apoS1 = "APO-S I · BASS 13-21 Nr. 1.1 · Stand 29.01.2026"
    static let vvApoS1 = "VV zur APO-S I · BASS 13-21 Nr. 1.2 · Stand 29.01.2026"
    static let apoGOSt = "APO-GOSt (Fassung 2010) · BASS 13-32 Nr. 3.1 · Stand 02.04.2025"
    static let voDV = "VO-DV I · Fassung ab 01.08.2022"
}

enum LegalNorms {
    static let groups: [(String, [LegalNorm])] = [
        ("Leistungsbewertung", [
            LegalNorm(id: "schulg48-2", title: "§ 48 Abs. 2 SchulG", source: LegalSources.schulG,
                      text: "„Grundlage der Leistungsbewertung sind alle … im Beurteilungsbereich ‚Schriftliche Arbeiten‘ und im Beurteilungsbereich ‚Sonstige Leistungen im Unterricht‘ erbrachten Leistungen. Beide Beurteilungsbereiche werden bei der Leistungsbewertung angemessen berücksichtigt.“",
                      inApp: "Notenbaum mit den Bereichen Schriftlich und Sonstige Mitarbeit; die Gewichte legst du fest."),
            LegalNorm(id: "schulg48-3", title: "§ 48 Abs. 3 SchulG", source: LegalSources.schulG,
                      text: "Notenstufen 1 bis 6 mit Definitionen, z. B. „gut (2) … wenn die Leistung den Anforderungen voll entspricht“.",
                      inApp: "Notenskala mit Tendenzen in Sek I und EF."),
            LegalNorm(id: "apos1-6-2", title: "§ 6 Abs. 2 APO-S I", source: LegalSources.apoS1,
                      text: "„Zum Beurteilungsbereich ‚Sonstige Leistungen‘ gehören alle im Zusammenhang mit dem Unterricht erbrachten mündlichen und praktischen Leistungen sowie gelegentliche kurze schriftliche Übungen … Die Leistungen bei der Mitarbeit im Unterricht sind bei der Beurteilung ebenso zu berücksichtigen wie die übrigen Leistungen.“",
                      inApp: "Eindrücke aus den Stunden und weitere Leistungen im Bereich Sonstige Mitarbeit."),
            LegalNorm(id: "apos1-6-3", title: "§ 6 Abs. 3 APO-S I", source: LegalSources.apoS1,
                      text: "Beide Beurteilungsbereiche „werden bei der Leistungsbewertung angemessen berücksichtigt.“",
                      inApp: "Keine feste Quote in Sek I – die Gewichte der Vorlagen sind Vorschläge."),
            LegalNorm(id: "apos1-6-5", title: "§ 6 Abs. 5 APO-S I", source: LegalSources.apoS1,
                      text: "Nicht erbrachte Leistungsnachweise sind „nach Entscheidung der Fachlehrerin oder des Fachlehrers nachzuholen oder durch eine Prüfung zu ersetzen, falls dies zur Feststellung des Leistungsstandes erforderlich ist“.",
                      inApp: "Status „nachschreiben“: zählt wie leer, bis ein Wert da ist."),
            LegalNorm(id: "vv21-1-2", title: "VV 21.1.2 zur APO-S I", source: LegalSources.vvApoS1,
                      text: "„Die Fachlehrerin oder der Fachlehrer entscheidet über die Note in ihrem oder seinem Fach … Die Note kann durch Konferenzbeschluss nicht abgeändert werden …“",
                      inApp: "„Die Note setzt du“: NoKuS speichert nur die gesetzte Note, nie den Vorschlag."),
        ]),
        ("Jahresnote Sek I und EF", [
            LegalNorm(id: "apos1-22-2", title: "§ 22 Abs. 2 APO-S I", source: LegalSources.apoS1,
                      text: "„Die Entscheidung der Versetzungskonferenz beruht auf den Leistungen … im zweiten Schulhalbjahr. Die Gesamtentwicklung während des ganzen Schuljahres und die Zeugnisnote im ersten Schulhalbjahr sind zu berücksichtigen.“",
                      inApp: "Kursmenü → Jahresnote: Anteil des 2. Halbjahres zwischen 1/2 und 2/3, von dir festgelegt; Vorschlag mit Rechenweg, die Jahresnote setzt du."),
            LegalNorm(id: "gost-9-2", title: "§ 9 Abs. 2 und 3 APO-GOSt", source: LegalSources.apoGOSt,
                      text: "„Die Gesamtentwicklung der Schülerin oder des Schülers während des ganzen Schuljahres und die Zeugnisnote im ersten Schulhalbjahr sind zu berücksichtigen.“ Grundlage sind die Leistungen „im zweiten Halbjahr der Einführungsphase seit der letzten Zeugniserteilung“.",
                      inApp: "Derselbe Regler gilt für die EF."),
        ]),
        ("Oberstufe", [
            LegalNorm(id: "gost-13-1", title: "§ 13 Abs. 1 APO-GOSt", source: LegalSources.apoGOSt,
                      text: "„Die Kursabschlussnote wird gleichwertig aus den Endnoten beider Beurteilungsbereiche gebildet. Eine rein rechnerische Bildung der Kursabschlussnote ist unzulässig, vielmehr ist die Gesamtentwicklung … im Kurshalbjahr zu berücksichtigen. Bei Kursen ohne Klausuren ist die Endnote im Beurteilungsbereich ‚Sonstige Mitarbeit‘ die Kursabschlussnote.“",
                      inApp: "Vorlage Oberstufe schriftlich: Klausuren und Sonstige Mitarbeit 50 : 50, gesperrt. Zusatzkurs: nur Sonstige Mitarbeit. Halbjahresprinzip. Der Vorschlag ist keine Note."),
            LegalNorm(id: "gost-13-3", title: "§ 13 Abs. 3 APO-GOSt", source: LegalSources.apoGOSt,
                      text: "„Etwa in der Mitte des Kurshalbjahres unterrichtet die Lehrkraft die Schülerinnen und Schüler über den bis dahin erreichten Leistungsstand.“",
                      inApp: "Quartale als Zwischenstand im Notenbuch."),
            LegalNorm(id: "gost-15-1", title: "§ 15 Abs. 1 APO-GOSt", source: LegalSources.apoGOSt,
                      text: "„Zum Beurteilungsbereich ‚Sonstige Mitarbeit‘ gehören alle im Zusammenhang mit dem Unterricht erbrachten schriftlichen, mündlichen und praktischen Leistungen mit Ausnahme der Klausuren und der Facharbeit …“",
                      inApp: "Bereich Sonstige Mitarbeit in den Oberstufen-Vorlagen."),
            LegalNorm(id: "gost-16", title: "§ 16 APO-GOSt", source: LegalSources.apoGOSt,
                      text: "EF: Notenstufen nach § 48 Abs. 3 SchulG. Qualifikationsphase: Punkte, z. B. „sehr gut (15–13 Punkte)“, „gut (12–10)“, „befriedigend (9–7)“, „ausreichend (6–5)“.",
                      inApp: "Skala Noten in der EF, Punkte 0–15 in Q1 und Q2."),
            LegalNorm(id: "vv-gost-13-4-2", title: "VV 13.4.2 zur APO-GOSt", source: LegalSources.apoGOSt,
                      text: "„Ein Kurs kann nur dann bewertet werden, wenn hinreichende Beurteilungsgrundlagen vorliegen.“",
                      inApp: "Hinweis „unsicher“ bei zu wenigen Eindrücken."),
        ]),
        ("Mahnung und Zeugnisvermerk", [
            LegalNorm(id: "schulg-50-4", title: "§ 50 Abs. 4 SchulG", source: LegalSources.schulG,
                      text: "„Ist die Versetzung … gefährdet, weil die Leistungen in einem Fach abweichend von den im letzten Zeugnis erteilten Noten nicht mehr ausreichen, so sind die Eltern schriftlich zu benachrichtigen.“",
                      inApp: "Fristen unter „Heute“: Hinweis, wenn eine Note im 2. Halbjahr auf 5 oder 6 steht, die im Halbjahreszeugnis noch ausreichend war. „Mahnung verschickt“ vermerkt das Datum."),
            LegalNorm(id: "apos1-7-4", title: "§ 7 Abs. 4 APO-S I", source: LegalSources.apoS1,
                      text: "„Die Eltern werden spätestens zehn Wochen vor dem Versetzungstermin schriftlich benachrichtigt.“",
                      inApp: "Frist der Mahnung: zehn Wochen vor dem Ende des 2. Halbjahres."),
            LegalNorm(id: "apos1-7-3", title: "§ 7 Abs. 3 APO-S I", source: LegalSources.apoS1,
                      text: "Vermerk im Halbjahreszeugnis, wenn „die Versetzung … auf Grund der Leistungen im ersten Schulhalbjahr gefährdet“ ist.",
                      inApp: "Fristen unter „Heute“ im 1. Halbjahr: „Zeugnisvermerk prüfen“ bei 5 oder 6."),
            LegalNorm(id: "gost-9-7", title: "§ 9 Abs. 7 APO-GOSt", source: LegalSources.apoGOSt,
                      text: "Information der Eltern „in der Regel zehn Wochen vor der Zeugnisausgabe“.",
                      inApp: "Frist der Mahnung in der Einführungsphase."),
        ]),
        ("Datenschutz", [
            LegalNorm(id: "vodv-2-2", title: "§ 2 Abs. 2 VO-DV I", source: LegalSources.voDV,
                      text: "Die Verarbeitung auf privaten Geräten „bedarf der schriftlichen, ein Verzeichnis der Verarbeitungstätigkeiten … enthaltenden Genehmigung durch die Schulleiterin oder den Schulleiter … Die für die Verarbeitung zugelassenen Daten ergeben sich aus der Anlage 3.“",
                      inApp: "NoKuS speichert nur Daten aus Anlage 3 (keine Geburtsdaten, Adressen, Gesundheitsdaten, Atteste); Datenbank verschlüsselt, nur auf diesem Gerät, nicht im iCloud-Backup."),
            LegalNorm(id: "vodv-9-2", title: "§ 9 Abs. 2 VO-DV I", source: LegalSources.voDV,
                      text: "„Für auf privaten digitalen Geräten gespeicherte Daten … beträgt die Aufbewahrungsfrist ein Jahr. Sie beginnt … mit Ablauf des Kalenderjahres, in dem die Schülerin oder der Schüler von der Lehrerin oder dem Lehrer nicht mehr unterrichtet wird.“",
                      inApp: "Geplant: Löschautomatik nach Fristablauf (frühestens Ende 2028 nötig)."),
            LegalNorm(id: "schulg-120-9", title: "§ 120 Abs. 9 SchulG", source: LegalSources.schulG,
                      text: "„Nur Eltern sowie die Schülerinnen und Schüler sind berechtigt, Einsicht in die sie betreffenden Unterlagen zu nehmen und Auskunft über die sie betreffenden Daten … zu erhalten …“",
                      inApp: "Geplant: Auskunft je Person als Export."),
        ]),
    ]

    static func norm(_ id: String) -> LegalNorm? {
        groups.flatMap(\.1).first { $0.id == id }
    }
}

/// Einstellungen → Rechtsgrundlagen.
struct LegalView: View {
    /// Norm, die hervorgehoben und angesprungen wird (z. B. aus dem Rechenweg)
    var highlight: String?

    var body: some View {
        ScrollViewReader { proxy in
            List {
                Section {
                    Text("Diese Regeln gelten für Schulen in Nordrhein-Westfalen. Andere Bundesländer haben eigene Vorschriften.")
                        .font(.callout.weight(.medium))
                    Text("NoKuS zitiert und verweist, es berät nicht rechtlich. Gewichte und Noten sind deine pädagogischen Entscheidungen. Gesetze und Verordnungen sind amtliche Werke (§ 5 Abs. 1 UrhG) und dürfen wörtlich wiedergegeben werden. Prüfe die Rechtsgrundlagen zu jedem Schuljahreswechsel.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
                ForEach(LegalNorms.groups, id: \.0) { group in
                    Section(group.0) {
                        ForEach(group.1) { n in
                            NormRow(norm: n, highlighted: n.id == highlight)
                                .id(n.id)
                        }
                    }
                }
                Section("Quellen und Stand") {
                    ForEach([LegalSources.schulG, LegalSources.apoS1, LegalSources.vvApoS1, LegalSources.apoGOSt, LegalSources.voDV], id: \.self) {
                        Text("NRW · \($0)").font(.footnote)
                    }
                    Text("Wörtlich geprüft an den amtlichen Texten (BASS, recht.nrw.de) am 24./25.11.2026. Für Jahrgänge nach der APO-GOSt 2027 (erstmals EF 2027/28) folgt eine eigene Fassung.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Rechtsgrundlagen")
            .onAppear {
                if let highlight { DispatchQueue.main.async { proxy.scrollTo(highlight, anchor: .top) } }
            }
        }
    }
}

private struct NormRow: View {
    let norm: LegalNorm
    let highlighted: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text("NRW").font(.caption2.weight(.bold))
                    .padding(.horizontal, 5).padding(.vertical, 1)
                    .background(Theme.accentSoft, in: RoundedRectangle(cornerRadius: 4))
                    .foregroundStyle(Theme.accent)
                Text(norm.title).font(.headline)
            }
            Text(norm.text).font(.callout)
            Label(norm.inApp, systemImage: "app.badge.checkmark")
                .font(.footnote).foregroundStyle(Theme.text2)
            Text(norm.source).font(.caption2).foregroundStyle(Theme.text3)
        }
        .padding(.vertical, 4)
        .listRowBackground(highlighted ? Theme.accentSoft : nil)
    }
}

/// Kurzer Normhinweis mit Link zur Rechtsgrundlagen-Seite (für Rechenweg und gesperrte Gewichte).
struct NormHint: View {
    let normId: String
    let summary: String

    var body: some View {
        NavigationLink {
            LegalView(highlight: normId)
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text("Regel nach NRW-Recht · \(LegalNorms.norm(normId)?.title ?? "")")
                    .font(.footnote.weight(.semibold))
                Text(summary).font(.footnote).foregroundStyle(.secondary)
            }
        }
    }
}
