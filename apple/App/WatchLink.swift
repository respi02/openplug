#if os(iOS)
import Foundation
import OpenPlugBLE
import WatchConnectivity

/// Sends the car's state and the latest trips to the OpenPlug watch app.
///
/// It goes as the application context, which the system delivers when it can (also to
/// a watch app that is not running) and which keeps only the latest. Sent at once when
/// something changes in kind, every 20 s while driving, otherwise at most every 5 min.
@MainActor
final class WatchLink: NSObject {
    static let shared = WatchLink()

    private var sent: WatchPayload?
    private var sentAt = Date.distantPast
    private var latest: WatchPayload?

    func start() {
        guard WCSession.isSupported() else { return }
        WCSession.default.delegate = self
        WCSession.default.activate()
    }

    func update(from model: DongleModel) {
        let car = WidgetFeed.snapshot(model)
        let trips = (model.journal.active.map { [$0] } ?? []) + model.journal.trips.prefix(8)
        let payload = WatchPayload(car: car, trips: trips.map(Self.line), sentAt: Date())
        latest = payload
        guard payload.content != sent?.content else { return }
        let now = Date()
        let inKind = sent.map { $0.car.link != car.link || $0.car.parkedAt != car.parkedAt || $0.trips.count != payload.trips.count
            || $0.trips.dropFirst().first != payload.trips.dropFirst().first } ?? true
        let every: TimeInterval = car.link == .driving ? 20 : 5 * 60
        guard inKind || now.timeIntervalSince(sentAt) >= every else { return }
        send(payload)
    }

    private func send(_ payload: WatchPayload) {
        let s = WCSession.default
        guard WCSession.isSupported(), s.activationState == .activated, s.isPaired, s.isWatchAppInstalled else { return }
        var p = payload
        if p.car.isLive { p.car.seenAt = p.sentAt }
        guard let data = p.encoded() else { return }
        do {
            try s.updateApplicationContext([WatchPayload.key: data])
            sent = p
            sentAt = p.sentAt
        } catch {
            #if DEBUG
            print("watch: cannot send: \(error)")
            #endif
        }
    }

    private static func line(_ t: TripRecord) -> WatchPayload.Trip {
        let date = { (ms: UInt64) in Date(timeIntervalSince1970: Double(ms) / 1000) }
        let short = { (a: String?) in a?.components(separatedBy: ", ").first }
        return WatchPayload.Trip(
            start: date(t.startMs), end: date(t.endMs), km: (t.distanceKm * 10).rounded() / 10,
            movingMin: Int((t.movingS + 30) / 60), consumption: t.consumptionLPer100km,
            from: short(t.startAddress), to: short(t.endAddress),
            kind: t.kind == .business ? "Business" : t.kind == .private ? "Private" : nil)
    }
}

extension WatchLink: WCSessionDelegate {
    nonisolated func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState, error: Error?) {
        Task { @MainActor in if let latest = self.latest { self.send(latest) } }
    }

    nonisolated func sessionDidBecomeInactive(_ session: WCSession) {}

    nonisolated func sessionDidDeactivate(_ session: WCSession) {
        session.activate() // the user switched to another watch
    }

    /// The watch app opened and asks for the state now.
    nonisolated func session(_ session: WCSession, didReceiveMessage message: [String: Any],
                             replyHandler: @escaping ([String: Any]) -> Void) {
        Task { @MainActor in
            var p = self.latest
            let now = Date()
            p?.sentAt = now
            if p?.car.isLive == true { p?.car.seenAt = now }
            replyHandler(p?.encoded().map { [WatchPayload.key: $0] } ?? [:])
        }
    }

    nonisolated func sessionWatchStateDidChange(_ session: WCSession) {
        Task { @MainActor in
            self.sent = nil // e.g. the watch app was just installed: send it everything
            if let latest = self.latest { self.send(latest) }
        }
    }
}
#endif
