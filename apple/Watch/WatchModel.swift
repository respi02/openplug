import Foundation
import WatchConnectivity
import WidgetKit

/// What the watch knows about the car: the latest payload from the iPhone, kept across
/// launches, and handed on to the complications.
@MainActor
final class WatchModel: NSObject, ObservableObject {
    static let shared = WatchModel()

    @Published private(set) var payload: WatchPayload?
    /// Whether the iPhone answers right now (its app can be asked for fresh numbers).
    @Published private(set) var phoneReachable = false

    private static let storeKey = "payload"
    private var reloadedAt = Date.distantPast

    override private init() {
        super.init()
        payload = WatchPayload.decoded(UserDefaults.standard.data(forKey: Self.storeKey))
        guard WCSession.isSupported() else { return }
        WCSession.default.delegate = self
        WCSession.default.activate()
    }

    /// Asks the iPhone for the state now (when the watch app comes to the screen).
    func refresh() {
        let s = WCSession.default
        guard s.activationState == .activated, s.isReachable else { return }
        s.sendMessage(["refresh": true], replyHandler: { reply in
            let p = WatchPayload.decoded(reply[WatchPayload.key] as? Data)
            Task { @MainActor in if let p { self.take(p) } }
        }, errorHandler: nil)
    }

    fileprivate func take(_ p: WatchPayload) {
        guard p.sentAt >= (payload?.sentAt ?? .distantPast) else { return } // an older one, late
        let before = payload?.car
        payload = p
        UserDefaults.standard.set(p.encoded(), forKey: Self.storeKey)
        p.car.save()
        // the complications have a daily budget too: at once on a change in kind,
        // otherwise every 10 minutes
        let percent = { (c: CarSnapshot?) in c?.fuelFraction.map { Int(($0 * 100).rounded()) } }
        let inKind = before?.link != p.car.link || before?.parkedAt != p.car.parkedAt || percent(before) != percent(p.car)
        if inKind || Date().timeIntervalSince(reloadedAt) > 10 * 60 {
            reloadedAt = Date()
            WidgetCenter.shared.reloadAllTimelines()
        }
    }

    fileprivate func setReachable(_ r: Bool) { phoneReachable = r }
}

extension WatchModel: WCSessionDelegate {
    nonisolated func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState, error: Error?) {
        let context = WatchPayload.decoded(session.receivedApplicationContext[WatchPayload.key] as? Data)
        let reachable = session.isReachable
        Task { @MainActor in
            if let context { self.take(context) }
            self.setReachable(reachable)
            self.refresh()
        }
    }

    nonisolated func session(_ session: WCSession, didReceiveApplicationContext context: [String: Any]) {
        let p = WatchPayload.decoded(context[WatchPayload.key] as? Data)
        Task { @MainActor in if let p { self.take(p) } }
    }

    nonisolated func sessionReachabilityDidChange(_ session: WCSession) {
        let reachable = session.isReachable
        Task { @MainActor in self.setReachable(reachable) }
    }
}
