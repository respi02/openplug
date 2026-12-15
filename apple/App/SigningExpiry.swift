#if os(iOS)
import Foundation
import UserNotifications

/// Builds signed with a free Apple account (from Xcode, AltStore or SideStore) stop opening
/// when their provisioning profile expires, 7 days after signing; a copy that is already
/// running keeps going. This reads the expiry from the profile inside the app, shows it in
/// Settings and reminds the user a day and a few hours before. App Store, TestFlight and
/// simulator builds carry no profile, so nothing happens there.
enum SigningExpiry {
    /// When this build's provisioning profile expires, or nil without one.
    static let date: Date? = {
        #if DEBUG
        // testing: OPENPLUG_SIGNING_EXPIRES_IN=<seconds from now>
        if let s = ProcessInfo.processInfo.environment["OPENPLUG_SIGNING_EXPIRES_IN"],
           let seconds = TimeInterval(s) {
            return Date().addingTimeInterval(seconds)
        }
        #endif
        guard let url = Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision"),
              let data = try? Data(contentsOf: url) else { return nil }
        return expiry(inProfile: data)
    }()

    /// The profile is a signed (CMS) message around a property list that is stored as
    /// plain text, so the list can be cut out without checking the signature.
    static func expiry(inProfile data: Data) -> Date? {
        guard let start = data.range(of: Data("<?xml".utf8)),
              let end = data.range(of: Data("</plist>".utf8), in: start.lowerBound..<data.endIndex)
        else { return nil }
        let plist = data.subdata(in: start.lowerBound..<end.upperBound)
        let dict = try? PropertyListSerialization.propertyList(from: plist, format: nil) as? [String: Any]
        return dict?["ExpirationDate"] as? Date
    }

    /// Reminders before the expiry, by identifier and how long before.
    private static let reminders: [(id: String, before: TimeInterval)] = [
        ("signing-expiry-day", 24 * 3600),
        ("signing-expiry-hours", 3 * 3600),
    ]

    /// Schedules the reminders for this build, replacing those of the build before it (a
    /// reinstalled build is signed anew). Runs at every launch; asks for permission only
    /// when `mayAsk` (with a window on screen) and only for a build that has an expiry.
    static func scheduleReminders(mayAsk: Bool) async {
        guard let date else { return }
        let center = UNUserNotificationCenter.current()
        switch await center.notificationSettings().authorizationStatus {
        case .authorized, .provisional:
            break
        case .notDetermined:
            guard mayAsk, (try? await center.requestAuthorization(options: [.alert, .sound])) == true
            else { return }
        default:
            return
        }
        center.removePendingNotificationRequests(withIdentifiers: reminders.map(\.id))
        let until = date.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated).hour().minute())
        for reminder in reminders {
            let fire = date.addingTimeInterval(-reminder.before)
            guard fire > Date() else { continue }
            let content = UNMutableNotificationContent()
            content.title = reminder.before >= 24 * 3600
                ? "OpenPlug expires tomorrow"
                : "OpenPlug expires in \(Int(reminder.before / 3600)) hours"
            content.body = "This build is signed until \(until). Reinstall it before then: "
                + "afterwards it no longer opens (a copy that is already running keeps recording)."
            content.sound = .default
            let when = Calendar.current.dateComponents([.year, .month, .day, .hour, .minute, .second], from: fire)
            let request = UNNotificationRequest(
                identifier: reminder.id, content: content,
                trigger: UNCalendarNotificationTrigger(dateMatching: when, repeats: false))
            try? await center.add(request)
        }
    }
}
#endif
