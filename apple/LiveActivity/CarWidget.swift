import SwiftUI
import WidgetKit

// The car at a glance on the home screen: fuel, range, where it stands, and buttons
// into the app. The app writes the state (`CarSnapshot`); these only draw it. The
// timeline and the lock screen widgets are in `Shared/CarComplications.swift`, shared
// with the watch.

private func dynamic(_ light: UInt32, _ dark: UInt32) -> Color {
    func color(_ hex: UInt32) -> UIColor {
        UIColor(red: CGFloat((hex >> 16) & 0xff) / 255, green: CGFloat((hex >> 8) & 0xff) / 255,
                blue: CGFloat(hex & 0xff) / 255, alpha: 1)
    }
    return Color(UIColor { $0.userInterfaceStyle == .dark ? color(dark) : color(light) })
}

private enum Look {
    static let accent = dynamic(0x0B6E99, 0x7CC7E8)
    static let amber = dynamic(0x8A4A07, 0xF0B46A)
    static let quiet = dynamic(0x4D5550, 0xB7BDB8)
    static let ground = dynamic(0xFFFFFF, 0x1A1E21)
    static let button = dynamic(0xEEF0EC, 0x262B2F)
    static let line = dynamic(0xE2E5E0, 0x343A3F)
}

// MARK: - pieces

private struct FuelBar: View {
    let fraction: Double?
    let low: Bool

    var body: some View {
        GeometryReader { g in
            ZStack(alignment: .leading) {
                Capsule().fill(Look.line)
                Capsule().fill(low ? Look.amber : Look.accent).frame(width: g.size.width * (fraction ?? 0))
            }
        }
        .frame(height: 6)
    }
}

private struct Fuel: View {
    let entry: CarEntry

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 4) {
            Image(systemName: "fuelpump.fill").font(.system(size: 13, weight: .semibold))
            Text(entry.fuelText).font(.system(size: 20, weight: .semibold, design: .rounded)).monospacedDigit()
        }
        .foregroundStyle(entry.car?.lowFuel == true ? Look.amber : Look.accent)
    }
}

private struct Status: View {
    let entry: CarEntry

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            Label(entry.status, systemImage: entry.statusIcon)
                .font(.caption.weight(.semibold))
                .labelStyle(Compact())
            if let d = entry.detail, !d.isEmpty {
                Text(d).font(.caption2).foregroundStyle(Look.quiet)
            }
        }
        .lineLimit(1)
    }

    struct Compact: LabelStyle {
        func makeBody(configuration: Configuration) -> some View {
            HStack(spacing: 4) {
                configuration.icon.foregroundStyle(Look.accent)
                configuration.title
            }
        }
    }
}

private struct ShortcutButton: View {
    let icon: String
    let url: String

    var body: some View {
        Link(destination: URL(string: url)!) {
            Image(systemName: icon)
                .font(.system(size: 15, weight: .medium))
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .contentShape(Rectangle())
        }
        .foregroundStyle(Look.quiet)
    }
}

// MARK: - home screen

private struct SmallCar: View {
    let entry: CarEntry

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top) {
                Text("My car").font(.headline)
                Spacer(minLength: 0)
                Image(systemName: "car.side.fill").font(.system(size: 18)).foregroundStyle(Look.quiet)
            }
            Fuel(entry: entry).padding(.top, 6)
            FuelBar(fraction: entry.car?.fuelFraction, low: entry.car?.lowFuel == true).padding(.top, 4)
            if let range = entry.rangeText {
                Text(range + " range").font(.caption).foregroundStyle(Look.quiet).padding(.top, 4)
            }
            Spacer(minLength: 0)
            Status(entry: entry)
        }
        .widgetURL(URL(string: "openplug://car"))
    }
}

private struct MediumCar: View {
    let entry: CarEntry

    var body: some View {
        VStack(spacing: 8) {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 0) {
                    Text("My car").font(.headline)
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Fuel(entry: entry)
                        if let range = entry.rangeText {
                            Text(range).font(.caption.weight(.medium)).foregroundStyle(Look.quiet)
                        }
                    }
                    .padding(.top, 4)
                    FuelBar(fraction: entry.car?.fuelFraction, low: entry.car?.lowFuel == true)
                        .frame(width: 110).padding(.top, 4)
                    Spacer(minLength: 4)
                    Status(entry: entry)
                }
                Spacer(minLength: 0)
                VStack(alignment: .trailing, spacing: 2) {
                    Image(systemName: "car.side.fill")
                        .font(.system(size: 40))
                        .foregroundStyle(Look.quiet.opacity(0.8))
                    Spacer(minLength: 0)
                    if let odo = entry.car?.odometerKm {
                        Text(odo.formatted(.number.precision(.fractionLength(0))) + " km")
                            .font(.caption.weight(.semibold)).monospacedDigit()
                    }
                    if let week = entry.car?.weekKm {
                        Text(CarSnapshot.km(week) + " this week").font(.caption2).foregroundStyle(Look.quiet)
                    } else if let service = entry.car?.serviceSoon {
                        Text(service).font(.caption2).foregroundStyle(Look.amber)
                    }
                }
                .lineLimit(1)
            }
            // shortcuts into the app
            HStack(spacing: 0) {
                ShortcutButton(icon: "fuelpump", url: "openplug://fuel")
                Divider().overlay(Look.line)
                ShortcutButton(icon: "gauge.with.dots.needle.67percent", url: "openplug://distance")
                Divider().overlay(Look.line)
                ShortcutButton(icon: "road.lanes", url: "openplug://trips")
                Divider().overlay(Look.line)
                if entry.car?.parkedLat != nil && entry.link == .waiting {
                    ShortcutButton(icon: "mappin.and.ellipse", url: "openplug://parked")
                } else {
                    ShortcutButton(icon: "clock.arrow.circlepath", url: "openplug://trip")
                }
            }
            .frame(height: 34)
            .background(Look.button, in: RoundedRectangle(cornerRadius: 10))
        }
        .widgetURL(URL(string: "openplug://car"))
    }
}

struct CarWidgetView: View {
    @Environment(\.widgetFamily) private var family
    let entry: CarEntry

    var body: some View {
        Group {
            switch family {
            case .systemMedium: MediumCar(entry: entry)
            case .accessoryCircular: CircularFuel(entry: entry)
            case .accessoryRectangular: RectangularCar(entry: entry)
            case .accessoryInline: InlineCar(entry: entry)
            default: SmallCar(entry: entry)
            }
        }
        .containerBackground(for: .widget) {
            if family == .systemSmall || family == .systemMedium { Look.ground } else { Color.clear }
        }
    }
}

struct CarWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "org.openplug.car", provider: CarProvider()) { entry in
            CarWidgetView(entry: entry)
        }
        .configurationDisplayName("My car")
        .description("Fuel, range and where the car is, as OpenPlug last saw it.")
        .supportedFamilies([.systemSmall, .systemMedium, .accessoryCircular, .accessoryRectangular, .accessoryInline])
    }
}

#if DEBUG
#Preview(as: .systemMedium) { CarWidget() } timeline: { CarEntry(date: Date(), car: .preview) }
#Preview(as: .systemSmall) { CarWidget() } timeline: { CarEntry(date: Date(), car: .preview) }
#endif
