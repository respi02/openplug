//! The trip and refuel journal, driven with synthetic value streams.

use openplug_core::dongle::{state, DataElement};
use openplug_core::journal::{
    fill_holes, fuel_and_air, short_term_consumption, speed_factor, CarProfile, Journal, Sample, TrackPoint, TripKind,
    PREDEFINED_TAGS, SAMPLE_EVERY_MS,
    TRIP_FINISH_AFTER_MS,
};

const SPEED: u32 = 0x0002_0000;
const FUEL: u32 = 0x0002_0002;
const ODO: u32 = 0x0002_0004;
const RPM: u32 = 0x0004_0000;
const COOLANT: u32 = 0x0004_0001;
const OUTSIDE: u32 = 0x0002_0006;
const AIR: u32 = 0x0004_000e;

fn el(url: u32, value: f32) -> DataElement {
    DataElement { url, state: state::OK, value, precision: Some(1) }
}

/// Drives at `kmh` for `seconds`, one speed sample per second, starting at `t`.
fn drive(j: &mut Journal, t: &mut u64, kmh: f32, seconds: u64) {
    for _ in 0..seconds {
        j.on_values(&[el(SPEED, kmh), el(RPM, 2000.0)], *t);
        *t += 1000;
    }
}

#[test]
fn a_drive_becomes_a_trip_after_the_grace_period() {
    let mut j = Journal::in_memory();
    let mut t = 1_000_000;
    j.on_connected(t);
    j.on_values(&[el(ODO, 1000.0), el(FUEL, 40.0)], t);
    j.on_values(&[el(SPEED, 0.0)], t); // standing still starts nothing
    assert!(j.active_trip().is_none());

    drive(&mut j, &mut t, 72.0, 600); // 10 min at 72 km/h = 12 km
    j.on_values(&[el(ODO, 1012.0), el(FUEL, 39.2)], t);
    j.on_disconnected(t);
    let paused_at = t - 1000; // the last speed sample
    assert!(j.trips().is_empty(), "paused, not finished");
    assert!(j.tick(paused_at + TRIP_FINISH_AFTER_MS - 1).is_none());

    let trip = j.tick(paused_at + TRIP_FINISH_AFTER_MS).expect("finished");
    assert_eq!(j.trips(), std::slice::from_ref(&trip));
    assert!((trip.distance_km - 12.0).abs() < 0.05, "{}", trip.distance_km);
    assert_eq!(trip.end_ms, paused_at, "ends when it paused, not when it timed out");
    assert_eq!(trip.max_speed_kmh, 72.0);
    assert_eq!(trip.max_rpm, 2000.0);
    assert!((trip.fuel_used_l.unwrap() - 0.8).abs() < 1e-3);
    assert!((trip.avg_speed_kmh() - 72.0).abs() < 0.5);
    assert!((trip.consumption_l_per_100km(None).unwrap() - 6.67).abs() < 0.05);
    assert_eq!(j.totals().trips, 1);
}

#[test]
fn a_short_stop_resumes_the_same_trip() {
    let mut j = Journal::in_memory();
    let mut t = 5_000_000;
    j.on_connected(t);
    drive(&mut j, &mut t, 60.0, 300); // 5 km
    j.on_disconnected(t);
    t += 5 * 60 * 1000; // five minutes at a shop
    j.on_connected(t);
    drive(&mut j, &mut t, 60.0, 300); // 5 km more
    j.on_disconnected(t);
    let trip = j.tick(t + TRIP_FINISH_AFTER_MS).expect("finished");
    assert_eq!(j.trips().len(), 1);
    assert!((trip.distance_km - 10.0).abs() < 0.05, "{}", trip.distance_km);
    assert_eq!(trip.moving_s, 598, "the stop does not count as moving");
}

#[test]
fn a_long_stop_splits_trips() {
    let mut j = Journal::in_memory();
    let mut t = 9_000_000;
    j.on_connected(t);
    drive(&mut j, &mut t, 50.0, 120);
    j.on_disconnected(t);
    t += TRIP_FINISH_AFTER_MS + 60_000;
    j.on_connected(t); // finishes the first trip
    assert_eq!(j.trips().len(), 1);
    drive(&mut j, &mut t, 50.0, 120);
    j.on_disconnected(t);
    j.tick(t + TRIP_FINISH_AFTER_MS);
    assert_eq!(j.trips().len(), 2);
}

#[test]
fn the_odometer_wins_when_samples_are_missing() {
    let mut j = Journal::in_memory();
    let mut t = 1_000;
    j.on_connected(t);
    j.on_values(&[el(ODO, 500.0)], t);
    drive(&mut j, &mut t, 90.0, 10);
    t += 20 * 60 * 1000; // a long gap with no samples, still connected
    drive(&mut j, &mut t, 90.0, 10);
    j.on_values(&[el(ODO, 530.0)], t);
    j.on_disconnected(t);
    let trip = j.tick(t + TRIP_FINISH_AFTER_MS).unwrap();
    assert_eq!(trip.distance_km, 30.0);
}

#[test]
fn a_stuck_odometer_does_not_zero_the_distance() {
    let mut j = Journal::in_memory();
    let mut t = 1_000;
    j.on_connected(t);
    j.on_values(&[el(ODO, 500.0)], t);
    drive(&mut j, &mut t, 60.0, 600); // 10 km
    j.on_values(&[el(ODO, 500.0)], t); // never moved
    j.on_disconnected(t);
    let trip = j.tick(t + TRIP_FINISH_AFTER_MS).unwrap();
    assert!((trip.distance_km - 10.0).abs() < 0.05, "{}", trip.distance_km);
}

#[test]
fn a_refuel_is_detected_on_the_next_connection_only() {
    let mut j = Journal::in_memory();
    j.on_connected(1_000);
    j.on_values(&[el(FUEL, 12.0), el(ODO, 700.0)], 1_000);
    j.on_values(&[el(FUEL, 14.5)], 2_000); // a jump within one connection is sloshing
    assert!(j.refuels().is_empty());
    j.on_disconnected(3_000);

    j.on_connected(600_000);
    j.on_values(&[el(FUEL, 48.5)], 600_000);
    let r = &j.refuels()[0];
    assert_eq!((r.added_l, r.fuel_after_l, r.odometer_km), (34.0, 48.5, Some(700.0)));

    j.on_disconnected(601_000);
    j.on_connected(900_000);
    j.on_values(&[el(FUEL, 48.9)], 900_000); // within tolerance
    assert_eq!(j.refuels().len(), 1);
}

#[test]
fn tiny_movements_are_not_trips() {
    let mut j = Journal::in_memory();
    let mut t = 1_000;
    j.on_connected(t);
    drive(&mut j, &mut t, 5.0, 10); // ~14 m
    j.on_disconnected(t);
    assert!(j.tick(t + TRIP_FINISH_AFTER_MS).is_none());
    assert!(j.trips().is_empty() && j.active_trip().is_none());
}

#[test]
fn the_journal_survives_a_restart_mid_trip() {
    let dir = std::env::temp_dir().join(format!("openplug-journal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("journal.json");
    let _ = std::fs::remove_file(&path);

    let mut t = 1_000;
    {
        let mut j = Journal::open(&path).unwrap();
        j.on_connected(t);
        drive(&mut j, &mut t, 60.0, 120); // 2 km
        j.on_disconnected(t); // saves the paused trip
    }
    let mut j = Journal::open(&path).unwrap();
    assert!((j.active_trip().unwrap().distance_km - 2.0).abs() < 0.05);
    j.on_connected(t + 60_000);
    let mut t2 = t + 60_000;
    drive(&mut j, &mut t2, 60.0, 60); // 1 km more, same trip
    j.on_disconnected(t2);
    j.tick(t2 + TRIP_FINISH_AFTER_MS);
    drop(j);

    let j = Journal::open(&path).unwrap();
    assert_eq!(j.trips().len(), 1);
    assert!((j.trips()[0].distance_km - 3.0).abs() < 0.05);

    assert!(!path.with_extension("tmp").exists(), "the temporary file was renamed into place");

    std::fs::write(&path, b"not json").unwrap();
    assert!(Journal::open(&path).is_err(), "a damaged log is reported, not overwritten");

    // what a crash could leave behind before saves were flushed: nothing to protect
    std::fs::write(&path, b"").unwrap();
    let j = Journal::open(&path).expect("an empty file opens as an empty log");
    assert!(j.trips().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn last_values_are_remembered_and_trips_export_as_csv() {
    let path = std::env::temp_dir().join(format!("openplug-status-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut t = 1_763_100_000_000;
    {
        let mut j = Journal::open(&path).unwrap();
        j.on_connected(t);
        j.on_values(&[el(ODO, 1000.0), el(FUEL, 40.0)], t);
        j.on_values(&[DataElement { url: RPM, state: state::NODATA, value: 0.0, precision: None }], t);
        drive(&mut j, &mut t, 60.0, 600);
        j.on_values(&[el(FUEL, 39.5)], t);
        j.on_disconnected(t);
        j.tick(t + TRIP_FINISH_AFTER_MS);
    }
    let j = Journal::open(&path).unwrap(); // survives a restart
    let fuel = j.last_values()[&FUEL];
    assert_eq!((fuel.value, fuel.time_ms), (39.5, t));
    assert_eq!(j.last_values()[&ODO].value, 1000.0);
    assert_eq!(j.last_values()[&RPM].value, 2000.0, "a no-data reading does not replace a good one");

    let csv = j.export_csv();
    let rows: Vec<&str> = csv.lines().collect();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].starts_with("start_utc,end_utc,distance_km"));
    assert!(rows[1].starts_with("2025-11-14T06:00:00Z,2025-11-14T06:09:59Z,9.98,10.0,60.0,60,2000,0.50,5.0,1000"), "{}", rows[1]);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn positions_become_a_route_and_a_parking_place() {
    let path = std::env::temp_dir().join(format!("openplug-route-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut t = 1_763_200_000_000;
    let start;
    {
        let mut j = Journal::open(&path).unwrap();
        j.on_connected(t);
        j.on_position(49.2000, 16.6000, t); // before the trip: no route yet
        assert!(j.active_trip().is_none());
        // drive north at 72 km/h = 20 m/s, a fix every second
        for i in 0..300u64 {
            j.on_values(&[el(SPEED, 72.0)], t);
            j.on_position(49.2 + i as f64 * 20.0 / 111_320.0, 16.6, t);
            t += 1000;
        }
        start = j.active_trip().unwrap().start_ms;
        let live = j.track(start);
        assert!((140..=150).contains(&live.len()), "thinned to one point per 2 s: {}", live.len());
        assert_eq!(live[5].3, 72.0, "points carry the speed");
        j.on_disconnected(t);
        assert!((j.parked().unwrap().pos.lat - 49.2537).abs() < 1e-3);
    }
    let mut j = Journal::open(&path).unwrap(); // the route survives a restart
    assert!(j.track(start).len() >= 140);
    let trip = j.tick(t + TRIP_FINISH_AFTER_MS).expect("finished");
    assert!((trip.start_pos.unwrap().lat - 49.2).abs() < 1e-3);
    assert!((trip.end_pos.unwrap().lat - 49.2537).abs() < 1e-3);
    assert!(j.track(start).len() >= 140, "and stays readable once the trip is finished");
    assert!(j.track(12345).is_empty());

    // a refuel on the next connection is placed where the car was parked
    t += 3_600_000;
    j.on_connected(t);
    j.on_values(&[el(FUEL, 20.0)], t - 1); // no earlier level: nothing to compare
    let mut j2 = Journal::in_memory();
    j2.on_connected(t);
    j2.on_values(&[el(FUEL, 20.0)], t);
    j2.on_position(50.0, 14.0, t);
    j2.on_disconnected(t + 1000);
    j2.on_connected(t + 600_000);
    j2.on_values(&[el(FUEL, 45.0)], t + 600_000);
    assert_eq!(j2.refuels()[0].pos.unwrap().lat, 50.0);

    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir_all(path.with_extension("tracks")).unwrap();
}

#[test]
fn a_standing_car_reporting_a_crawl_starts_no_trip() {
    let mut j = Journal::in_memory();
    let mut t = 1_000;
    j.on_connected(t);
    drive(&mut j, &mut t, 1.5, 120); // engine running, the speedometer creeping
    assert!(j.active_trip().is_none());
    // a single spike, or two, is not moving off either
    for v in [0.0, 8.0, 9.0, 0.0, 12.0, 0.0] {
        j.on_values(&[el(SPEED, v)], t);
        t += 1000;
    }
    assert!(j.active_trip().is_none());
}

#[test]
fn a_trip_starts_where_the_car_moved_off() {
    let mut j = Journal::in_memory();
    let mut t = 100_000;
    j.on_connected(t);
    j.on_position(49.2, 16.6, t);
    drive(&mut j, &mut t, 0.0, 5);
    let moved_off = t;
    drive(&mut j, &mut t, 4.0, 3); // not yet
    assert!(j.active_trip().is_none());
    drive(&mut j, &mut t, 30.0, 1); // three seconds at or above the threshold
    let trip = j.active_trip().expect("started");
    assert_eq!(trip.start_ms, moved_off);
    assert_eq!(trip.start_pos.unwrap().lat, 49.2, "the last fix marks the start");
    assert!(trip.distance_km > 0.0, "the samples before confirmation count");
    assert!(j.trip_state() == openplug_core::journal::TripState::Running);
}

#[test]
fn a_paused_trip_does_not_resume_on_a_crawl() {
    let mut j = Journal::in_memory();
    let mut t = 1_000;
    j.on_connected(t);
    drive(&mut j, &mut t, 50.0, 120);
    j.on_disconnected(t);
    t += 60_000;
    j.on_connected(t);
    drive(&mut j, &mut t, 1.0, 60);
    assert_eq!(j.trip_state(), openplug_core::journal::TripState::Paused);
    drive(&mut j, &mut t, 50.0, 10);
    assert_eq!(j.trip_state(), openplug_core::journal::TripState::Running);
}

#[test]
fn trips_can_be_filed_annotated_and_deleted() {
    use openplug_core::journal::TripKind;
    let path = std::env::temp_dir().join(format!("openplug-filing-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut t = 1_763_100_000_000;
    let (first, second);
    {
        let mut j = Journal::open(&path).unwrap();
        for _ in 0..2 {
            j.on_connected(t);
            j.on_position(49.2, 16.6, t);
            drive(&mut j, &mut t, 60.0, 120);
            j.on_position(49.21, 16.6, t);
            j.on_disconnected(t);
            t += TRIP_FINISH_AFTER_MS;
            j.tick(t);
        }
        first = j.trips()[0].start_ms;
        second = j.trips()[1].start_ms;
        assert!(j.set_trip_details(first, TripKind::Business, "  Client visit, \"Brno\"  "));
        assert!(j.set_trip_addresses(first, Some("Main St 1, Brno".into()), None));
        assert!(j.set_trip_addresses(first, None, Some("Hill Rd 2, Brno".into())));
        assert!(!j.set_trip_details(42, TripKind::Private, ""), "no such trip");
        assert!(!j.track(second).is_empty());
        assert!(j.delete_trip(second));
        assert!(!j.delete_trip(second));
        assert!(j.track(second).is_empty(), "the route goes with it");
    }
    let j = Journal::open(&path).unwrap();
    assert_eq!(j.trips().len(), 1);
    let trip = &j.trips()[0];
    assert_eq!((trip.kind, trip.note.as_str()), (TripKind::Business, "Client visit, \"Brno\""));
    assert_eq!(trip.start_address.as_deref(), Some("Main St 1, Brno"));
    assert_eq!(trip.end_address.as_deref(), Some("Hill Rd 2, Brno"));
    let csv = j.export_csv();
    assert!(csv.lines().next().unwrap().ends_with(",type,start_address,end_address,note,tags"));
    assert!(
        csv.lines().nth(1).unwrap().ends_with(r#",business,"Main St 1, Brno","Hill Rd 2, Brno","Client visit, ""Brno""","#),
        "{csv}"
    );
    std::fs::remove_file(&path).unwrap();
    let _ = std::fs::remove_dir_all(path.with_extension("tracks"));
}

#[test]
fn the_tank_size_and_service_interval_give_a_level_and_a_reminder() {
    use openplug_core::journal::CarProfile;
    const DAYS_SINCE: u32 = 0x0007_0009;
    const KM_SINCE: u32 = 0x0007_0012;
    const DAY: u64 = 86_400_000;
    let mut j = Journal::in_memory();
    let t = 1_763_100_000_000;
    j.on_connected(t);
    j.on_values(&[el(FUEL, 37.5), el(DAYS_SINCE, 179.0), el(KM_SINCE, 6100.0)], t);
    assert_eq!(j.fuel_fraction(), None, "no tank size yet");
    assert_eq!(j.service_status(t), None, "no interval yet");

    j.set_profile(CarProfile { tank_l: Some(50.0), service_every_km: Some(15_000.0), service_every_days: Some(365), ..Default::default() });
    assert_eq!(j.fuel_fraction(), Some(0.75));
    let s = j.service_status(t + 10 * DAY).unwrap();
    assert_eq!((s.km_left, s.days_left, s.read_ms), (Some(8_900.0), Some(176), t));
    assert!(!s.due_soon());
    assert!(j.service_status(t + 160 * DAY).unwrap().due_soon(), "the date comes first");

    j.set_profile(CarProfile { tank_l: Some(-3.0), service_every_km: Some(6_500.0), service_every_days: Some(0), ..Default::default() });
    assert_eq!(j.profile(), CarProfile { tank_l: None, service_every_km: Some(6_500.0), service_every_days: None, ..Default::default() });
    let s = j.service_status(t).unwrap();
    assert_eq!((s.km_left, s.days_left), (Some(400.0), None));
    assert!(s.due_soon());
}

#[test]
fn a_trip_keeps_a_value_series_and_statistics() {
    let dir = std::env::temp_dir().join(format!("openplug-series-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("journal.json");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(path.with_extension("tracks"));

    let mut t = 1_000_000;
    let mut j = Journal::open(&path).unwrap();
    j.on_connected(t);
    j.on_values(&[el(FUEL, 40.0)], t);
    // 20 min at 60 km/h = 20 km burning 6 l/100 km, the gauge in 0.1 l steps; the
    // engine warms from 10 to 90 °C
    for s in 0..1200u64 {
        let km = s as f64 / 60.0;
        let mut values = vec![el(SPEED, 60.0), el(RPM, if s < 600 { 1800.0 } else { 2200.0 })];
        if s % 5 == 0 {
            values.push(el(FUEL, ((40.0 - km * 0.06) * 10.0).round() as f32 / 10.0));
            values.push(el(COOLANT, (10.0 + 80.0 * (km / 20.0)) as f32));
            values.push(el(OUTSIDE, 7.5));
        }
        j.on_values(&values, t);
        t += 1000;
    }
    j.on_disconnected(t);

    // the series is saved with the paused trip and read back after a restart
    drop(j);
    let mut j = Journal::open(&path).unwrap();
    let start = j.active_trip().unwrap().start_ms;
    let samples = j.samples(start);
    let expected = (1200 * 1000 / SAMPLE_EVERY_MS) as usize;
    assert!(samples.len().abs_diff(expected) <= 1, "{} samples", samples.len());
    assert!(samples.windows(2).all(|w| w[0].time_ms < w[1].time_ms && w[0].distance_km <= w[1].distance_km));
    assert_eq!(samples[3].speed_kmh, Some(60.0));
    assert!((samples.last().unwrap().distance_km - 20.0).abs() < 0.1);

    // short-term consumption: nothing for the first 2 km, then close to 6 l/100 km
    let c = short_term_consumption(&samples, None);
    assert!(c.iter().zip(&samples).filter(|(_, s)| s.distance_km < 1.9).all(|(c, _)| c.is_none()));
    for (c, s) in c.iter().zip(&samples).filter(|(_, s)| s.distance_km > 5.0) {
        let c = c.expect("known after 5 km");
        assert!((c - 6.0).abs() < 0.8, "{c} at {} km", s.distance_km); // the 0.1 l steps alone give ±11 %
    }

    let trip = j.tick(t + TRIP_FINISH_AFTER_MS).expect("finished");
    let rpm = trip.stats.rpm.expect("rpm stats");
    assert_eq!((rpm.min, rpm.max), (1800.0, 2200.0));
    assert!((rpm.mean - 2000.0).abs() < 1.0);
    let coolant = trip.stats.coolant_c.expect("coolant stats");
    assert!(coolant.min <= 10.5 && coolant.max >= 89.0, "{coolant:?}");
    assert_eq!(trip.stats.outside_c.map(|s| (s.min, s.max)), Some((7.5, 7.5)));
    assert!(trip.stats.oil_c.is_none(), "not reported");

    // the finished trip keeps its series; deleting the trip removes it
    assert_eq!(j.samples(start), samples);
    assert!(path.with_extension("tracks").join(format!("{start}.samples.json")).exists());
    assert!(j.delete_trip(start));
    assert!(j.samples(start).is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_fuel_rate_gives_the_short_term_consumption_directly() {

    let s = |d: f64, v: f32, r: f32| Sample { distance_km: d, speed_kmh: Some(v), fuel_rate_lph: Some(r), ..Default::default() };
    let c = short_term_consumption(&[s(0.0, 0.0, 0.8), s(0.1, 50.0, 3.0)], None);
    assert_eq!(c[0], None, "standing");
    assert!((c[1].unwrap() - 6.0).abs() < 1e-9);
}

#[test]
fn values_that_are_not_numbers_never_make_the_log_unreadable() {
    let path = std::env::temp_dir().join(format!("openplug-nan-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut t = 1_000;
    {
        let mut j = Journal::open(&path).unwrap();
        j.on_connected(t);
        drive(&mut j, &mut t, 60.0, 60);
        // the dongle sends the odd NaN or infinity, also for values the journal uses
        j.on_values(&[el(0x1e, f32::NAN), el(SPEED, f32::NAN), el(COOLANT, f32::INFINITY), el(ODO, f32::NAN)], t);
        drive(&mut j, &mut t, 60.0, 60);
        j.on_disconnected(t);
    }
    let j = Journal::open(&path).expect("the log reads back");
    let trip = j.active_trip().unwrap();
    assert!((trip.distance_km - 2.0).abs() < 0.05, "{}", trip.distance_km);
    assert!(!j.last_values().contains_key(&0x1e));
    assert!(!j.last_values().contains_key(&ODO));

    // a log written before NaN was refused holds `null` for it: it opens, without it
    let text = std::fs::read_to_string(&path).unwrap().replacen(
        "\"last_values\":{",
        "\"last_values\":{\"30\":{\"value\":null,\"precision\":1,\"time_ms\":5},",
        1,
    );
    assert!(text.contains("\"30\":{\"value\":null"));
    std::fs::write(&path, text).unwrap();
    let j = Journal::open(&path).expect("an old log with a null value reads");
    assert!(!j.last_values().contains_key(&30));
    assert!(j.last_values().contains_key(&SPEED));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_steady_speed_the_car_stops_reporting_still_covers_road() {
    // the car sends the speed only when it changes: at a steady 108 km/h nothing comes
    // for a minute while the other values go on
    let mut j = Journal::in_memory();
    let mut t = 1_000_000;
    j.on_connected(t);
    drive(&mut j, &mut t, 108.0, 60); // 1.8 km
    for _ in 0..60 {
        j.on_values(&[el(RPM, 2100.0), el(AIR, 30.0)], t); // 1.8 km more, no speed
        t += 1000;
    }
    drive(&mut j, &mut t, 108.0, 60); // 1.8 km
    j.on_disconnected(t);
    let trip = j.tick(t + TRIP_FINISH_AFTER_MS).expect("finished");
    assert!((trip.distance_km - 5.4).abs() < 0.05, "{} km", trip.distance_km);
    assert!(trip.moving_s >= 178, "{} s", trip.moving_s);
    // the samples carry the speed through the quiet minute, and the road grows steadily
    let samples = j.samples(trip.start_ms);
    assert!(samples.iter().all(|s| s.speed_kmh == Some(108.0)), "{samples:?}");
    assert!(samples.windows(2).all(|w| w[1].distance_km - w[0].distance_km > 0.15), "{samples:?}");
}

#[test]
fn holes_in_a_series_from_before_are_filled() {
    // recorded before the speed was held: three quiet samples at 120 km/h
    let s = |i: u64, d: f64, v: Option<f32>| Sample { time_ms: i * 10_000, distance_km: d, speed_kmh: v, ..Default::default() };
    let mut samples = vec![
        s(0, 0.0, Some(120.0)),
        s(1, 0.333, Some(120.0)),
        s(2, 0.333, None),
        s(3, 0.333, None),
        s(4, 0.333, None),
        s(5, 0.5, Some(120.0)), // half of this stretch was lost too
        s(6, 0.833, Some(120.0)),
        // a stop: no speed while standing, then moving off slowly
        s(7, 0.85, Some(6.0)),
        s(8, 0.85, None),
        s(9, 0.86, Some(5.0)),
    ];
    let added_ms = fill_holes(&mut samples);
    assert!((samples[6].distance_km - 2.0).abs() < 0.01, "{samples:?}");
    assert_eq!(samples[3].speed_kmh, Some(120.0));
    assert_eq!(samples[8].speed_kmh, None, "standing: not made up");
    assert!((samples[9].distance_km - 2.027).abs() < 0.01, "{samples:?}");
    assert!((added_ms as i64 - 35_000).abs() < 500, "{added_ms} ms");
    // filling again changes nothing
    let again = samples.clone();
    fill_holes(&mut samples);
    assert_eq!(samples, again);
}

#[test]
fn the_consumption_follows_the_intake_air_once_the_tank_has_taught_it() {
    // 21 kg of air per litre (a diesel); the tank level, in 0.1 l steps, only now and then
    let trip = |level: f32, air_gs: f32, kmh: f32, n: u64| -> Vec<Sample> {
        (0..n)
            .map(|i| Sample {
                time_ms: i * SAMPLE_EVERY_MS,
                // a sample closes its ten seconds: the first one is already on the road
                distance_km: kmh as f64 * ((i + 1) * SAMPLE_EVERY_MS) as f64 / 3_600_000.0,
                speed_kmh: Some(kmh),
                rpm: Some(1800.0),
                air_mass_gs: Some(air_gs),
                fuel_l: (i % 30 == 0 || i == n - 1).then(|| {
                    let burnt = (air_gs as f64 * ((i + 1) * SAMPLE_EVERY_MS) as f64 / 1e6) / 21.0;
                    ((level as f64 - burnt) * 10.0).round() as f32 / 10.0
                }),
                ..Default::default()
            })
            .collect()
    };
    let trips = vec![trip(40.0, 30.0, 100.0, 360), trip(38.1, 12.0, 50.0, 360), trip(55.0, 30.0, 100.0, 120)];
    let (fuel, air) = fuel_and_air(&trips); // the third trip, after a refuel, starts afresh
    let k = fuel / air;
    assert!((1.0 / k - 21.0).abs() < 1.0, "{} kg/l", 1.0 / k);

    // at 100 km/h, 30 g/s of air is 108 kg/h, 5.1 l/h: 5.1 l/100 km
    let c = short_term_consumption(&trips[0], Some(k));
    assert_eq!(c[0], None, "not enough road yet");
    for c in &c[3..] {
        assert!((c.unwrap() - 5.14).abs() < 0.3, "{c:?}");
    }
    // without a fuel per air, a car that reports the air shows nothing rather than guessing
    assert!(short_term_consumption(&trips[0], None).iter().all(Option::is_none));
}

/// Metres per degree of latitude (the journal's Earth radius).
const M_PER_DEG: f64 = 6_371_000.0 * std::f64::consts::PI / 180.0;

#[test]
fn the_routes_tell_how_much_the_speedometer_reads_high() {
    // the car shows 106 km/h while the positions say 100 km/h, a point every 2.5 s
    let track = |points: u64| -> Vec<TrackPoint> {
        (0..points)
            .map(|i| {
                let metres = 100.0 / 3.6 * 2.5 * i as f64;
                TrackPoint(i * 2_500, 49.0 + metres / M_PER_DEG, 16.5, 106.0)
            })
            .collect()
    };
    let f = speed_factor(&[track(150)]).unwrap();
    assert!((f - 1.06).abs() < 0.002, "{f}");
    assert_eq!(speed_factor(&[track(50)]), None, "too little steady driving");
    // slow or uneven driving says nothing
    let mut slow = track(150);
    slow.iter_mut().for_each(|p| p.3 = 30.0);
    assert_eq!(speed_factor(&[slow]), None);
}

#[test]
fn trips_and_totals_are_corrected_by_the_learnt_speedometer_error() {
    let mut j = Journal::in_memory();
    let mut t = 1_000_000;
    j.on_connected(t);
    // ten minutes at a true 100 km/h that the car shows as 106 km/h
    for i in 0..600 {
        j.on_values(&[el(SPEED, 106.0), el(RPM, 2000.0)], t);
        j.on_position(49.0 + 100.0 / 3.6 * i as f64 / M_PER_DEG, 16.5, t);
        t += 1000;
    }
    j.on_disconnected(t);
    let trip = j.tick(t + TRIP_FINISH_AFTER_MS).expect("finished");
    assert!((trip.distance_km - 17.67).abs() < 0.05, "kept as the car counted: {}", trip.distance_km);

    let f = j.speed_factor().expect("learnt from the route");
    assert!((f - 1.06).abs() < 0.005, "{f}");
    assert!((j.totals().distance_km - 16.67).abs() < 0.1, "{}", j.totals().distance_km);
    let scaled = trip.clone().scaled(j.speed_scale());
    assert!((scaled.max_speed_kmh - 100.0).abs() < 0.5);
    assert!((scaled.avg_speed_kmh() - 100.0).abs() < 0.5);

    // the driver can turn the correction off
    j.set_profile(CarProfile { correct_speed: Some(false), ..j.profile() });
    assert_eq!(j.speed_scale(), 1.0);
    assert!((j.totals().distance_km - 17.67).abs() < 0.05);
}

#[test]
fn receipts_between_full_fill_ups_measure_the_consumption() {
    let mut j = Journal::in_memory();
    let mut t = 1_000_000;
    // drives at 72 km/h taking in 20 g/s of air, then parks until the trip is over
    let drive_air = |j: &mut Journal, t: &mut u64, seconds: u64, fuel_after: f32| {
        for _ in 0..seconds {
            j.on_values(&[el(SPEED, 72.0), el(RPM, 2000.0), el(AIR, 20.0)], *t);
            *t += 1000;
        }
        j.on_values(&[el(FUEL, fuel_after)], *t);
        j.on_disconnected(*t);
        j.tick(*t + TRIP_FINISH_AFTER_MS).expect("finished");
        *t += TRIP_FINISH_AFTER_MS + 1000;
    };
    j.on_connected(t);
    j.on_values(&[el(ODO, 1000.0), el(FUEL, 10.0)], t);
    drive_air(&mut j, &mut t, 600, 9.0);

    // filled to the top: the car sees 40 l more, the receipt says 41.5 l
    j.on_connected(t);
    j.on_values(&[el(FUEL, 49.0), el(ODO, 1012.0)], t);
    let first = j.refuels()[0].clone();
    assert!((first.added_l - 40.0).abs() < 1e-6);
    assert!(j.set_refuel_receipt(first.time_ms, Some(41.5), Some(1_700.0), true));
    assert!(!j.set_refuel_receipt(first.time_ms + 1, Some(1.0), None, true), "no refuel then");
    assert_eq!(j.refuels()[0].litres(), 41.5);
    assert_eq!(j.measured(), None, "one full fill-up measures nothing yet");

    // 36 km and 36 kg of air later, filled to the top again: 21 l at the pump
    drive_air(&mut j, &mut t, 1800, 29.0);
    j.on_connected(t);
    j.on_values(&[el(FUEL, 49.0), el(ODO, 1048.0)], t);
    let second = j.refuels()[1].clone();
    assert_eq!(j.measured(), None, "the closing receipt is not entered yet");
    j.set_refuel_receipt(second.time_ms, Some(21.0), None, true);

    let m = j.measured().expect("one stretch");
    assert_eq!(m.stretches, 1);
    assert_eq!(m.litres, 21.0);
    assert!((m.km - 36.0).abs() < 0.1, "{}", m.km);
    assert!((m.air_kg - 36.0).abs() < 0.2, "{}", m.air_kg);
    // the receipts now set the fuel per kg of air, not the tank level (21 l per 36 kg)
    let k = j.fuel_per_air().unwrap();
    assert!((k - 21.0 / 36.0).abs() < 0.005, "{k}");

    // marked as not filled to the top, the stretch stays open
    j.set_refuel_receipt(second.time_ms, Some(21.0), None, false);
    assert_eq!(j.measured(), None, "no second full fill-up any more");
}

#[test]
fn trips_are_tagged_filed_exported_and_deleted_in_bulk() {
    let mut j = Journal::in_memory();
    let mut t = 1_000_000;
    let mut starts = vec![];
    for _ in 0..3 {
        j.on_connected(t);
        drive(&mut j, &mut t, 50.0, 120);
        j.on_disconnected(t);
        starts.push(j.tick(t + TRIP_FINISH_AFTER_MS).expect("finished").start_ms);
        t += TRIP_FINISH_AFTER_MS + 1000;
    }
    assert_eq!(j.tags(), PREDEFINED_TAGS.map(String::from));

    // a new tag, typed loosely, becomes the driver's own; a known one keeps its spelling
    assert_eq!(j.tag_trips(&starts[..2], "  Trip   to Vienna ", true), 2);
    assert_eq!(j.tag_trips(&starts[1..], "commute", true), 2);
    assert_eq!(j.trips()[1].tags, ["Trip to Vienna", "Commute"]);
    assert_eq!(j.tags().last().map(String::as_str), Some("Trip to Vienna"));
    assert_eq!(j.tag_trips(&starts, "Commute", true), 1, "only the trip without it");
    assert_eq!(j.tag_trips(&starts[..1], "COMMUTE", false), 1);
    assert_eq!(j.add_tag("   "), None);
    assert_eq!(j.add_tag("holiday").as_deref(), Some("Holiday"));

    assert_eq!(j.set_trips_kind(&starts[1..], TripKind::Business), 2);
    assert_eq!(j.trips()[2].kind, TripKind::Business);
    let csv = j.export_csv_of(Some(&starts[1..2]));
    assert_eq!(csv.lines().count(), 2, "{csv}");
    assert!(csv.lines().nth(1).unwrap().ends_with(",business,,,,Trip to Vienna; Commute"), "{csv}");

    // deleting the driver's tag takes it off the trips; the predefined ones stay
    assert!(!j.delete_tag("Commute"));
    assert!(j.delete_tag("Trip to Vienna"));
    assert!(j.trips().iter().all(|t| !t.tags.iter().any(|g| g == "Trip to Vienna")));
    assert_eq!(j.tags(), PREDEFINED_TAGS.map(String::from));

    assert_eq!(j.delete_trips(&[starts[0], starts[2], 42]), 2);
    assert_eq!(j.trips().len(), 1);
}
