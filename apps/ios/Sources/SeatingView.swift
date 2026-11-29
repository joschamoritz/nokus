import SwiftUI

/// Sitzplan derselben Stunde: gleiche Eingabe wie die Liste (DESIGN.md, Sitzplan-Kachel).
struct SeatingView: View {
    @Bindable var model: LessonModel
    let hidden: Bool

    private var columns: UInt32 { max(6, (model.entries.map(\.seatCol).max() ?? 0) + 1) }
    private var rows: UInt32 { max(1, (model.entries.map(\.seatRow).max() ?? 0) + 2) }

    var body: some View {
        ScrollView([.horizontal, .vertical]) {
            VStack(spacing: 12) {
                Text("Tafel")
                    .font(.caption).foregroundStyle(Theme.text3)
                    .frame(width: 400, height: 22)
                    .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.lineStrong, style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
                Grid(horizontalSpacing: 8, verticalSpacing: 10) {
                    ForEach(0..<Int(rows), id: \.self) { r in
                        GridRow {
                            ForEach(0..<Int(columns), id: \.self) { c in
                                cell(col: UInt32(c), row: UInt32(r))
                            }
                        }
                    }
                }
                Text("Pult")
                    .font(.caption).foregroundStyle(Theme.text3)
                    .frame(width: 160, height: 22)
                    .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.lineStrong, style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
            }
            .padding(20)
        }
    }

    @ViewBuilder
    private func cell(col: UInt32, row: UInt32) -> some View {
        if let e = model.entries.first(where: { $0.seatCol == col && $0.seatRow == row }) {
            SeatTile(entry: e,
                     selected: model.selected == e.personId || model.rearrangeSource == e.personId,
                     hidden: hidden && !(model.showSelectedInPrivacy && model.selected == e.personId),
                     markMode: model.isMarkMode,
                     onAttendance: { model.tapAttendance(e.personId) })
                .onTapGesture { model.tapPerson(e.personId) }
        } else {
            RoundedRectangle(cornerRadius: 10)
                .stroke(model.rearranging ? Theme.lineStrong : Color.clear, style: StrokeStyle(lineWidth: 1, dash: [4, 4]))
                .frame(width: 158, height: 96)
                .contentShape(Rectangle())
                .onTapGesture { model.tapEmptySeat(col: col, row: row) }
        }
    }
}

struct SeatTile: View {
    let entry: RosterEntryInfo
    let selected: Bool
    let hidden: Bool
    let markMode: Bool
    let onAttendance: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if hidden {
                RoundedRectangle(cornerRadius: 4).fill(Theme.hover).frame(width: 110, height: 14)
                Spacer()
            } else {
                HStack {
                    Text(entry.firstName)
                        .font(.system(size: 16, weight: .semibold))
                        .lineLimit(1)
                    Spacer()
                    if markMode {
                        Image(systemName: entry.marks.isEmpty ? "square" : "checkmark.square.fill")
                            .foregroundStyle(entry.marks.isEmpty ? Theme.text3 : Theme.accent)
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
                    }
                    ValueChip(value: entry.impression, placeholder: selected && entry.attendance != "absent")
                }
            }
        }
        .padding(10)
        .frame(width: 158, height: 96)
        .background(RoundedRectangle(cornerRadius: 10).fill(entry.attendance == "absent" ? Theme.sunk : Color(uiColor: .systemBackground)))
        .overlay(RoundedRectangle(cornerRadius: 10)
            .stroke(selected ? Theme.accent : Theme.lineStrong,
                    style: StrokeStyle(lineWidth: selected ? 2.5 : 1, dash: entry.attendance == "absent" ? [4, 3] : [])))
        .contentShape(Rectangle())
    }
}
