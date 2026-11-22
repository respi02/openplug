import SwiftUI

@main
struct OpenPlugWatchApp: App {
    @StateObject private var model = WatchModel.shared
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            WatchRoot()
                .environmentObject(model)
                .onChange(of: phase) { _, now in if now == .active { model.refresh() } }
        }
    }
}
