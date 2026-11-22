#if os(iOS) || os(watchOS)
import Foundation

/// What the iPhone sends to the watch (WatchConnectivity application context): the
/// car's state, as for the widgets, and the latest trips. The watch never talks to
/// the dongle itself — it serves one client, and that is the phone.
struct WatchPayload: Codable, Equatable {
    struct Trip: Codable, Equatable, Hashable {
        var start: Date
        var end: Date
        var km: Double
        var movingMin: Int
        var consumption: Double?
        /// Short places ("Masarykova"), when addresses are looked up.
        var from: String?
        var to: String?
        /// "Business" or "Private" once filed.
        var kind: String?
    }

    var car: CarSnapshot
    /// The trip in progress first (if any), then the finished ones, newest first.
    var trips: [Trip]
    var sentAt: Date

    static let key = "payload"

    func encoded() -> Data? { try? JSONEncoder().encode(self) }
    static func decoded(_ data: Data?) -> WatchPayload? { data.flatMap { try? JSONDecoder().decode(Self.self, from: $0) } }

    /// The same, with the times that change on every send cleared (to tell whether
    /// anything shown changed).
    var content: WatchPayload {
        var c = self
        c.sentAt = .distantPast
        c.car.seenAt = nil
        return c
    }
}
#endif
