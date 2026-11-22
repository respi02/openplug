#if os(iOS) || os(watchOS)
import SwiftUI
import WidgetKit

// The car's timeline and the small widgets that the iPhone's lock screen and the
// watch's faces (complications) share. The phone's app writes the state
// (`CarSnapshot`); on the watch, the watch app keeps a copy of it.

struct CarEntry: TimelineEntry {
    let date: Date
    let car: CarSnapshot?
}

struct CarProvider: TimelineProvider {
    func placeholder(in context: Context) -> CarEntry { CarEntry(date: Date(), car: .preview) }

    func getSnapshot(in context: Context, completion: @escaping (CarEntry) -> Void) {
        completion(CarEntry(date: Date(), car: context.isPreview ? (CarSnapshot.load() ?? .preview) : CarSnapshot.load()))
    }

    /// One entry per step of the "2 h ago" texts; the app reloads when the car changes.
    func getTimeline(in context: Context, completion: @escaping (Timeline<CarEntry>) -> Void) {
        let car = CarSnapshot.load()
        let now = Date()
        let steps = (0..<6).map { Double($0) * 10 * 60 } + (1...23).map { Double($0) * 3600 }
        completion(Timeline(entries: steps.map { CarEntry(date: now.addingTimeInterval($0), car: car) }, policy: .atEnd))
    }
}

// MARK: - what the entry says

extension CarEntry {
    /// A paused trip that the app has not been able to close yet is over after 15 min.
    var link: CarSnapshot.Link? {
        guard let car else { return nil }
        if car.link == .paused, let seen = car.seenAt, date.timeIntervalSince(seen) > 15 * 60 { return .waiting }
        return car.link
    }

    var status: String {
        guard let car, let link else { return "Open OpenPlug" }
        var c = car
        c.link = link
        return c.status
    }

    /// "2 h ago", as of this entry.
    func ago(_ d: Date?) -> String? {
        guard let d else { return nil }
        if date.timeIntervalSince(d) < 60 { return "just now" }
        let f = RelativeDateTimeFormatter()
        f.unitsStyle = .abbreviated
        return f.localizedString(for: d, relativeTo: date)
    }

    /// The second line: where it stands, or what the trip has done so far.
    var detail: String? {
        guard let car, let link else { return nil }
        switch link {
        case .driving, .connected: return car.tripStartedAt.map { "since " + $0.formatted(date: .omitted, time: .shortened) }
        case .paused: return car.tripKm.map { CarSnapshot.km($0) + " so far" }
        case .waiting: return [car.parkedPlace, ago(car.parkedAt ?? car.seenAt)].compactMap { $0 }.joined(separator: " · ")
        case .off, .notSetUp: return ago(car.seenAt).map { "seen " + $0 }
        }
    }

    var fuelText: String {
        guard let f = car?.fuelFraction else { return car?.fuelL.map { $0.formatted(.number.precision(.fractionLength(0))) + " l" } ?? "–" }
        return "\(Int((f * 100).rounded())) %"
    }

    var rangeText: String? { car?.rangeKm.map { $0.formatted(.number.precision(.fractionLength(0))) + " km" } }

    var statusIcon: String {
        switch link {
        case .driving: "steeringwheel"
        case .connected: "antenna.radiowaves.left.and.right"
        case .paused: "pause.circle.fill"
        case .waiting: "parkingsign.circle.fill"
        default: "car.fill"
        }
    }
}

// MARK: - lock screen and watch face

struct CircularFuel: View {
    let entry: CarEntry

    var body: some View {
        Gauge(value: entry.car?.fuelFraction ?? 0) {
            Image(systemName: "fuelpump.fill")
        } currentValueLabel: {
            Text(entry.car?.fuelFraction.map { "\(Int(($0 * 100).rounded()))" } ?? "–")
        }
        .gaugeStyle(.accessoryCircular)
        .widgetURL(URL(string: "openplug://fuel"))
    }
}

struct RectangularCar: View {
    let entry: CarEntry

    var body: some View {
        #if os(watchOS)
        // the big middle slot of the Modular faces (and the Smart Stack): what the car
        // is doing on top, in the face's colour, then fuel and range, then the tank
        VStack(alignment: .leading, spacing: 2) {
            Label(watchStatus, systemImage: entry.statusIcon)
                .font(.headline)
                .foregroundStyle(entry.car?.lowFuel == true ? Color.orange : Color.cyan)
                .widgetAccentable()
            Text(([entry.fuelText] + (entry.rangeText.map { [$0 + " range"] } ?? [])).joined(separator: " · "))
                .font(.body.weight(.semibold))
            Gauge(value: entry.car?.fuelFraction ?? 0) { EmptyView() }
                .gaugeStyle(.accessoryLinearCapacity)
                .tint(entry.car?.lowFuel == true ? Color.orange : Color.cyan)
        }
        .lineLimit(1)
        .frame(maxWidth: .infinity, alignment: .leading)
        #else
        VStack(alignment: .leading, spacing: 1) {
            HStack(spacing: 4) {
                Image(systemName: "fuelpump.fill")
                Text(([entry.fuelText] + (entry.rangeText.map { [$0] } ?? [])).joined(separator: " · "))
            }
            .font(.headline)
            Gauge(value: entry.car?.fuelFraction ?? 0) { EmptyView() }
                .gaugeStyle(.accessoryLinearCapacity)
            Text([entry.status, entry.detail].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · "))
                .font(.caption)
        }
        .lineLimit(1)
        .widgetURL(URL(string: "openplug://car"))
        #endif
    }

    /// "Parked · Masarykova", "Driving · 12.3 km", "Parked · 2h ago".
    private var watchStatus: String {
        guard entry.link == .waiting, let car = entry.car else { return entry.status }
        return [entry.status, car.parkedPlace ?? entry.ago(car.parkedAt ?? car.seenAt)].compactMap { $0 }.joined(separator: " · ")
    }
}

struct InlineCar: View {
    let entry: CarEntry

    var body: some View {
        Label(([entry.fuelText] + (entry.rangeText.map { [$0] } ?? [])).joined(separator: " · "), systemImage: "fuelpump.fill")
    }
}

/// The fuel gauge around a corner of the watch face.
struct CornerFuel: View {
    let entry: CarEntry

    var body: some View {
        Image(systemName: "fuelpump.fill")
            .font(.title3)
            .widgetLabel {
                Gauge(value: entry.car?.fuelFraction ?? 0) {
                    Text("Fuel")
                } currentValueLabel: {
                    Text(entry.fuelText)
                }
                .tint(entry.car?.lowFuel == true ? .orange : .cyan)
            }
            .widgetURL(URL(string: "openplug://car"))
    }
}
#endif
