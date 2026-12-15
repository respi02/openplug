import OpenPlugBLE
import SwiftUI

/// The tags of one or more trips: tapping a tag puts it on all of them, or takes it off
/// when all of them have it. New tags are typed in; the driver's own can be deleted.
struct TagPicker: View {
    /// The finished trips being tagged (by start).
    let starts: [UInt64]
    @EnvironmentObject private var model: DongleModel
    @Environment(\.dismiss) private var dismiss
    @State private var newTag = ""
    private static let predefined = Set(predefinedTags())

    var body: some View {
        NavigationStack {
            List {
                Section {
                    ForEach(model.journal.tags, id: \.self) { tag in
                        row(tag)
                    }
                } footer: {
                    Text("Swipe a tag of your own to delete it from every trip.")
                }
                Section {
                    HStack {
                        TextField("New tag", text: $newTag).onSubmit(add)
                        Button("Add", action: add)
                            .disabled(newTag.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                }
            }
            .navigationTitle(starts.count == 1 ? "Tags" : "Tags for \(starts.count) trips")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
        }
    }

    private func row(_ tag: String) -> some View {
        let n = trips.filter { $0.tags.contains(tag) }.count
        let all = n == trips.count && n > 0
        return Button {
            model.tag(starts, tag, on: !all)
        } label: {
            HStack {
                Image(systemName: n == 0 ? "circle" : all ? "checkmark.circle.fill" : "minus.circle.fill")
                    .foregroundStyle(n == 0 ? Palette.quiet : Palette.accent)
                Text(tag).foregroundStyle(.primary)
                Spacer()
                if n > 0 && !all {
                    Text("\(n) of \(trips.count)").font(.caption).foregroundStyle(Palette.quiet)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .swipeActions {
            if !Self.predefined.contains(tag) {
                Button("Delete", role: .destructive) { model.deleteTag(tag) }
            }
        }
    }

    private var trips: [TripRecord] { model.journal.trips.filter { starts.contains($0.startMs) } }

    private func add() {
        let tag = newTag
        newTag = ""
        if starts.isEmpty { model.addTag(tag) } else { model.tag(starts, tag, on: true) }
    }
}

/// A trip's tags in one line.
struct TagLine: View {
    let tags: [String]

    var body: some View {
        Label(tags.joined(separator: " · "), systemImage: "tag")
            .font(.subheadline)
            .foregroundStyle(Palette.accent)
            .labelStyle(TightLabel())
            .lineLimit(1)
    }
}

private struct TightLabel: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 4) {
            configuration.icon.font(.caption)
            configuration.title
        }
    }
}

/// Which trips the log shows.
enum TripFilter: Hashable {
    case all
    /// Not filed as business or private yet.
    case unfiled
    case tag(String)

    func matches(_ trip: TripRecord) -> Bool {
        switch self {
        case .all: return true
        case .unfiled: return trip.kind == .unset
        case .tag(let t): return trip.tags.contains(t)
        }
    }
}

/// The filters above the log: all trips, the unfiled ones, each tag in use.
struct FilterChips: View {
    @Binding var filter: TripFilter
    let tags: [String]
    let hasUnfiled: Bool

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                chip("All", .all)
                if hasUnfiled || filter == .unfiled { chip("Not filed", .unfiled) }
                ForEach(tags, id: \.self) { chip($0, .tag($0)) }
            }
        }
    }

    private func chip(_ title: String, _ value: TripFilter) -> some View {
        let on = filter == value
        return Button { filter = value } label: {
            Text(title)
                .font(.subheadline.weight(.semibold))
                .padding(.horizontal, 12).padding(.vertical, 6)
                .background(on ? Palette.accent : Palette.chip, in: Capsule())
                .foregroundStyle(on ? Color.white : Color.primary)
        }
        .buttonStyle(.plain)
    }
}

/// What can be done to the selected trips.
struct SelectionBar: View {
    let starts: [UInt64]
    let onDelete: () -> Void
    @EnvironmentObject private var model: DongleModel
    @State private var tagging = false

    var body: some View {
        let none = starts.isEmpty
        HStack {
            action("Business", "briefcase") { model.setKind(starts, .business) }
            action("Private", "house") { model.setKind(starts, .private) }
            action("Tags", "tag") { tagging = true }
            if let csv = none ? nil : model.exportCsv(of: starts) {
                ShareLink(item: csv, subject: Text("OpenPlug trips")) { label("Export", "square.and.arrow.up") }
            } else {
                label("Export", "square.and.arrow.up").opacity(0.4)
            }
            action("Delete", "trash", role: .destructive, perform: onDelete)
        }
        .disabled(none)
        .padding(.horizontal, 12).padding(.vertical, 10)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 20))
        .padding(.horizontal, 16).padding(.bottom, 8)
        .sheet(isPresented: $tagging) { TagPicker(starts: starts) }
    }

    private func action(_ title: String, _ icon: String, role: ButtonRole? = nil, perform: @escaping () -> Void) -> some View {
        Button(role: role, action: perform) { label(title, icon, tint: role == .destructive ? .red : Palette.accent) }
            .buttonStyle(.plain)
    }

    private func label(_ title: String, _ icon: String, tint: Color = Palette.accent) -> some View {
        VStack(spacing: 3) {
            Image(systemName: icon).font(.system(size: 17, weight: .semibold))
            Text(title).font(.caption2.weight(.semibold))
        }
        .frame(maxWidth: .infinity)
        .foregroundStyle(starts.isEmpty ? Palette.quiet : tint)
    }
}
