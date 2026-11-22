#if os(iOS) || os(watchOS)
import Foundation
import Security

/// What the widgets show: the car's state as the app last knew it. The app writes it
/// whenever something worth showing changes; the widget extension reads it.
///
/// It travels through a Keychain group both targets share: an App Group would be the
/// usual way, but a free (personal) Apple team cannot create one.
struct CarSnapshot: Codable, Equatable {
    enum Link: String, Codable {
        /// No PIN entered yet.
        case notSetUp
        /// Not looking for the car (stopped in Settings).
        case off
        /// Waiting for the ignition to come on.
        case waiting
        case connected
        /// A trip is running.
        case driving
        /// The car is off, but the trip carries on if it drives off within 15 minutes.
        case paused
    }

    var link: Link
    /// When the car's values were read (now while connected).
    var seenAt: Date?
    var fuelFraction: Double?
    var fuelL: Double?
    var rangeKm: Double?
    var odometerKm: Double?
    /// The trip in progress.
    var tripKm: Double?
    var tripStartedAt: Date?
    /// Where the car was left (only when routes are recorded).
    var parkedLat: Double?
    var parkedLon: Double?
    var parkedAt: Date?
    var parkedPlace: String?
    var weekKm: Double?
    var lastTripKm: Double?
    var lastTripEndedAt: Date?
    var lastTripConsumption: Double?
    /// "Service in 600 km" once it is due soon.
    var serviceSoon: String?

    /// Shown in the widget gallery and before the app has written anything.
    static let preview = CarSnapshot(
        link: .waiting, seenAt: Date().addingTimeInterval(-2 * 3600), fuelFraction: 0.57, fuelL: 28.4,
        rangeKm: 540, odometerKm: 123_456, parkedAt: Date().addingTimeInterval(-2 * 3600), parkedPlace: "Masarykova",
        weekKm: 182, lastTripKm: 23.4, lastTripEndedAt: Date().addingTimeInterval(-2 * 3600), lastTripConsumption: 6.1)

    var isLive: Bool { link == .connected || link == .driving }
    var lowFuel: Bool { (fuelFraction ?? 1) < 0.15 }

    /// One line on what the car is doing.
    var status: String {
        switch link {
        case .notSetUp: "Not set up"
        case .off: "Not connected"
        case .connected: "Connected"
        case .driving: tripKm.map { "Driving · " + Self.km($0) } ?? "Driving"
        case .paused: "Trip paused"
        case .waiting: "Parked"
        }
    }

    static func km(_ v: Double) -> String {
        v.formatted(.number.precision(.fractionLength(v < 100 ? 1 : 0))) + " km"
    }

    // MARK: the shared Keychain item

    private static var group: String? { Bundle.main.object(forInfoDictionaryKey: "OpenPlugSharedGroup") as? String }

    private static var query: [String: Any] {
        var q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "org.openplug.widgets",
            kSecAttrAccount as String: "car",
        ]
        if let group { q[kSecAttrAccessGroup as String] = group }
        return q
    }

    static func load() -> CarSnapshot? {
        var q = query
        q[kSecReturnData as String] = true
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let data = out as? Data else { return nil }
        return try? JSONDecoder().decode(CarSnapshot.self, from: data)
    }

    /// Readable after the first unlock, also while the phone is locked (lock screen
    /// widgets, a session resumed in the pocket).
    func save() {
        guard let data = try? JSONEncoder().encode(self) else { return }
        let update: [String: Any] = [kSecValueData as String: data]
        if SecItemUpdate(Self.query as CFDictionary, update as CFDictionary) == errSecItemNotFound {
            var q = Self.query
            q[kSecValueData as String] = data
            q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            SecItemAdd(q as CFDictionary, nil)
        }
    }
}
#endif
