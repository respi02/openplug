#if os(iOS)
import ActivityKit
import Foundation

/// The trip in progress as a Live Activity (lock screen, Dynamic Island). Shared by
/// the app, which starts and updates it, and the widget extension, which draws it.
struct TripAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        var speedKmh: Int
        var distanceKm: Double
        var movingS: Int
        /// l/100 km, once the trip is long enough to tell.
        var consumption: Double?
        /// True once the trip is over (the last state shown before it goes away).
        var finished: Bool
        /// True while the link is down (ignition off): the trip carries on if the car
        /// drives off again within 15 minutes.
        var paused = false

        init(speedKmh: Int, distanceKm: Double, movingS: Int, consumption: Double?, finished: Bool, paused: Bool) {
            (self.speedKmh, self.distanceKm, self.movingS) = (speedKmh, distanceKm, movingS)
            (self.consumption, self.finished, self.paused) = (consumption, finished, paused)
        }

        // `paused` came later: an activity started by an older build lacks it
        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            speedKmh = try c.decode(Int.self, forKey: .speedKmh)
            distanceKm = try c.decode(Double.self, forKey: .distanceKm)
            movingS = try c.decode(Int.self, forKey: .movingS)
            consumption = try c.decodeIfPresent(Double.self, forKey: .consumption)
            finished = try c.decode(Bool.self, forKey: .finished)
            paused = try c.decodeIfPresent(Bool.self, forKey: .paused) ?? false
        }
    }

    var startedAt: Date
}
#endif
