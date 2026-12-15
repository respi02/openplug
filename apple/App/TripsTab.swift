import OpenPlugBLE
import SwiftUI

/// A row of the log: a trip (finished or in progress) or a refuel.
private enum Entry: Identifiable {
    case trip(TripRecord, running: Bool)
    case refuel(RefuelRecord)

    var timeMs: UInt64 {
        switch self {
        case .trip(let t, _): return t.startMs
        case .refuel(let r): return r.timeMs
        }
    }

    var id: String {
        switch self {
        case .trip(let t, _): return "t\(t.startMs)"
        case .refuel(let r): return "r\(r.timeMs)"
        }
    }

    var day: Date { Calendar.current.startOfDay(for: Date(timeIntervalSince1970: Double(timeMs) / 1000)) }
}

struct TripsTab: View {
    @EnvironmentObject private var model: DongleModel
    @State private var period = 1
    @State private var filter = TripFilter.all
    /// Picking trips for the actions in the selection bar.
    @State private var selecting = false
    @State private var selected: Set<UInt64> = []
    @State private var confirmDelete = false
    /// The trips whose tags are being edited from a row's menu.
    @State private var tagging: [UInt64]?

    var body: AnyView {
        let calendar = Calendar.current
        let now = Date()
        let today = calendar.startOfDay(for: now)
        let from: Date = {
            switch period {
            case 0: return calendar.date(byAdding: .day, value: -6, to: today)!
            case 1: return calendar.date(from: calendar.dateComponents([.year, .month], from: now))!
            default: return calendar.date(from: calendar.dateComponents([.year], from: now))!
            }
        }()
        let fromMs = UInt64(from.timeIntervalSince1970 * 1000)
        let j = model.journal
        let inPeriod = j.trips.filter { $0.startMs >= fromMs }
        let trips = inPeriod.filter(filter.matches)
        let filtered = filter != .all
        let entries: [Entry] = ((filtered ? [] : j.active.map { [Entry.trip($0, running: true)] } ?? [])
            + trips.map { Entry.trip($0, running: false) }
            + (filtered ? [] : j.refuels.filter { $0.timeMs >= fromMs }.map(Entry.refuel)))
            .sorted { $0.timeMs > $1.timeMs }
        let usedTags = j.tags.filter { tag in inPeriod.contains { $0.tags.contains(tag) } }
        let days = Dictionary(grouping: entries, by: \.day).sorted { $0.key > $1.key }

        #if DEBUG
        // `--detail` opens the newest trip directly (for scripted checks)
        if CommandLine.arguments.contains("--detail"), let trip = j.active ?? j.trips.first {
            return AnyView(TripDetail(trip: trip))
        }
        #endif
        return AnyView(NavigationStack {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 14) {
                HStack {
                    ScreenTitle("Trips")
                    Spacer()
                    if !j.trips.isEmpty {
                        Button(selecting ? "Done" : "Select") {
                            selecting.toggle()
                            selected = []
                        }
                        .fontWeight(.semibold)
                    }
                }
                if let problem = model.journalProblem {
                    Text("Trips are not being recorded: \(problem)").foregroundStyle(.red)
                }
                Picker("Period", selection: $period) {
                    Text("7 days").tag(0)
                    Text(now.formatted(.dateTime.month(.wide))).tag(1)
                    Text(now.formatted(.dateTime.year())).tag(2)
                }
                .pickerStyle(.segmented)

                if !usedTags.isEmpty || inPeriod.contains(where: { $0.kind == .unset }) {
                    FilterChips(filter: $filter, tags: usedTags, hasUnfiled: inPeriod.contains { $0.kind == .unset })
                }

                if selecting {
                    let visible = Set(trips.map(\.startMs))
                    HStack {
                        Text(selected.isEmpty ? "Tap trips to select them" : "\(selected.count) selected")
                            .font(.subheadline.weight(.semibold))
                        Spacer()
                        Button(visible.isSubset(of: selected) && !visible.isEmpty ? "Deselect all" : "Select all") {
                            selected = visible.isSubset(of: selected) ? selected.subtracting(visible) : selected.union(visible)
                        }
                        .font(.subheadline.weight(.semibold))
                    }
                } else {
                    Summary(trips: trips)
                }

                if entries.isEmpty {
                    Text("No trips in this period. A trip starts when the car moves while OpenPlug is connected, and ends 15 minutes after the connection drops.")
                        .font(.subheadline).foregroundStyle(Palette.quiet)
                }
                ForEach(days, id: \.key) { day, rows in
                    VStack(alignment: .leading, spacing: 8) {
                        Caption(label(day, today: today).uppercased())
                        Panel {
                            ForEach(Array(rows.enumerated()), id: \.element.id) { i, entry in
                                if i > 0 { Divider().overlay(Palette.line).padding(.vertical, 12) }
                                switch entry {
                                case .trip(let trip, let running):
                                    tripRow(trip, running: running)
                                case .refuel(let refuel): RefuelRow(refuel: refuel)
                                }
                            }
                        }
                    }
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)
        }
        .background(Palette.ground)
        .safeAreaInset(edge: .bottom) {
            if selecting {
                SelectionBar(starts: Array(selected)) { confirmDelete = true }
            }
        }
        .confirmationDialog(selected.count == 1 ? "Delete this trip and its route?" : "Delete \(selected.count) trips and their routes?",
                            isPresented: $confirmDelete, titleVisibility: .visible) {
            Button("Delete", role: .destructive) {
                model.deleteTrips(Array(selected))
                selected = []
            }
        }
        .sheet(isPresented: Binding(get: { tagging != nil }, set: { if !$0 { tagging = nil } })) {
            TagPicker(starts: tagging ?? [])
        }
        #if DEBUG
        .onAppear {
            // `--select` / `--tags`: the selection with the three newest trips (scripted checks)
            guard CommandLine.arguments.contains("--select") || CommandLine.arguments.contains("--tags") else { return }
            selecting = true
            selected = Set(model.journal.trips.prefix(3).map(\.startMs))
            if CommandLine.arguments.contains("--tags") { tagging = Array(selected) }
        }
        #endif
        .onChange(of: period) { selected = [] }
        .onChange(of: filter) { selected = [] }
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
        })
    }

    /// A trip in the log: opens its details, or (while selecting) is picked; a long
    /// press offers the actions for it alone.
    @ViewBuilder private func tripRow(_ trip: TripRecord, running: Bool) -> some View {
        if selecting {
            Button {
                if running { return }
                if selected.contains(trip.startMs) { selected.remove(trip.startMs) } else { selected.insert(trip.startMs) }
            } label: {
                TripRow(trip: trip, running: running, selected: running ? nil : selected.contains(trip.startMs))
            }
            .buttonStyle(.plain)
            .opacity(running ? 0.5 : 1)
        } else {
            NavigationLink {
                TripDetail(trip: trip)
            } label: {
                TripRow(trip: trip, running: running)
            }
            .buttonStyle(.plain)
            .contextMenu {
                if !running {
                    Button { selecting = true; selected = [trip.startMs] } label: { Label("Select", systemImage: "checkmark.circle") }
                    Button { model.setKind([trip.startMs], .business) } label: { Label("Business", systemImage: "briefcase") }
                    Button { model.setKind([trip.startMs], .private) } label: { Label("Private", systemImage: "house") }
                    Button { tagging = [trip.startMs] } label: { Label("Tags…", systemImage: "tag") }
                    Button(role: .destructive) { selected = [trip.startMs]; confirmDelete = true } label: {
                        Label("Delete", systemImage: "trash")
                    }
                }
            }
        }
    }

    private func label(_ day: Date, today: Date) -> String {
        let calendar = Calendar.current
        if day == today { return "Today" }
        if day == calendar.date(byAdding: .day, value: -1, to: today) { return "Yesterday" }
        return day.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated))
    }
}

private struct Summary: View {
    let trips: [TripRecord]

    var body: some View {
        let distance = trips.reduce(0) { $0 + $1.distanceKm }
        let moving = trips.reduce(UInt64(0)) { $0 + $1.movingS }
        let withFuel = trips.filter { $0.fuelUsedL != nil }
        let fuel = withFuel.reduce(0) { $0 + ($1.fuelUsedL ?? 0) }
        let fuelDistance = withFuel.reduce(0) { $0 + $1.distanceKm }
        Panel {
            HStack {
                stat(km(distance), trips.count == 1 ? "1 trip" : "\(trips.count) trips")
                stat(duration(moving), "driving")
            }
            HStack {
                stat(fuel > 0 ? litres(fuel) : "–", "fuel used")
                stat(fuel > 0 && fuelDistance >= 1 ? number(fuel / fuelDistance * 100, 1) : "–", "l/100 km average")
            }
            .padding(.top, 14)
            let business = trips.filter { $0.kind == .business }.reduce(0) { $0 + $1.distanceKm }
            let personal = trips.filter { $0.kind == .private }.reduce(0) { $0 + $1.distanceKm }
            if business > 0 || personal > 0 {
                let open = max(0, distance - business - personal)
                Caption([(business, "business"), (personal, "private"), (open, "not filed")]
                    .filter { $0.0 >= 0.05 }.map { km($0.0) + " " + $0.1 }.joined(separator: " · "))
                    .padding(.top, 12)
            }
        }
    }

    private func stat(_ value: String, _ label: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(value).font(.system(size: 24, weight: .semibold, design: .rounded)).monospacedDigit()
            Text(label).font(.caption).foregroundStyle(Palette.quiet)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct TripRow: View {
    let trip: TripRecord
    let running: Bool
    /// While selecting: whether the trip is picked (nil when it cannot be).
    var selected: Bool?

    var body: some View {
        HStack {
            if let selected {
                Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: 22))
                    .foregroundStyle(selected ? Palette.accent : Palette.quiet)
                    .padding(.trailing, 6)
            }
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(clock(trip.startMs) + " – " + (running ? "now" : clock(trip.endMs))).fontWeight(.semibold)
                    if trip.kind != .unset { KindBadge(kind: trip.kind) }
                }
                if let place = places { Text(place).font(.subheadline).lineLimit(1) }
                Text(details).font(.subheadline).foregroundStyle(Palette.quiet)
                if !trip.note.isEmpty {
                    Text(trip.note).font(.subheadline).italic().foregroundStyle(Palette.quiet).lineLimit(2)
                }
                if !trip.tags.isEmpty { TagLine(tags: trip.tags) }
            }
            Spacer()
            Text(km(trip.distanceKm)).font(.system(size: 20, weight: .semibold, design: .rounded)).monospacedDigit()
            if selected == nil {
                Image(systemName: "chevron.right").font(.footnote.weight(.semibold)).foregroundStyle(Palette.quiet)
            }
        }
        .contentShape(Rectangle())
    }

    /// "Brno → Blansko": the towns (or streets) of the ends, when looked up.
    private var places: String? {
        func short(_ a: String?) -> String? { a.nonEmpty.map { $0.components(separatedBy: ", ").last ?? $0 } }
        switch (short(trip.startAddress), short(trip.endAddress)) {
        case let (a?, b?) where a == b:
            // a trip within one town: the streets say more
            let streets = [trip.startAddress, trip.endAddress].compactMap { $0?.components(separatedBy: ", ").first }
            return streets.joined(separator: " → ")
        case let (a?, b?): return a + " → " + b
        case let (a?, nil): return a
        case let (nil, b?): return b
        default: return nil
        }
    }

    private var details: String {
        var parts = [duration(trip.movingS)]
        if let c = trip.consumptionLPer100km { parts.append(number(c, 1) + " l/100 km") }
        if running { parts.append("in progress") }
        return parts.joined(separator: " · ")
    }
}

struct KindBadge: View {
    let kind: TripKind

    var body: some View {
        let business = kind == .business
        Text(business ? "Business" : "Private")
            .font(.caption2.weight(.semibold))
            .padding(.horizontal, 7).padding(.vertical, 2)
            .background(business ? Palette.accentSoft : Palette.chip, in: Capsule())
            .foregroundStyle(business ? Palette.onAccentSoft : Palette.quiet)
    }
}

private struct RefuelRow: View {
    let refuel: RefuelRecord

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: "fuelpump")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(Palette.amber)
                .frame(width: 32, height: 32)
                .background(Palette.amberSoft, in: RoundedRectangle(cornerRadius: 10))
            VStack(alignment: .leading, spacing: 2) {
                Text("Refuel").fontWeight(.semibold)
                Text(clock(refuel.timeMs) + (refuel.odometerKm.map { " · at \(number($0, 0)) km" } ?? ""))
                    .font(.subheadline).foregroundStyle(Palette.quiet)
            }
            Spacer()
            Text("+" + litres(refuel.litres)).fontWeight(.semibold).foregroundStyle(Palette.amber).monospacedDigit()
        }
    }
}
