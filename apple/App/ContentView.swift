import OpenPlugBLE
import SwiftUI

struct ContentView: View {
    @EnvironmentObject private var model: DongleModel
    // `--trips` opens on the Trips tab (handy for screenshots and scripted checks)
    @State private var tab = CommandLine.arguments.contains("--trips") ? 1
        : CommandLine.arguments.contains("--settings") ? 2 : 0
    @State private var carPages: [CarPage] = []
    @Environment(\.openURL) private var openURL

    var body: some View {
        TabView(selection: $tab) {
            // `.id`: after "Erase all data", each tab starts over from what is stored now
            CarTab(onSetUp: { tab = 2 }, pages: $carPages)
                .id(model.erasures)
                .tabItem { Label("Car", systemImage: "car.fill") }
                .tag(0)
            TripsTab()
                .id(model.erasures)
                .tabItem { Label("Trips", systemImage: "road.lanes") }
                .tag(1)
            SettingsTab()
                .id(model.erasures)
                .tabItem { Label("Settings", systemImage: "gearshape") }
                .tag(2)
        }
        .tint(Palette.accent)
        .onOpenURL(perform: open)
        .onChange(of: keepsScreenOn, initial: true) { _, on in
            #if os(iOS)
            UIApplication.shared.isIdleTimerDisabled = on
            #endif
        }
    }

    /// While connected with the car in front, the screen stays on, as in a navigation app.
    private var keepsScreenOn: Bool {
        guard tab == 0, case .connected = model.state else { return false }
        return true
    }

    /// The widgets' links: openplug://car, …/fuel, …/distance, …/trip (the last one),
    /// …/trips, …/parked (opens Maps).
    private func open(_ url: URL) {
        guard url.scheme == "openplug" else { return }
        switch url.host() {
        case "fuel": (tab, carPages) = (0, [.fuel])
        case "distance": (tab, carPages) = (0, [.distance])
        case "trip": (tab, carPages) = (0, [.lastTrip])
        case "trips": tab = 1
        case "parked":
            (tab, carPages) = (0, [])
            if let p = model.journal.parked,
               let maps = URL(string: "http://maps.apple.com/?ll=\(p.lat),\(p.lon)&q=Parked%20car") { openURL(maps) }
        default: (tab, carPages) = (0, [])
        }
    }
}

// MARK: - the look, shared by the tabs

/// One calm look: a quiet ground, white panels, one petrol-blue accent, amber for
/// refuels and reminders.
enum Palette {
    static let accent = dynamic(light: 0x0B6E99, dark: 0x7CC7E8)
    static let accentSoft = dynamic(light: 0xE1EFF5, dark: 0x0D3A4D)
    static let onAccentSoft = dynamic(light: 0x08506F, dark: 0xCDEBF7)
    static let ground = dynamic(light: 0xF4F5F2, dark: 0x101315)
    static let panel = dynamic(light: 0xFFFFFF, dark: 0x1A1E21)
    static let line = dynamic(light: 0xE2E5E0, dark: 0x2C3136)
    static let chip = dynamic(light: 0xE8EBE6, dark: 0x2A2F33)
    static let quiet = dynamic(light: 0x4D5550, dark: 0xB7BDB8)
    static let hero = dynamic(light: 0x15181C, dark: 0x23282C)
    static let onHero = Color(hex: 0xF4F5F2)
    static let amber = dynamic(light: 0x8A4A07, dark: 0xF0B46A)
    static let amberSoft = dynamic(light: 0xFBEBD6, dark: 0x4A2C06)

    private static func dynamic(light: UInt32, dark: UInt32) -> Color {
        #if os(iOS)
        Color(UIColor { $0.userInterfaceStyle == .dark ? UIColor(Color(hex: dark)) : UIColor(Color(hex: light)) })
        #else
        Color(NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            return NSColor(Color(hex: isDark ? dark : light))
        })
        #endif
    }
}

extension Color {
    init(hex: UInt32) {
        self.init(red: Double((hex >> 16) & 0xff) / 255, green: Double((hex >> 8) & 0xff) / 255, blue: Double(hex & 0xff) / 255)
    }
}

/// A white, bordered, rounded panel.
struct Panel<Content: View>: View {
    /// Takes all the height it is offered (to match its neighbours in a row).
    var fills = false
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .padding(16)
            .frame(maxWidth: .infinity, maxHeight: fills ? .infinity : nil, alignment: .topLeading)
            .background(Palette.panel, in: RoundedRectangle(cornerRadius: 18))
            .overlay(RoundedRectangle(cornerRadius: 18).strokeBorder(Palette.line))
    }
}

/// A small caption above a panel or beside a value.
struct Caption: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text).font(.footnote.weight(.semibold)).foregroundStyle(Palette.quiet)
    }
}

struct ScreenTitle: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text).font(.system(size: 30, weight: .bold, design: .rounded))
    }
}

func number(_ v: Double, _ decimals: Int) -> String {
    v.formatted(.number.precision(.fractionLength(decimals)))
}

func km(_ v: Double) -> String { number(v, v < 100 ? 1 : 0) + " km" }

func litres(_ v: Double) -> String { number(v, 1) + " l" }

func duration(_ seconds: UInt64) -> String {
    let m = (seconds + 30) / 60
    return m < 60 ? "\(m) min" : "\(m / 60) h \(m % 60) min"
}

func clock(_ ms: UInt64) -> String {
    Date(timeIntervalSince1970: Double(ms) / 1000).formatted(date: .omitted, time: .shortened)
}
