#if os(iOS)
import ActivityKit
import Foundation
import OpenPlugBLE

/// Keeps the Live Activity in step with the trip in progress.
///
/// iOS lets an app *start* a Live Activity only while it is in the foreground; updating
/// and ending work from the background. A trip that begins while the app is in the
/// background (the usual case: the session reconnects by itself) therefore gets its
/// Live Activity when the app is next opened during the drive. Starting is simply
/// retried while a trip runs.
///
/// Because a new one cannot be started from the background, the activity is not ended
/// when the trip pauses (ignition off, link lost): it shows the trip as paused and
/// picks up again if the car drives off within the grace period. It ends only when the
/// journal finishes the trip.
@MainActor
final class LiveTrip {
    static let shared = LiveTrip()

    /// How long a paused trip waits for the car to move again (the journal's
    /// `TRIP_FINISH_AFTER_MS`).
    private static let pauseGrace: TimeInterval = 15 * 60

    private var activity: Activity<TripAttributes>?
    private var shown: TripAttributes.ContentState?
    private var lastUpdate = Date.distantPast
    private var lastAttempt = Date.distantPast

    /// Call whenever the trip or the speed changes; cheap when nothing is to be done.
    /// `running` is false while the trip is paused.
    func update(trip: TripRecord?, running: Bool, speedKmh: Double?) {
        let now = Date()
        guard let trip else {
            finish()
            return
        }
        let paused = !running
        let state = TripAttributes.ContentState(
            speedKmh: paused ? 0 : Int((speedKmh ?? 0).rounded()),
            distanceKm: (trip.distanceKm * 10).rounded() / 10,
            movingS: Int(trip.movingS),
            consumption: trip.consumptionLPer100km.map { ($0 * 10).rounded() / 10 },
            finished: false,
            paused: paused
        )
        // Running, it stays fresh for two minutes without updates; paused, until the
        // trip would be finished (no updates come while the car is off).
        let pausedAt = Date(timeIntervalSince1970: Double(trip.endMs) / 1000)
        let stale = paused ? max(pausedAt.addingTimeInterval(Self.pauseGrace), now.addingTimeInterval(60))
            : now.addingTimeInterval(120)
        let content = ActivityContent(state: state, staleDate: stale)

        let started = Date(timeIntervalSince1970: Double(trip.startMs) / 1000)
        if let a = activity, a.attributes.startedAt != started || !Self.live(a) {
            activity = nil // another trip's, or ended by the user or the system
            shown = nil
        }
        if activity == nil {
            // one left over from before the app was relaunched (or the pause), else a new one
            activity = Activity<TripAttributes>.activities.first { $0.attributes.startedAt == started && Self.live($0) }
            shown = activity?.content.state
            if let activity { trace("picked up \(activity.id)") }
            if activity == nil {
                guard now.timeIntervalSince(lastAttempt) >= 5 else { return }
                lastAttempt = now
                guard ActivityAuthorizationInfo().areActivitiesEnabled else { return }
                activity = try? Activity.request(attributes: TripAttributes(startedAt: started), content: content)
                shown = activity == nil ? nil : state
                trace(activity.map { "started \($0.id)" } ?? "could not start")
                lastUpdate = now
                endOthers(than: activity)
                return
            }
        }
        guard let activity, state != shown else { return }
        // pausing and resuming show at once; numbers at most every 3 s
        guard state.paused != shown?.paused || now.timeIntervalSince(lastUpdate) >= 3 else { return }
        if state.paused != shown?.paused { trace((state.paused ? "paused " : "running ") + activity.id) }
        shown = state
        lastUpdate = now
        Task { await activity.update(content) }
    }

    private func trace(_ what: String) {
        #if DEBUG
        print("live activity: " + what)
        #endif
    }

    private static func live(_ a: Activity<TripAttributes>) -> Bool {
        a.activityState == .active || a.activityState == .stale
    }

    /// The trip is over: show its last numbers for a while, then go away.
    private func finish() {
        let ending = Activity<TripAttributes>.activities.filter(Self.live)
        guard activity != nil || !ending.isEmpty else { return }
        var last = shown
        last?.finished = true
        last?.paused = false
        last?.speedKmh = 0
        activity = nil
        shown = nil
        trace("ending \(ending.map(\.id))")
        Task {
            for a in ending {
                var state = last ?? a.content.state
                state.finished = true
                state.paused = false
                await a.end(ActivityContent(state: state, staleDate: nil), dismissalPolicy: .after(Date().addingTimeInterval(600)))
            }
        }
    }

    /// Ends activities left from earlier trips.
    private func endOthers(than keep: Activity<TripAttributes>?) {
        let stale = Activity<TripAttributes>.activities.filter { $0.id != keep?.id && Self.live($0) }
        guard !stale.isEmpty else { return }
        Task {
            for a in stale { await a.end(nil, dismissalPolicy: .immediate) }
        }
    }
}
#endif
