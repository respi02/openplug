#if os(iOS)
import Foundation
import OpenPlugBLE
import WidgetKit

/// Keeps the widgets' copy of the car's state (`CarSnapshot`) up to date.
///
/// iOS gives an app a daily budget of widget reloads, so the widgets are reloaded at
/// once only when something they show changes in kind (connected, parked, a trip
/// finished, a refuel); while driving the numbers follow at most every few minutes.
@MainActor
final class WidgetFeed {
    static let shared = WidgetFeed()

    private var saved: CarSnapshot?
    private var savedAt = Date.distantPast
    private static let driftEvery: TimeInterval = 5 * 60

    func update(from model: DongleModel) {
        var next = Self.snapshot(model)
        let now = Date()
        // while connected the values are "now"; compare without that
        var plain = next, was = saved
        plain.seenAt = nil
        was?.seenAt = nil
        guard plain != was else { return }
        if let saved, !Self.changesInKind(from: saved, to: next), now.timeIntervalSince(savedAt) < Self.driftEvery {
            return
        }
        if next.isLive { next.seenAt = now }
        next.save()
        saved = next
        savedAt = now
        WidgetCenter.shared.reloadAllTimelines()
    }

    private static func changesInKind(from a: CarSnapshot, to b: CarSnapshot) -> Bool {
        let percent = { (s: CarSnapshot) in s.fuelFraction.map { Int(($0 * 100).rounded()) } }
        return a.link != b.link || a.parkedAt != b.parkedAt || a.parkedPlace != b.parkedPlace
            || a.lastTripEndedAt != b.lastTripEndedAt || a.serviceSoon != b.serviceSoon
            || (percent(a) != percent(b) && !b.isLive) // a refuel, or the first values
            || (a.fuelFraction == nil) != (b.fuelFraction == nil)
    }

    private static func date(_ ms: UInt64) -> Date { Date(timeIntervalSince1970: Double(ms) / 1000) }

    static func snapshot(_ model: DongleModel) -> CarSnapshot {
        let j = model.journal
        let link: CarSnapshot.Link
        switch model.state {
        case .connected: link = j.tripRunning ? .driving : .connected
        case .idle, .failed: link = model.hasPin ? .off : .notSetUp
        case .waiting, .connecting: link = j.active != nil ? .paused : .waiting
        }
        let last = j.trips.first
        let parked = model.recordsRoutes && !model.connected ? j.parked : nil
        // the address of the place the last trip ended, if it is where the car stands
        let place = parked.flatMap { p in
            last.flatMap { t in t.end.map { abs($0.lat - p.lat) + abs($0.lon - p.lon) < 0.001 } == true ? t.endAddress : nil }
        }
        return CarSnapshot(
            link: link,
            seenAt: j.last.map(\.timeMs).max().map(date),
            fuelFraction: model.fuelLevel,
            fuelL: model.value(Url.fuel)?.value,
            rangeKm: model.value(Url.range)?.value,
            odometerKm: model.value(Url.odometer)?.value,
            tripKm: j.active.map { ($0.distanceKm * 10).rounded() / 10 },
            tripStartedAt: j.active.map { date($0.startMs) },
            parkedLat: parked?.lat, parkedLon: parked?.lon,
            parkedAt: parked.map { date($0.timeMs) },
            parkedPlace: place?.components(separatedBy: ", ").first,
            weekKm: model.weekKm.map { ($0 * 10).rounded() / 10 },
            lastTripKm: last?.distanceKm,
            lastTripEndedAt: last.map { date($0.endMs) },
            lastTripConsumption: last?.consumptionLPer100km,
            serviceSoon: j.service.flatMap { $0.soon ? "Service " + ServiceDueCard.left($0) : nil })
    }
}
#endif
