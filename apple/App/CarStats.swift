import Charts
import OpenPlugBLE
import SwiftUI

// The statistics behind the Car tab's fuel and odometer tiles, from the trip log.

private func ms(_ date: Date) -> UInt64 { UInt64(max(0, date.timeIntervalSince1970) * 1000) }
private func date(_ ms: UInt64) -> Date { Date(timeIntervalSince1970: Double(ms) / 1000) }

/// Starts of this week, month and year.
private func periodStarts(_ now: Date = Date()) -> (week: Date, month: Date, year: Date) {
    let c = Calendar.current
    return (c.dateInterval(of: .weekOfYear, for: now)?.start ?? now,
            c.dateInterval(of: .month, for: now)?.start ?? now,
            c.dateInterval(of: .year, for: now)?.start ?? now)
}

/// Litres per 100 km over trips whose fuel is known, if they cover enough road.
private func consumption(_ trips: [TripRecord]) -> Double? {
    let known = trips.filter { ($0.fuelUsedL ?? 0) > 0 }
    let distance = known.reduce(0) { $0 + $1.distanceKm }
    let fuel = known.reduce(0) { $0 + ($1.fuelUsedL ?? 0) }
    return distance >= 1 ? fuel / distance * 100 : nil
}

private struct Stat: View {
    let value: String
    let label: String
    init(_ value: String, _ label: String) { (self.value, self.label) = (value, label) }

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(value).font(.title3.weight(.semibold)).monospacedDigit()
            Text(label).font(.caption).foregroundStyle(Palette.quiet)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct BigNumber: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text).font(.system(size: 40, weight: .semibold, design: .rounded)).monospacedDigit()
            .lineLimit(1).minimumScaleFactor(0.6)
    }
}

/// "When last seen, 2 hours ago" while the car is out of reach.
@MainActor private func seen(_ model: DongleModel, _ url: UInt32) -> String? {
    guard !model.connected, let t = model.journal.last.first(where: { $0.url == url })?.timeMs else { return nil }
    return "When last seen, " + date(t).formatted(.relative(presentation: .named))
}

// MARK: - fuel

/// Fuel: the tank now, the consumption trip by trip, the fuel used and the refuels.
struct FuelStats: View {
    @EnvironmentObject private var model: DongleModel

    var body: some View {
        let j = model.journal
        let (_, month, year) = periodStarts()
        let monthAgo = Calendar.current.date(byAdding: .day, value: -30, to: Date()) ?? Date()
        // the last 20 trips with a consumption, oldest first
        let bars = Array(j.trips.filter { $0.consumptionLPer100km != nil }.prefix(20).reversed())
        let average = consumption(j.trips)
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Panel {
                    Caption("In the tank")
                    HStack(alignment: .lastTextBaseline) {
                        BigNumber(model.text(Url.fuel, " l", 1) ?? "–")
                        if let tank = j.car.tankL { Text("of " + litres(tank)).foregroundStyle(Palette.quiet) }
                        Spacer()
                        if let range = model.text(Url.range, " km", 0) {
                            VStack(alignment: .trailing, spacing: 2) {
                                Text(range).font(.title3.weight(.semibold)).monospacedDigit()
                                Text("range").font(.caption).foregroundStyle(Palette.quiet)
                            }
                        }
                    }
                    .padding(.top, 4)
                    if let level = model.fuelLevel {
                        ProgressView(value: level).tint(level < 0.15 ? Palette.amber : Palette.accent).padding(.top, 8)
                    }
                    if let seen = seen(model, Url.fuel) { Caption(seen).padding(.top, 8) }
                }

                Panel {
                    Caption("Consumption")
                    HStack(alignment: .top) {
                        Stat(average.map { number($0, 1) } ?? "–", "l/100 km, all trips")
                        Stat(consumption(j.trips.filter { $0.startMs >= ms(monthAgo) }).map { number($0, 1) } ?? "–",
                             "last 30 days")
                        if let car = model.value(Url.carAverage) {
                            Stat(number(car.value, 1), "car's trip computer")
                        }
                    }
                    .padding(.top, 10)
                    if bars.count >= 2 {
                        Chart {
                            ForEach(Array(bars.enumerated()), id: \.offset) { i, trip in
                                BarMark(x: .value("Trip", i), y: .value("l/100 km", trip.consumptionLPer100km ?? 0))
                                    .foregroundStyle(Palette.accent)
                                    .cornerRadius(3)
                            }
                            if let average {
                                RuleMark(y: .value("Average", average))
                                    .lineStyle(StrokeStyle(lineWidth: 1, dash: [4, 3]))
                                    .foregroundStyle(Palette.quiet)
                            }
                        }
                        .chartXAxis(.hidden)
                        .chartYAxis { AxisMarks(position: .leading) }
                        .frame(height: 140)
                        .padding(.top, 14)
                        Caption("The last \(bars.count) trips, oldest first; the line is the average. Worked out from the tank level, so short trips read coarse.")
                            .padding(.top, 8)
                    }
                }

                Panel {
                    Caption("Fuel used")
                    HStack {
                        Stat(litres(used(j.trips, from: month)), "this month")
                        Stat(litres(used(j.trips, from: year)), "this year")
                        Stat(litres(j.totals.fuelUsedL), "all trips")
                    }
                    .padding(.top, 10)
                }

                Panel {
                    Caption("Refuels")
                    if j.refuels.isEmpty {
                        Text("None noticed yet. OpenPlug sees a refuel when the tank holds more than when the car was last seen.")
                            .font(.subheadline).foregroundStyle(Palette.quiet).padding(.top, 8)
                    }
                    ForEach(Array(j.refuels.enumerated()), id: \.element.timeMs) { i, r in
                        if i > 0 { Divider().overlay(Palette.line).padding(.vertical, 10) } else { Spacer().frame(height: 10) }
                        let previous = i + 1 < j.refuels.count ? j.refuels[i + 1].odometerKm : nil
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(date(r.timeMs).formatted(date: .abbreviated, time: .shortened)).fontWeight(.semibold)
                                Text([r.odometerKm.map { "at " + number($0, 0) + " km" },
                                      zip(r.odometerKm, previous).map { km($0 - $1) + " since the one before" }]
                                    .compactMap { $0 }.joined(separator: " · "))
                                    .font(.subheadline).foregroundStyle(Palette.quiet)
                            }
                            Spacer()
                            Text("+" + litres(r.addedL)).fontWeight(.semibold).foregroundStyle(Palette.amber).monospacedDigit()
                        }
                    }
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)
        }
        .background(Palette.ground)
        .navigationTitle("Fuel")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }

    private func used(_ trips: [TripRecord], from: Date) -> Double {
        trips.filter { $0.startMs >= ms(from) }.reduce(0) { $0 + ($1.fuelUsedL ?? 0) }
    }
}

private func zip<A, B>(_ a: A?, _ b: B?) -> (A, B)? {
    guard let a, let b else { return nil }
    return (a, b)
}

// MARK: - odometer

/// Distance: the odometer now, what was driven this week, month and year, and the
/// last 30 days day by day.
struct OdometerStats: View {
    @EnvironmentObject private var model: DongleModel

    var body: some View {
        let j = model.journal
        let trips = j.trips + (j.active.map { [$0] } ?? [])
        let (week, month, year) = periodStarts()
        let calendar = Calendar.current
        let today = calendar.startOfDay(for: Date())
        let firstDay = calendar.date(byAdding: .day, value: -29, to: today) ?? today
        let days: [(day: Date, km: Double)] = (0..<30).compactMap { calendar.date(byAdding: .day, value: $0, to: firstDay) }.map { day in
            let next = calendar.date(byAdding: .day, value: 1, to: day) ?? day
            return (day, trips.filter { $0.startMs >= ms(day) && $0.startMs < ms(next) }.reduce(0) { $0 + $1.distanceKm })
        }
        let last30 = days.reduce(0) { $0 + $1.km }
        let first = trips.map(\.startMs).min()
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Panel {
                    Caption("Odometer")
                    BigNumber(model.text(Url.odometer, " km", 0) ?? "–").padding(.top, 4)
                    if let seen = seen(model, Url.odometer) { Caption(seen).padding(.top, 4) }
                }

                Panel {
                    Caption("Driven")
                    HStack(alignment: .top) {
                        period(trips, from: week, "this week")
                        period(trips, from: month, "this month")
                        period(trips, from: year, "this year")
                    }
                    .padding(.top, 10)
                }

                Panel {
                    HStack {
                        Caption("Last 30 days")
                        Spacer()
                        Caption(km(last30))
                    }
                    Chart(days, id: \.day) { d in
                        BarMark(x: .value("Day", d.day, unit: .day), y: .value("km", d.km))
                            .foregroundStyle(Palette.accent)
                            .cornerRadius(2)
                    }
                    .chartYAxis { AxisMarks(position: .leading) }
                    .chartXAxis {
                        AxisMarks(values: .automatic(desiredCount: 4)) {
                            AxisGridLine()
                            AxisValueLabel(format: .dateTime.day().month(.abbreviated))
                        }
                    }
                    .frame(height: 140)
                    .padding(.top, 10)
                    HStack {
                        Stat(km(last30 / 30), "a day on average")
                        Stat(number(last30 / 30 * 365, 0) + " km", "a year at this rate")
                    }
                    .padding(.top, 12)
                }

                Panel {
                    Caption("Recorded by OpenPlug")
                    HStack {
                        Stat(km(j.totals.distanceKm), j.totals.trips == 1 ? "1 trip" : "\(j.totals.trips) trips")
                        Stat(duration(j.totals.movingS), "driving")
                    }
                    .padding(.top, 10)
                    if let first {
                        Caption("Since " + date(first).formatted(date: .long, time: .omitted) + ".").padding(.top, 10)
                    }
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)
        }
        .background(Palette.ground)
        .navigationTitle("Distance")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }

    private func period(_ trips: [TripRecord], from: Date, _ label: String) -> some View {
        let these = trips.filter { $0.startMs >= ms(from) }
        let n = these.count
        return Stat(km(these.reduce(0) { $0 + $1.distanceKm }), label + "\n" + (n == 1 ? "1 trip" : "\(n) trips"))
    }
}
