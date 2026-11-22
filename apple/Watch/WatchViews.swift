import MapKit
import SwiftUI

// The watch app: the car (fuel, range, what it is doing), the trip in progress or the
// last one, where it is parked, and the latest trips — one page each, scrolled with the
// Digital Crown.

private let accent = Color(red: 0x7C / 255, green: 0xC7 / 255, blue: 0xE8 / 255)
private let petrol = Color(red: 0x0B / 255, green: 0x6E / 255, blue: 0x99 / 255)
private let amber = Color(red: 0xF0 / 255, green: 0xB4 / 255, blue: 0x6A / 255)

private func km(_ v: Double) -> String { CarSnapshot.km(v) }
private func clock(_ d: Date) -> String { d.formatted(date: .omitted, time: .shortened) }
private func minutes(_ m: Int) -> String { m < 60 ? "\(m) min" : "\(m / 60) h \(m % 60) min" }

struct WatchRoot: View {
    @EnvironmentObject private var model: WatchModel

    var body: some View {
        if let p = model.payload {
            // the "2 h ago" texts move on by themselves
            TimelineView(.periodic(from: .now, by: 60)) { context in
                Pages(payload: p, entry: CarEntry(date: context.date, car: p.car))
            }
        } else {
            ContentUnavailableView {
                Label("No car yet", systemImage: "car.fill")
            } description: {
                Text("Open OpenPlug on your iPhone; the watch shows what it knows about the car.")
            }
        }
    }
}

private struct Pages: View {
    let payload: WatchPayload
    let entry: CarEntry
    #if DEBUG
    // `--page trip|parked|trips` opens on that page (for scripted checks)
    @State private var page = CommandLine.arguments.firstIndex(of: "--page")
        .flatMap { i in CommandLine.arguments.dropFirst(i + 1).first } ?? "car"
    #else
    @State private var page = "car"
    #endif

    private var car: CarSnapshot { payload.car }
    private var parked: CLLocationCoordinate2D? {
        guard entry.link == .waiting, let lat = car.parkedLat, let lon = car.parkedLon else { return nil }
        return CLLocationCoordinate2D(latitude: lat, longitude: lon)
    }

    var body: some View {
        TabView(selection: $page) {
            CarPage(entry: entry)
                .containerBackground((car.lowFuel ? amber : petrol).gradient, for: .tabView)
                .tag("car")
            TripPage(payload: payload, entry: entry)
                .containerBackground(petrol.gradient, for: .tabView)
                .tag("trip")
            if let parked {
                ParkedPage(at: parked, entry: entry).tag("parked")
            }
            if !payload.trips.isEmpty {
                TripsPage(trips: payload.trips, live: entry.link == .driving || entry.link == .paused).tag("trips")
            }
        }
        .tabViewStyle(.verticalPage)
    }
}

private struct CarPage: View {
    let entry: CarEntry

    var body: some View {
        NavigationStack {
            VStack(spacing: 6) {
                Gauge(value: entry.car?.fuelFraction ?? 0) {
                    Image(systemName: "fuelpump.fill")
                } currentValueLabel: {
                    Text(entry.fuelText).font(.system(.title3, design: .rounded).weight(.semibold))
                }
                .gaugeStyle(.circular)
                .tint(entry.car?.lowFuel == true ? amber : accent)
                .scaleEffect(1.3)
                .padding(.vertical, 10)
                if let range = entry.rangeText {
                    Text(range + " range").font(.footnote).foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
                Label(entry.status, systemImage: entry.statusIcon)
                    .font(.footnote.weight(.semibold))
                    .lineLimit(1)
                if let detail = entry.detail, !detail.isEmpty {
                    Text(detail).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            .frame(maxWidth: .infinity)
            .navigationTitle("My car")
        }
    }
}

private struct TripPage: View {
    let payload: WatchPayload
    let entry: CarEntry

    var body: some View {
        let live = entry.link == .driving || entry.link == .paused
        let trip = payload.trips.first.flatMap { live || payload.car.tripKm == nil ? $0 : nil }
        NavigationStack {
            VStack(alignment: .leading, spacing: 4) {
                if let trip {
                    Text(km(live ? payload.car.tripKm ?? trip.km : trip.km))
                        .font(.system(size: 40, weight: .semibold, design: .rounded))
                        .minimumScaleFactor(0.6).lineLimit(1)
                    Text(live && entry.link == .paused ? "Paused · carries on within 15 min"
                         : live ? "since " + clock(trip.start) : clock(trip.start) + " – " + clock(trip.end))
                        .font(.footnote).foregroundStyle(.secondary)
                    Spacer(minLength: 0)
                    if !live || trip.movingMin > 0 { Text(minutes(trip.movingMin) + " driving").font(.footnote) }
                    if let c = trip.consumption {
                        Text(c.formatted(.number.precision(.fractionLength(1))) + " l/100 km").font(.footnote)
                    }
                    if let from = trip.from, let to = trip.to {
                        Text(from + " → " + to).font(.caption2).foregroundStyle(.secondary).lineLimit(2)
                    }
                } else {
                    Text("No trips yet").foregroundStyle(.secondary)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .navigationTitle(live ? (entry.link == .paused ? "Trip paused" : "Trip") : "Last trip")
        }
    }
}

private struct ParkedPage: View {
    let at: CLLocationCoordinate2D
    let entry: CarEntry

    var body: some View {
        NavigationStack {
            Map(initialPosition: .region(MKCoordinateRegion(center: at, latitudinalMeters: 350, longitudinalMeters: 350))) {
                Marker("Car", systemImage: "car.fill", coordinate: at).tint(petrol)
            }
            .overlay(alignment: .bottom) {
                if let detail = entry.detail, !detail.isEmpty {
                    Text(detail)
                        .font(.caption2.weight(.semibold))
                        .lineLimit(1)
                        .padding(.horizontal, 8).padding(.vertical, 4)
                        .background(.ultraThinMaterial, in: Capsule())
                        .padding(.bottom, 4)
                }
            }
            .navigationTitle("Parked")
        }
    }
}

private struct TripsPage: View {
    let trips: [WatchPayload.Trip]
    /// Whether the first one is the trip in progress.
    let live: Bool

    var body: some View {
        NavigationStack {
            List(Array((live ? trips.dropFirst() : trips[...]).enumerated()), id: \.offset) { _, t in
                VStack(alignment: .leading, spacing: 2) {
                    HStack {
                        Text(km(t.km)).font(.headline)
                        Spacer()
                        Text(t.start.formatted(.dateTime.weekday(.abbreviated))).font(.caption2).foregroundStyle(.secondary)
                    }
                    Text(clock(t.start) + " – " + clock(t.end) + " · " + minutes(t.movingMin))
                        .font(.caption2).foregroundStyle(.secondary)
                    if let from = t.from, let to = t.to {
                        Text(from + " → " + to).font(.caption2).lineLimit(1)
                    }
                    if let kind = t.kind {
                        Text(kind).font(.caption2.weight(.semibold)).foregroundStyle(kind == "Business" ? accent : .secondary)
                    }
                }
            }
            .navigationTitle("Trips")
        }
    }
}
