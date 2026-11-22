import SwiftUI
import WidgetKit

// The car on the watch face: the fuel gauge (circle or corner), fuel and range with
// what the car is doing (rectangle, also in the Smart Stack), or one line. The watch
// app keeps the state the iPhone sent; these draw it, like the iPhone's lock screen.

@main
struct OpenPlugWatchWidgets: WidgetBundle {
    var body: some Widget {
        CarComplication()
    }
}

struct CarComplication: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "org.openplug.watch.car", provider: CarProvider()) { entry in
            ComplicationView(entry: entry)
        }
        .configurationDisplayName("My car")
        .description("Fuel, range and where the car is, as your iPhone last saw it.")
        .supportedFamilies([.accessoryCircular, .accessoryCorner, .accessoryRectangular, .accessoryInline])
    }
}

private struct ComplicationView: View {
    @Environment(\.widgetFamily) private var family
    let entry: CarEntry

    var body: some View {
        Group {
            switch family {
            case .accessoryCorner: CornerFuel(entry: entry)
            case .accessoryRectangular: RectangularCar(entry: entry)
            case .accessoryInline: InlineCar(entry: entry)
            default: CircularFuel(entry: entry)
            }
        }
        .containerBackground(for: .widget) { Color.clear }
    }
}
