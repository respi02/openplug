import Charts
import MapKit
import OpenPlugBLE
import SwiftUI

/// One trip: its route on a map (when positions were recorded), the speed, engine,
/// temperatures and consumption along it, and its numbers.
struct TripDetail: View {
    @EnvironmentObject private var model: DongleModel
    @Environment(\.dismiss) private var dismiss
    private let opened: TripRecord
    @State private var route: [RoutePoint] = []
    @State private var samples: [TripSample] = []
    @State private var series = Series.initial
    @State private var kind: TripKind
    @State private var note: String
    @State private var confirmDelete = false
    @State private var tagging = false

    init(trip: TripRecord) {
        opened = trip
        _kind = State(initialValue: trip.kind)
        _note = State(initialValue: trip.note)
    }

    /// The trip as the journal holds it now (it changes while in progress or edited).
    private var trip: TripRecord {
        if let a = model.journal.active, a.startMs == opened.startMs { return a }
        return model.journal.trips.first { $0.startMs == opened.startMs } ?? opened
    }

    /// Only finished trips can be filed or deleted.
    private var finished: Bool { model.journal.trips.contains { $0.startMs == opened.startMs } }

    var body: some View {
        let trip = self.trip
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(day + " · " + clock(trip.startMs) + " – " + clock(trip.endMs))
                        .font(.subheadline).foregroundStyle(Palette.quiet)
                    Text(km(trip.distanceKm)).font(.system(size: 48, weight: .semibold, design: .rounded)).monospacedDigit()
                    if let from = trip.startAddress.nonEmpty, let to = trip.endAddress.nonEmpty {
                        Text(from + " → " + to).font(.subheadline)
                    } else if let one = trip.startAddress.nonEmpty ?? trip.endAddress.nonEmpty {
                        Text(one).font(.subheadline)
                    }
                }

                if route.count >= 2 {
                    RouteMap(route: route)
                        .frame(height: 260)
                        .clipShape(RoundedRectangle(cornerRadius: 18))
                        .overlay(RoundedRectangle(cornerRadius: 18).strokeBorder(Palette.line))
                } else {
                    Text("No route was recorded for this trip. Switch on Record routes in Settings to see trips on a map.")
                        .font(.subheadline).foregroundStyle(Palette.quiet)
                }

                if samples.count >= 2 {
                    SeriesPanel(samples: samples, series: $series, trip: trip)
                } else if route.count >= 2 {
                    // trips from before value series were kept: the speed from the route
                    Panel {
                        HStack {
                            Caption("Speed")
                            Spacer()
                            Caption("max \(number(Double(trip.maxSpeedKmh), 0)) km/h")
                        }
                        Chart(route, id: \.timeMs) { p in
                            LineMark(
                                x: .value("Time", Date(timeIntervalSince1970: Double(p.timeMs) / 1000)),
                                y: .value("km/h", p.speedKmh)
                            )
                            .interpolationMethod(.monotone)
                            .foregroundStyle(Palette.accent)
                        }
                        .chartYAxis { AxisMarks(position: .leading) }
                        .chartXAxis {
                            AxisMarks(values: .automatic(desiredCount: 3)) {
                                AxisGridLine()
                                AxisValueLabel(format: .dateTime.hour().minute())
                            }
                        }
                        .frame(height: 110)
                        .padding(.top, 10)
                    }
                }

                Panel {
                    Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 16) {
                        GridRow {
                            stat(duration(trip.movingS), "driving")
                            stat(number(trip.avgSpeedKmh, 0) + " km/h", "average speed")
                        }
                        GridRow {
                            stat(trip.fuelUsedL.flatMap { $0 > 0 ? number($0, 2) + " l" : nil } ?? "–", "fuel used")
                            stat(trip.consumptionLPer100km.map { number($0, 1) + " l" } ?? "–", "per 100 km")
                        }
                        GridRow {
                            stat(trip.rpm.map { number(Double($0.mean), 0) + " rpm" } ?? "–", "average engine speed")
                            stat(number(Double(trip.maxRpm), 0) + " rpm", "highest engine speed")
                        }
                        if trip.coolantC != nil || trip.oilC != nil {
                            GridRow {
                                stat(trip.coolantC.map { degrees($0.min) + " → " + degrees($0.max) } ?? "–", "coolant")
                                stat(trip.oilC.map { degrees($0.min) + " → " + degrees($0.max) } ?? "–", "oil")
                            }
                        }
                        GridRow {
                            stat(trip.outsideC.map { $0.max - $0.min < 1 ? degrees($0.mean) : degrees($0.min) + " – " + degrees($0.max) } ?? "–",
                                 "outside")
                            stat(trip.endOdometerKm.map { number($0, 0) + " km" } ?? "–", "odometer at the end")
                        }
                    }
                }

                if finished {
                    Panel {
                        Caption("Logbook")
                        Picker("Type", selection: $kind) {
                            Text("Not set").tag(TripKind.unset)
                            Text("Business").tag(TripKind.business)
                            Text("Private").tag(TripKind.private)
                        }
                        .pickerStyle(.segmented)
                        .padding(.top, 10)
                        TextField("Purpose, client, note…", text: $note, axis: .vertical)
                            .lineLimit(1...4)
                            .textFieldStyle(.roundedBorder)
                            .padding(.top, 10)
                            .onSubmit(save)
                        Button { tagging = true } label: {
                            HStack {
                                if trip.tags.isEmpty {
                                    Label("Add tags", systemImage: "tag").font(.subheadline)
                                } else {
                                    TagLine(tags: trip.tags)
                                }
                                Spacer()
                                Image(systemName: "chevron.right").font(.footnote.weight(.semibold)).foregroundStyle(Palette.quiet)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(Palette.accent)
                        .padding(.top, 12)
                    }
                    .sheet(isPresented: $tagging) { TagPicker(starts: [trip.startMs]) }
                    Button("Delete trip", role: .destructive) { confirmDelete = true }
                        .padding(.top, 4)
                        .confirmationDialog("Delete this trip and its route?", isPresented: $confirmDelete,
                                            titleVisibility: .visible) {
                            Button("Delete", role: .destructive) {
                                model.delete(trip)
                                dismiss()
                            }
                        }
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)
        }
        .background(Palette.ground)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .onChange(of: kind) { save() }
        .onDisappear(perform: save)
        // a trip in progress grows: reload its route as the journal moves on
        .task(id: model.journal.active?.startMs == trip.startMs ? model.journal.active?.movingS : nil) {
            route = model.route(of: trip)
            samples = model.samples(of: trip)
        }
    }

    private func save() {
        guard finished, kind != trip.kind || note.trimmingCharacters(in: .whitespacesAndNewlines) != trip.note else { return }
        model.file(trip, kind: kind, note: note)
    }

    private var day: String {
        Date(timeIntervalSince1970: Double(trip.startMs) / 1000)
            .formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated))
    }

    private func stat(_ value: String, _ label: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(value).font(.title3.weight(.semibold)).monospacedDigit()
            Text(label).font(.caption).foregroundStyle(Palette.quiet)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

func degrees(_ v: Float) -> String { number(Double(v), 0) + " °C" }

/// What the chart under the map shows.
enum Series: String, CaseIterable, Identifiable {
    case speed = "Speed", engine = "Engine", temperature = "Temp.", consumption = "Fuel"
    var id: Self { self }

    /// Speed, unless `--series <name>` asks for another (debug builds, scripted checks).
    static var initial: Series {
        #if DEBUG
        let args = CommandLine.arguments
        if let i = args.firstIndex(of: "--series"), i + 1 < args.count,
           let s = allCases.first(where: { "\($0)" == args[i + 1] }) { return s }
        #endif
        return .speed
    }
}

/// The trip's value series as a chart, one quantity at a time.
private struct SeriesPanel: View {
    let samples: [TripSample]
    @Binding var series: Series
    let trip: TripRecord
    /// How much of the trip the chart shows, seconds (nil: all of it), and from when.
    /// Kept when switching quantities, so they can be compared over the same stretch.
    @State private var visibleSeconds: Double?
    @State private var scrollX = Date.distantPast
    /// The zoom and position when the pinch began.
    @State private var pinchStart: (seconds: Double, from: Date)?

    private struct Point: Identifiable {
        let time: Date
        let value: Double
        let line: String
        var id: String { line + "\(time.timeIntervalSince1970)" }
    }

    private var points: [Point] {
        func line(_ name: String, _ v: (TripSample) -> Float?) -> [Point] {
            samples.compactMap { s in v(s).map { Point(time: Date(timeIntervalSince1970: Double(s.timeMs) / 1000), value: Double($0), line: name) } }
        }
        switch series {
        case .speed: return line("km/h") { $0.speedKmh }
        case .engine: return line("rpm") { $0.rpm }
        case .temperature: return line("Coolant") { $0.coolantC } + line("Oil") { $0.oilC } + line("Outside") { $0.outsideC }
        case .consumption: return line("l/100 km") { $0.consumptionLPer100km.map { Float(min($0, 30)) } }
        }
    }

    private var caption: String {
        let values = points.map(\.value)
        switch series {
        case .speed: return "max \(number(Double(trip.maxSpeedKmh), 0)) km/h"
        case .engine: return values.isEmpty ? "" : "max \(number(values.max() ?? 0, 0)) rpm"
        case .temperature: return trip.outsideC.map { "outside " + degrees($0.mean) } ?? ""
        case .consumption: return trip.consumptionLPer100km.map { "trip " + number($0, 1) + " l/100 km" } ?? ""
        }
    }

    var body: some View {
        let points = self.points
        Panel {
            Picker("Show", selection: $series) {
                ForEach(Series.allCases) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            HStack {
                Caption(series == .consumption ? "Short-term consumption" : series == .engine ? "Engine speed" : series == .temperature ? "Temperatures" : "Speed")
                Spacer()
                if visibleSeconds != nil {
                    Button("Whole trip", action: resetZoom).font(.footnote.weight(.semibold))
                } else {
                    Caption(caption)
                }
            }
            .padding(.top, 12)
            if points.isEmpty {
                Text(series == .consumption
                     ? "Not known yet. It shows once there is some road behind, and on a new car once OpenPlug has seen the tank level fall by a few litres."
                     : "The car did not report this during the trip.")
                    .font(.subheadline).foregroundStyle(Palette.quiet)
                    .frame(maxWidth: .infinity, minHeight: 110, alignment: .center)
            } else {
                Chart(points) { p in
                    LineMark(x: .value("Time", p.time), y: .value("Value", p.value))
                        .foregroundStyle(by: .value("Line", p.line))
                        .interpolationMethod(.monotone)
                    if series == .consumption, let avg = trip.consumptionLPer100km {
                        RuleMark(y: .value("Trip", avg))
                            .lineStyle(StrokeStyle(lineWidth: 1, dash: [4, 3]))
                            .foregroundStyle(Palette.quiet)
                    }
                }
                .chartForegroundStyleScale(domain: lines, range: colors)
                .chartXScale(domain: span)
                .chartScrollableAxes(.horizontal)
                .chartXVisibleDomain(length: shownSeconds)
                .chartScrollPosition(x: $scrollX)
                .gesture(pinch)
                .onTapGesture(count: 2, perform: resetZoom)
                .chartLegend(series == .temperature ? .visible : .hidden)
                .chartYAxis { AxisMarks(position: .leading) }
                .chartXAxis {
                    AxisMarks(values: .automatic(desiredCount: 3)) {
                        AxisGridLine()
                        AxisValueLabel(format: .dateTime.hour().minute())
                    }
                }
                .frame(height: 140)
                .padding(.top, 10)
                if series == .consumption {
                    Caption("From the air the engine took in over the last kilometre, weighed by how the tank level falls over many trips. The dashed line is the whole trip.")
                        .padding(.top, 8)
                }
                if visibleSeconds == nil && totalSeconds > 300 {
                    Caption("Pinch to zoom in; double-tap for the whole trip.").padding(.top, 6)
                }
            }
        }
        .onAppear {
            if scrollX == .distantPast { scrollX = span.lowerBound }
            #if DEBUG
            // `--zoom <seconds>`: that much of the trip from a third of the way in (scripted checks)
            let args = CommandLine.arguments
            if let i = args.firstIndex(of: "--zoom"), i + 1 < args.count, let seconds = Double(args[i + 1]) {
                visibleSeconds = seconds
                scrollX = span.lowerBound.addingTimeInterval(totalSeconds / 3)
            }
            #endif
        }
    }

    private var totalSeconds: Double { span.upperBound.timeIntervalSince(span.lowerBound) }
    private var shownSeconds: Double { min(visibleSeconds ?? totalSeconds, totalSeconds) }

    /// Zooms around the point between the fingers; at least a minute stays in view.
    private var pinch: some Gesture {
        MagnifyGesture()
            .onChanged { v in
                let start = pinchStart ?? (shownSeconds, scrollX)
                if pinchStart == nil { pinchStart = start }
                let total = totalSeconds
                let seconds = min(max(start.seconds / v.magnification, 60), total)
                let anchor = start.from.addingTimeInterval(v.startAnchor.x * start.seconds)
                let latest = span.upperBound.addingTimeInterval(-seconds)
                var from = anchor.addingTimeInterval(-v.startAnchor.x * seconds)
                from = min(max(from, span.lowerBound), max(latest, span.lowerBound))
                visibleSeconds = seconds >= total ? nil : seconds
                scrollX = from
            }
            .onEnded { _ in pinchStart = nil }
    }

    private func resetZoom() {
        visibleSeconds = nil
        scrollX = span.lowerBound
    }

    /// The whole trip, so every quantity lines up in time.
    private var span: ClosedRange<Date> {
        let first = Date(timeIntervalSince1970: Double(samples.first?.timeMs ?? 0) / 1000)
        let last = Date(timeIntervalSince1970: Double(samples.last?.timeMs ?? 0) / 1000)
        return first...max(last, first.addingTimeInterval(1))
    }

    private var lines: [String] {
        switch series {
        case .speed: return ["km/h"]
        case .engine: return ["rpm"]
        case .temperature: return ["Coolant", "Oil", "Outside"]
        case .consumption: return ["l/100 km"]
        }
    }

    private var colors: [Color] {
        series == .temperature ? [Palette.accent, Palette.amber, Palette.quiet] : [Palette.accent]
    }
}

/// A trip's route with its start and end.
struct RouteMap: View {
    let route: [RoutePoint]

    var body: some View {
        let line = route.map { CLLocationCoordinate2D(latitude: $0.lat, longitude: $0.lon) }
        Map(initialPosition: .automatic) {
            MapPolyline(coordinates: line).stroke(Palette.accent, lineWidth: 4)
            if let first = line.first { Marker("Start", systemImage: "flag", coordinate: first).tint(.gray) }
            if let last = line.last { Marker("End", systemImage: "flag.checkered", coordinate: last).tint(Palette.accent) }
        }
    }
}

extension Optional where Wrapped == String {
    /// The text, unless it is missing or empty.
    var nonEmpty: String? {
        guard let self, !self.isEmpty else { return nil }
        return self
    }
}

/// Where the car was left, on a small map that opens the Maps app.
struct ParkedCard: View {
    @EnvironmentObject private var model: DongleModel
    @Environment(\.openURL) private var openURL
    let parked: ParkedAt
    @State private var address: String?

    var body: some View {
        let place = CLLocationCoordinate2D(latitude: parked.lat, longitude: parked.lon)
        let maps = URL(string: "http://maps.apple.com/?ll=\(parked.lat),\(parked.lon)&q=Parked%20car")
        Panel {
            HStack {
                Caption("Parked")
                Spacer()
                Caption(Date(timeIntervalSince1970: Double(parked.timeMs) / 1000)
                    .formatted(.relative(presentation: .named)))
            }
            Map(initialPosition: .region(MKCoordinateRegion(center: place, latitudinalMeters: 500, longitudinalMeters: 500)),
                interactionModes: []) {
                Marker("Car", systemImage: "car.fill", coordinate: place).tint(Palette.accent)
            }
            .frame(height: 150)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            // the map does not move: a tap opens it in Maps
            .overlay {
                Color.clear.contentShape(Rectangle()).onTapGesture { if let maps { openURL(maps) } }
            }
            .padding(.top, 10)
            if let address = address.nonEmpty {
                Text(address).font(.subheadline).padding(.top, 8)
            }
            if let url = maps {
                Link("Open in Maps", destination: url).font(.subheadline.weight(.semibold)).padding(.top, 10)
            }
        }
        .task(id: "\(parked.lat),\(parked.lon),\(model.looksUpAddresses)") {
            address = await model.address(lat: parked.lat, lon: parked.lon)
        }
    }
}
