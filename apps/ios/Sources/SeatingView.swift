import SwiftUI

/// Sitzplan derselben Stunde: gleiche Eingabe wie die Liste (DESIGN.md, Sitzplan-Kachel).
/// Raster, Tafel und Pult stellst du unter „Sitzplan-Raum“ ein; Personen ziehst du auf andere Plätze
/// (oder „Umsetzen“: Person antippen, dann Ziel).
struct SeatingView: View {
    @Bindable var model: LessonModel
    let hidden: Bool

    private var layout: SeatLayoutInfo {
        model.seatLayout ?? SeatLayoutInfo(cols: 6, rows: 5, board: "top", desk: "right")
    }
    private var columns: UInt32 { max(layout.cols, (model.entries.map(\.seatCol).max() ?? 0) + 1) }
    private var rows: UInt32 { max(layout.rows, (model.entries.map(\.seatRow).max() ?? 0) + 1) }

    var body: some View {
        GeometryReader { geo in
            let spacing: CGFloat = 8
            let n = CGFloat(columns)
            let tile = min(170, max(96, (geo.size.width - 40 - spacing * (n - 1)) / n))
            let gridWidth = tile * n + spacing * (n - 1)
            ScrollView([.horizontal, .vertical]) {
                VStack(spacing: 14) {
                    if layout.board == "top" { front(width: gridWidth) }
                    Grid(horizontalSpacing: spacing, verticalSpacing: 10) {
                        ForEach(0..<Int(rows), id: \.self) { r in
                            GridRow {
                                ForEach(0..<Int(columns), id: \.self) { c in
                                    cell(col: UInt32(c), row: UInt32(r), width: tile)
                                }
                            }
                        }
                    }
                    if layout.board == "bottom" { front(width: gridWidth) }
                }
                .padding(20)
                .frame(minWidth: geo.size.width)
            }
        }
    }

    /// Tafel mit Pult auf der gewählten Seite (mittig: Pult vor der Tafel).
    @ViewBuilder
    private func front(width: CGFloat) -> some View {
        let board = Text("Tafel")
            .font(.caption.weight(.medium)).foregroundStyle(Theme.text2)
            .frame(maxWidth: .infinity, minHeight: 26)
            .background(Theme.sunk, in: RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.lineStrong))
        if layout.desk == "center" {
            VStack(spacing: 8) {
                if layout.board == "top" { board; desk } else { desk; board }
            }
            .frame(width: width)
        } else {
            HStack(spacing: 12) {
                if layout.desk == "left" { desk }
                board
                if layout.desk == "right" { desk }
            }
            .frame(width: width)
        }
    }

    private var desk: some View {
        Text("Pult")
            .font(.caption).foregroundStyle(Theme.text3)
            .frame(width: 110, height: 26)
            .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.lineStrong, style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
    }

    @ViewBuilder
    private func cell(col: UInt32, row: UInt32, width: CGFloat) -> some View {
        if let e = model.entries.first(where: { $0.seatCol == col && $0.seatRow == row }) {
            SeatTile(entry: e,
                     selected: model.selected == e.personId || model.rearrangeSource == e.personId,
                     hidden: hidden && !(model.showSelectedInPrivacy && model.selected == e.personId),
                     markMode: model.isMarkMode,
                     onAttendance: { model.tapAttendance(e.personId) },
                     width: width)
                .onTapGesture { model.tapPerson(e.personId) }
                .personAccessibility(model: model, entry: e,
                                     hidden: hidden && !(model.showSelectedInPrivacy && model.selected == e.personId))
                .contextMenu { LateMenu(model: model, personId: e.personId) }
                .draggable(e.personId)
                .dropDestination(for: String.self) { items, _ in
                    guard let id = items.first, id != e.personId else { return false }
                    model.moveSeat(id, col: col, row: row)
                    return true
                }
        } else {
            RoundedRectangle(cornerRadius: 10)
                .stroke(Theme.line, style: StrokeStyle(lineWidth: 1, dash: [4, 4]))
                .frame(width: width, height: 96)
                .contentShape(Rectangle())
                .onTapGesture { model.tapEmptySeat(col: col, row: row) }
                // Nur beim Umsetzen ein Ziel; sonst für VoiceOver unsichtbar (M7)
                .accessibilityElement()
                .accessibilityLabel(Text("Freier Platz, Reihe \(row + 1), Platz \(col + 1)"))
                .accessibilityAddTraits(.isButton)
                .accessibilityHidden(!model.rearranging)
                .dropDestination(for: String.self) { items, _ in
                    guard let id = items.first else { return false }
                    model.moveSeat(id, col: col, row: row)
                    return true
                }
        }
    }
}

/// Raum des Sitzplans: Rastergröße, Tafel oben oder unten, Pult links/mittig/rechts.
struct SeatRoomSheet: View {
    let model: LessonModel
    @State private var cols: UInt32 = 6
    @State private var rows: UInt32 = 5
    @State private var board = "top"
    @State private var desk = "right"
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section("Raster") {
                    Stepper("\(cols) Plätze nebeneinander", value: $cols, in: 2...12)
                    Stepper("\(rows) Reihen", value: $rows, in: 1...12)
                }
                Section("Tafel und Pult") {
                    Picker("Tafel", selection: $board) {
                        Text("oben").tag("top")
                        Text("unten").tag("bottom")
                    }
                    .pickerStyle(.segmented)
                    Picker("Pult", selection: $desk) {
                        Text("links").tag("left")
                        Text("mittig").tag("center")
                        Text("rechts").tag("right")
                    }
                    .pickerStyle(.segmented)
                }
                Section {
                    Text("Personen ziehst du im Sitzplan mit dem Finger auf einen anderen Platz; ein besetzter Platz wird getauscht. Wird das Raster kleiner, rücken Personen außerhalb auf freie Plätze.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
                if let m = model.app.message { Text(m).foregroundStyle(Theme.neg) }
            }
            .navigationTitle("Sitzplan-Raum")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sichern") {
                        model.saveSeatLayout(SeatLayoutInfo(cols: cols, rows: rows, board: board, desk: desk))
                        if model.app.message == nil { dismiss() }
                    }
                }
            }
            .onAppear {
                if let l = model.seatLayout {
                    cols = l.cols
                    rows = l.rows
                    board = l.board
                    desk = l.desk
                }
            }
        }
    }
}

struct SeatTile: View {
    let entry: RosterEntryInfo
    let selected: Bool
    let hidden: Bool
    let markMode: Bool
    let onAttendance: () -> Void
    var width: CGFloat = 158
    /// Kachelhöhe 96 pt, wächst mit Dynamic Type (M2)
    @ScaledMetric(relativeTo: .callout) private var height: CGFloat = 96

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if hidden {
                RoundedRectangle(cornerRadius: 4).fill(Theme.hover).frame(width: width * 0.7, height: 14)
                Spacer()
            } else {
                HStack {
                    // `.callout` ≈ 16 pt, wächst mit Dynamic Type (M1)
                    Text(entry.firstName)
                        .font(.callout.weight(.semibold))
                        .lineLimit(2)
                    Spacer()
                    if markMode {
                        // Zustand sagt VoiceOver am Element der Kachel („HA fehlt“)
                        Image(systemName: entry.marks.isEmpty ? "square" : "checkmark.square.fill")
                            .foregroundStyle(entry.marks.isEmpty ? Theme.text3 : Theme.accent)
                            .accessibilityHidden(true)
                    }
                }
                Text(entry.lastName).font(.caption).foregroundStyle(Theme.text2).lineLimit(1)
                Spacer(minLength: 0)
                HStack {
                    AttendanceButton(state: entry.attendance, minutes: entry.lateMinutes, action: onAttendance)
                    Spacer()
                    ForEach(entry.marks, id: \.self) { m in
                        Image(systemName: m == "homework_missing" ? "book.closed" : "backpack")
                            .font(.caption).foregroundStyle(Theme.text2)
                            .accessibilityLabel(Text(m == "homework_missing" ? "HA fehlt" : "Material fehlt"))
                    }
                    ValueChip(value: entry.impression, placeholder: selected && entry.attendance != "absent")
                }
            }
        }
        .padding(10)
        // Feste, aber mitwachsende Höhe: Name oben, Anwesenheit und Wert unten bleiben an ihrem Platz
        .frame(width: width, height: max(96, height))
        .background(RoundedRectangle(cornerRadius: 10).fill(entry.attendance == "absent" ? Theme.sunk : Color(uiColor: .systemBackground)))
        .overlay(RoundedRectangle(cornerRadius: 10)
            .stroke(selected ? Theme.accent : Theme.lineStrong,
                    style: StrokeStyle(lineWidth: selected ? 2.5 : 1, dash: entry.attendance == "absent" ? [4, 3] : [])))
        .contentShape(Rectangle())
    }
}
