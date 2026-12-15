//! Prints what a journal file has learnt about the car: the speedometer's error, the
//! fuel per kg of air and the consumption measured from receipts.
//!
//!     cargo run --example journal_stats -- <path/to/journal.json>

use openplug_core::journal::Journal;

fn main() {
    let path = std::env::args().nth(1).expect("usage: journal_stats <journal.json>");
    let j = Journal::open(std::path::Path::new(&path)).expect("open the journal");
    let totals = j.totals();
    println!("trips: {}, {:.0} km (corrected), {:.1} l", totals.trips, totals.distance_km, totals.fuel_used_l);
    match j.speed_factor() {
        Some(f) => println!("speedometer: reads {:+.1} % (factor {f:.4}), scale {:.4}", (f - 1.0) * 100.0, j.speed_scale()),
        None => println!("speedometer: not learnt yet"),
    }
    match j.fuel_per_air() {
        Some(k) => println!("fuel per air: {k:.4} l/kg ({:.1} kg of air per litre)", 1.0 / k),
        None => println!("fuel per air: not learnt yet"),
    }
    for r in j.refuels() {
        println!(
            "refuel at {}: tank +{:.1} l, receipt {:?} l, cost {:?}, full {}",
            openplug_core::journal::iso_utc(r.time_ms),
            r.added_l,
            r.receipt_l,
            r.cost,
            r.full
        );
    }
    match j.measured() {
        Some(m) => println!(
            "measured: {:.1} l over {:.0} km (car) in {} stretch(es), {:.1} l over recorded road with {:.0} kg of air",
            m.litres, m.km, m.stretches, m.recorded_litres, m.air_kg
        ),
        None => println!("measured: no stretch between full fill-ups with receipts yet"),
    }
}
