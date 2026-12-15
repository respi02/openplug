//! Trip and refuel journal: turns the stream of live values into a log of drives
//! and fill-ups, the way the original app did (see
//! research/notes/original_app_features.md), without any vendor code.
//!
//! Rules:
//! - A trip **starts** once the vehicle speed has stayed at or above
//!   [`START_SPEED_KMH`] for [`START_HOLD_MS`]; the trip then begins at the first of
//!   those samples. A standing car with the engine running can report a small
//!   non-zero speed, which must not open a trip.
//! - It is **paused** when the link to the dongle drops (ignition off, out of range).
//! - A paused trip **resumes** if the car moves again (by the same rule) within
//!   [`TRIP_FINISH_AFTER_MS`]; otherwise it is **finished** at the moment it paused.
//! - A **refuel** is recorded when the first fuel reading of a new connection is more
//!   than [`REFUEL_MIN_LITRES`] above the last one seen. The tank level misses what
//!   goes in above the top of the car's level sender, so the driver can add the litres
//!   from the receipt; between two fill-ups to the top they measure the consumption
//!   (see [`Journal::measured`]).
//! - The car's speed (and the distance from it) reads a few percent high, as
//!   speedometers must never read low. The routes tell by how much
//!   ([`Journal::speed_factor`]); what the journal hands out is corrected by it
//!   ([`Journal::speed_scale`]) unless the driver turns that off.
//! - While a trip runs, the values that describe the drive (speed, engine speed,
//!   temperatures, fuel) are kept as a **series**, one [`Sample`] per
//!   [`SAMPLE_EVERY_MS`], and summed up as the trip's [`TripStats`].
//!
//! Time is supplied by the caller (milliseconds since the Unix epoch), which keeps the
//! logic deterministic and testable. State is kept in one JSON file.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::dongle::{state, DataElement};

/// A paused trip is finished after this long without the car moving again.
pub const TRIP_FINISH_AFTER_MS: u64 = 15 * 60 * 1000;
/// Smallest rise of the fuel level between two connections that counts as a refuel.
pub const REFUEL_MIN_LITRES: f64 = 1.0;
/// Speed at or above which the car counts as moving off.
pub const START_SPEED_KMH: f32 = 3.0;
/// How long the speed must stay at or above [`START_SPEED_KMH`] to start a trip.
pub const START_HOLD_MS: u64 = 3_000;
/// Trips shorter than this are dropped (shuffling the car on a driveway).
pub const MIN_TRIP_KM: f64 = 0.05;
/// Two speed readings at most this far apart are joined by a straight line.
const MAX_SAMPLE_GAP_MS: u64 = 10_000;
/// The car reports a value only when it changes (at a steady speed, nothing comes for
/// a minute or more), so after a longer gap the speed has stayed at the last reading;
/// held for at most this long, beyond which the readings are taken to have been lost.
const MAX_HOLD_MS: u64 = 5 * 60 * 1000;
/// Route points are at least this far apart in time and distance.
pub const TRACK_MIN_INTERVAL_MS: u64 = 2_000;
pub const TRACK_MIN_DISTANCE_M: f64 = 10.0;
/// A fix older than this when the link drops says nothing about where the car is.
const PARKED_FIX_MAX_AGE_MS: u64 = 120_000;
/// How often an active trip is written to disk.
const SAVE_EVERY_MS: u64 = 60_000;
/// A trip's value series holds one sample (the means of the values read) per this long.
pub const SAMPLE_EVERY_MS: u64 = 10_000;
/// Short-term consumption from the tank level looks back this far along the road...
pub const SHORT_TERM_WINDOW_KM: f64 = 5.0;
/// ...and needs at least this much of it.
pub const SHORT_TERM_MIN_KM: f64 = 2.0;
/// Short-term consumption from the intake air looks back this far along the road...
pub const AIR_WINDOW_KM: f64 = 1.0;
/// ...and needs at least this much of it.
pub const AIR_MIN_KM: f64 = 0.3;
/// The fuel per kg of air is learnt from this many of the latest trips...
pub const FUEL_PER_AIR_TRIPS: usize = 40;
/// ...once the tank level has been seen to fall by this much over them.
pub const FUEL_PER_AIR_MIN_LITRES: f64 = 3.0;
/// The receipts teach it instead once this many litres were measured between full
/// fill-ups over road the journal recorded.
pub const MEASURED_MIN_LITRES: f64 = 15.0;
/// The consumption measured from the receipts covers this many of the latest stretches
/// between full fill-ups.
pub const MEASURED_STRETCHES: usize = 6;
/// Tags every journal offers; the driver adds their own (see [`Journal::tags`]).
pub const PREDEFINED_TAGS: [&str; 5] = ["Commute", "Errands", "Holiday", "Client", "Car service"];
/// The longest tag, in characters.
pub const MAX_TAG_CHARS: usize = 40;
/// The speedometer's error is learnt from the routes of this many of the latest trips...
pub const SPEED_FACTOR_TRIPS: usize = 40;
/// ...from at least this many stretches of steady driving between route points...
pub const SPEED_FACTOR_MIN_STRETCHES: usize = 100;
/// ...at this speed or more, where a few metres of GPS error matter least.
pub const SPEED_FACTOR_MIN_KMH: f32 = 40.0;

const URL_SPEED: u32 = 0x0002_0000;
const URL_FUEL_L: u32 = 0x0002_0002;
const URL_ODOMETER: u32 = 0x0002_0004;
const URL_OUTSIDE: u32 = 0x0002_0006;
const URL_FUEL_RATE: u32 = 0x0002_0009;
const URL_OIL_DASH: u32 = 0x0002_0030;
const URL_RPM: u32 = 0x0004_0000;
const URL_COOLANT: u32 = 0x0004_0001;
const URL_AIR_MASS: u32 = 0x0004_000e;
const URL_OIL: u32 = 0x0004_000f;
const URL_DAYS_SINCE_SERVICE: u32 = 0x0007_0009;
const URL_KM_SINCE_SERVICE: u32 = 0x0007_0012;
const DAY_MS: u64 = 86_400_000;

/// Whether a trip is in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TripState {
    /// No trip in progress.
    Idle,
    /// The car is connected and a trip is being recorded.
    Running,
    /// The link dropped during a trip; it resumes if the car moves again in time.
    Paused,
}

/// A place on Earth, in degrees (WGS 84).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub lat: f64,
    pub lon: f64,
}

impl Position {
    /// Great-circle distance in metres.
    pub fn distance_m(&self, other: &Position) -> f64 {
        let (p1, p2) = (self.lat.to_radians(), other.lat.to_radians());
        let (dp, dl) = (p2 - p1, (other.lon - self.lon).to_radians());
        let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
        6_371_000.0 * 2.0 * a.sqrt().asin()
    }
}

/// One point of a trip's route: `[time_ms, lat, lon, speed_kmh]` in the track file.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrackPoint(pub u64, pub f64, pub f64, pub f32);

/// A position with the time it was taken.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Fix {
    pub pos: Position,
    pub time_ms: u64,
}

/// What a trip was for, as the driver files it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[serde(rename_all = "lowercase")]
pub enum TripKind {
    #[default]
    Unset,
    Business,
    Private,
}

impl TripKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Unset => "",
            Self::Business => "business",
            Self::Private => "private",
        }
    }
}

/// Facts about the car that the dongle does not report, entered by the driver.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CarProfile {
    /// Usable tank volume, so the fuel in the tank can be shown as a level.
    #[serde(default)]
    pub tank_l: Option<f64>,
    /// The service interval, as the car's service plan sets it.
    #[serde(default)]
    pub service_every_km: Option<f64>,
    #[serde(default)]
    pub service_every_days: Option<u32>,
    /// Whether speeds and distances are corrected by the speedometer's error learnt
    /// from the routes ([`Journal::speed_factor`]); unset means yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correct_speed: Option<bool>,
}

impl CarProfile {
    pub fn corrects_speed(&self) -> bool {
        self.correct_speed.unwrap_or(true)
    }
}

/// How far off the next service is, from the car's own "since the last service"
/// counters and the interval in the [`CarProfile`]. Negative values are overdue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ServiceStatus {
    pub km_left: Option<f64>,
    pub days_left: Option<i64>,
    /// When the counters were last read.
    pub read_ms: u64,
}

impl ServiceStatus {
    /// Due within this many km or days: worth a reminder.
    pub const SOON_KM: f64 = 1_000.0;
    pub const SOON_DAYS: i64 = 30;

    pub fn due_soon(&self) -> bool {
        self.km_left.is_some_and(|k| k <= Self::SOON_KM) || self.days_left.is_some_and(|d| d <= Self::SOON_DAYS)
    }
}

/// The lowest, highest and mean value of something over a trip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub min: f32,
    pub max: f32,
    pub mean: f32,
}

/// What the engine and the weather did during a trip; a value is absent when the car
/// did not report it (or the trip predates these statistics).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TripStats {
    /// Engine speed while the engine ran (readings of 0 rpm are left out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpm: Option<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coolant_c: Option<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oil_c: Option<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside_c: Option<Span>,
}

impl TripStats {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// One point of a trip's value series: the means of the values read over
/// [`SAMPLE_EVERY_MS`]. Short keys keep the series files small.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Sample {
    /// When the sample closed.
    #[serde(rename = "t")]
    pub time_ms: u64,
    /// How far into the trip.
    #[serde(rename = "d")]
    pub distance_km: f64,
    #[serde(rename = "v", default, skip_serializing_if = "Option::is_none")]
    pub speed_kmh: Option<f32>,
    #[serde(rename = "n", default, skip_serializing_if = "Option::is_none")]
    pub rpm: Option<f32>,
    #[serde(rename = "c", default, skip_serializing_if = "Option::is_none")]
    pub coolant_c: Option<f32>,
    #[serde(rename = "o", default, skip_serializing_if = "Option::is_none")]
    pub oil_c: Option<f32>,
    #[serde(rename = "a", default, skip_serializing_if = "Option::is_none")]
    pub outside_c: Option<f32>,
    /// Fuel in the tank.
    #[serde(rename = "f", default, skip_serializing_if = "Option::is_none")]
    pub fuel_l: Option<f32>,
    /// The car's own fuel rate, where it reports one (ours does not).
    #[serde(rename = "r", default, skip_serializing_if = "Option::is_none")]
    pub fuel_rate_lph: Option<f32>,
    /// Intake air mass flow; kept for a later fuel estimate (petrol engines only).
    #[serde(rename = "m", default, skip_serializing_if = "Option::is_none")]
    pub air_mass_gs: Option<f32>,
}

/// Intake air in each sample's stretch of time, kg; `None` if the car reported no air
/// mass at all. A sample without a reading keeps the last flow (the car reports a
/// value only when it changes), and none once the engine stops.
pub fn intake_air_kg(samples: &[Sample]) -> Option<Vec<f64>> {
    if samples.iter().all(|s| s.air_mass_gs.is_none()) {
        return None;
    }
    let mut flow = 0.0f64;
    let mut prev_ms: Option<u64> = None;
    Some(
        samples
            .iter()
            .map(|s| {
                flow = match (s.air_mass_gs, s.rpm) {
                    (Some(m), _) => m as f64,
                    (None, Some(rpm)) if rpm <= 0.0 => 0.0, // the engine stopped
                    (None, _) => flow,                       // unchanged
                };
                let ms = prev_ms.map_or(SAMPLE_EVERY_MS, |p| s.time_ms.saturating_sub(p).min(SAMPLE_EVERY_MS));
                prev_ms = Some(s.time_ms);
                flow * ms as f64 / 1e6
            })
            .collect(),
    )
}

/// Short-term consumption in l/100 km at each sample of a trip's series, by the best
/// source there is:
/// - the car's own fuel rate, where it reports one;
/// - the intake air over the last [`AIR_WINDOW_KM`], times the car's learnt
///   `fuel_per_air` (litres per kg, see [`Journal::fuel_per_air`]) — the tank level
///   alone is too coarse: many cars report it only now and then (ours mostly while
///   standing), in 0.1 l steps that also rise while the fuel settles;
/// - for a car with no air readings, how the tank level fell over the last
///   [`SHORT_TERM_WINDOW_KM`] (a least-squares slope).
///
/// `None` until enough road has passed, while the car stands (with a fuel rate), and
/// for a car that reports the air mass while its fuel-per-air is not known yet.
pub fn short_term_consumption(samples: &[Sample], fuel_per_air: Option<f64>) -> Vec<Option<f64>> {
    if let Some(air) = intake_air_kg(samples) {
        return samples
            .iter()
            .enumerate()
            .map(|(i, s)| match s.fuel_rate_lph {
                Some(rate) => rate_per_100km(rate, s.speed_kmh),
                None => air_window(samples, &air, i, fuel_per_air?),
            })
            .collect();
    }
    let mut out = Vec::with_capacity(samples.len());
    let mut from = 0;
    for (i, s) in samples.iter().enumerate() {
        if let Some(rate) = s.fuel_rate_lph {
            out.push(rate_per_100km(rate, s.speed_kmh));
            continue;
        }
        while s.distance_km - samples[from].distance_km > SHORT_TERM_WINDOW_KM {
            from += 1;
        }
        let window: Vec<(f64, f64)> =
            samples[from..=i].iter().filter_map(|w| w.fuel_l.map(|f| (w.distance_km, f as f64))).collect();
        out.push(level_slope(&window));
    }
    out
}

fn rate_per_100km(rate_lph: f32, speed_kmh: Option<f32>) -> Option<f64> {
    let speed = speed_kmh.unwrap_or(0.0);
    (speed >= 5.0).then(|| rate_lph as f64 / speed as f64 * 100.0)
}

/// The fuel burnt over the road behind sample `i` (up to [`AIR_WINDOW_KM`] of it, the
/// time standing on it included) per 100 km of that road.
fn air_window(samples: &[Sample], air: &[f64], i: usize, fuel_per_air: f64) -> Option<f64> {
    let end = samples[i].distance_km;
    let mut from = i;
    while from > 0 && end - samples[from - 1].distance_km <= AIR_WINDOW_KM {
        from -= 1;
    }
    // the road from the sample before the window (or the trip's start) to this one
    let start = if from > 0 { samples[from - 1].distance_km } else { 0.0 };
    let km = end - start;
    (km >= AIR_MIN_KM).then(|| air[from..=i].iter().sum::<f64>() * fuel_per_air / km * 100.0)
}

/// How much fuel goes with each kg of intake air, from stretches of the series where
/// the tank level was read at both ends: (litres the level fell, kg of air taken in).
/// The ratio differs by engine (about 1.3 l per 14.7 kg for petrol, roughly half of
/// that for diesel, which runs lean), so it is learnt rather than assumed.
pub fn fuel_and_air(trips: &[Vec<Sample>]) -> (f64, f64) {
    let (mut fuel, mut air) = (0.0, 0.0);
    // the first and the latest reading of the current stretch: (level, air so far)
    let mut first: Option<(f64, f64)> = None;
    let mut last = (0.0, 0.0);
    let mut close = |first: Option<(f64, f64)>, last: (f64, f64)| {
        if let Some(f) = first {
            fuel += f.0 - last.0;
            air += last.1 - f.1;
        }
    };
    let mut so_far = 0.0;
    for samples in trips {
        let Some(kg) = intake_air_kg(samples) else {
            // the air of this trip is unknown: the stretch cannot go on through it
            close(first.take(), last);
            continue;
        };
        for (s, kg) in samples.iter().zip(kg) {
            so_far += kg;
            let Some(level) = s.fuel_l.map(f64::from) else { continue };
            if first.is_some() && level - last.0 > REFUEL_MIN_LITRES {
                close(first.take(), last); // refuelled
            }
            first.get_or_insert((level, so_far));
            last = (level, so_far);
        }
    }
    close(first, last);
    (fuel, air)
}

/// How much the car's speed reads high against the phone's positions: the median, over
/// stretches of steady driving (three route points a few seconds apart at the same car
/// speed, at least [`SPEED_FACTOR_MIN_KMH`]), of the car's speed over the speed the
/// positions give. About 1.06 means the car shows 6 % more than it drives. `None`
/// with fewer than [`SPEED_FACTOR_MIN_STRETCHES`] such stretches, or for an
/// implausible result (a speedometer may read 10 % + 4 km/h high, never low).
pub fn speed_factor(tracks: &[Vec<TrackPoint>]) -> Option<f64> {
    let mut ratios = Vec::new();
    for track in tracks {
        for w in track.windows(3) {
            let (a, m, b) = (&w[0], &w[1], &w[2]);
            let dt_ms = b.0.saturating_sub(a.0);
            if !(4_000..=10_000).contains(&dt_ms) {
                continue;
            }
            let (low, high) = (a.3.min(m.3).min(b.3), a.3.max(m.3).max(b.3));
            if low < SPEED_FACTOR_MIN_KMH || high - low > 2.0 {
                continue;
            }
            let metres = Position { lat: a.1, lon: a.2 }.distance_m(&Position { lat: b.1, lon: b.2 });
            let gps_kmh = metres / dt_ms as f64 * 3600.0;
            if gps_kmh >= 20.0 {
                ratios.push(m.3 as f64 / gps_kmh);
            }
        }
    }
    if ratios.len() < SPEED_FACTOR_MIN_STRETCHES {
        return None;
    }
    ratios.sort_by(f64::total_cmp);
    let median = ratios[ratios.len() / 2];
    (0.95..=1.2).contains(&median).then_some(median)
}

/// A trip's series with its speeds and distances multiplied by `scale` (see
/// [`Journal::speed_scale`]).
pub fn scale_samples(samples: &mut [Sample], scale: f64) {
    for s in samples {
        s.distance_km *= scale;
        s.speed_kmh = s.speed_kmh.map(|v| v * scale as f32);
    }
}

/// Series recorded before the journal held a value over the gaps between the car's
/// reports (it sends one only when it changes) have holes: samples without a speed,
/// and a distance that stood still while the car drove on. This fills them — the speed
/// from the reading before while the car was clearly moving (at least 10 km/h on both
/// sides of the hole), and the road that speed covers — and returns the driving time
/// added, ms. A series recorded since has no holes and stays as it is.
pub fn fill_holes(samples: &mut [Sample]) -> u64 {
    const MOVING_KMH: f32 = 10.0;
    let (mut added_km, mut added_ms) = (0.0, 0u64);
    for i in 1..samples.len() {
        let before = samples[i - 1].speed_kmh;
        if samples[i].speed_kmh.is_none() {
            let after = samples[i + 1..].iter().find_map(|s| s.speed_kmh);
            if before.is_some_and(|v| v >= MOVING_KMH) && after.is_some_and(|v| v >= MOVING_KMH) {
                samples[i].speed_kmh = before;
            }
        }
        let own_km = samples[i].distance_km;
        let step = own_km - (samples[i - 1].distance_km - added_km);
        let dt = samples[i].time_ms.saturating_sub(samples[i - 1].time_ms);
        // a longer step: the trip was paused in between
        if let Some(v) = samples[i].speed_kmh.filter(|&v| v >= MOVING_KMH && dt <= 3 * SAMPLE_EVERY_MS) {
            let expected = v as f64 * dt as f64 / 3_600_000.0;
            if step < 0.8 * expected {
                added_km += expected - step;
                added_ms += ((expected - step) / v as f64 * 3_600_000.0) as u64;
            }
        }
        samples[i].distance_km = ((own_km + added_km) * 1000.0).round() / 1000.0;
    }
    added_ms
}

/// l/100 km from (distance, fuel level) points, or `None` if they cannot tell.
fn level_slope(points: &[(f64, f64)]) -> Option<f64> {
    let (first, last) = (points.first()?, points.last()?);
    if points.len() < 3 || last.0 - first.0 < SHORT_TERM_MIN_KM {
        return None;
    }
    // a rising level (fuel added) spoils the window
    if points.windows(2).any(|w| w[1].1 - w[0].1 > REFUEL_MIN_LITRES) {
        return None;
    }
    let n = points.len() as f64;
    let mean_d = points.iter().map(|p| p.0).sum::<f64>() / n;
    let mean_f = points.iter().map(|p| p.1).sum::<f64>() / n;
    let cov: f64 = points.iter().map(|p| (p.0 - mean_d) * (p.1 - mean_f)).sum();
    let var: f64 = points.iter().map(|p| (p.0 - mean_d).powi(2)).sum();
    (var > 0.0).then(|| (-cov / var * 100.0).max(0.0))
}

/// One finished (or still running) drive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trip {
    pub start_ms: u64,
    pub end_ms: u64,
    pub distance_km: f64,
    /// Seconds with the car actually moving.
    pub moving_s: u64,
    pub max_speed_kmh: f32,
    pub max_rpm: f32,
    pub end_odometer_km: Option<f64>,
    /// Fuel burnt, from the tank level; absent if the level was unknown or the car
    /// was refuelled during the trip. Coarse: see [`Trip::fuel_l`].
    pub fuel_used_l: Option<f64>,
    /// Intake air over the trip, kg, for cars that report the air mass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub air_kg: Option<f64>,
    /// Where the trip began and ended, when the phone's position was being recorded.
    #[serde(default)]
    pub start_pos: Option<Position>,
    #[serde(default)]
    pub end_pos: Option<Position>,
    /// Filed by the driver after the trip.
    #[serde(default)]
    pub kind: TripKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Tags the driver put on the trip (see [`Journal::tags`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Addresses of the start and end, looked up by the app from the positions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_address: Option<String>,
    #[serde(default, skip_serializing_if = "TripStats::is_empty")]
    pub stats: TripStats,
}

impl Trip {
    /// Average speed over the time the car was moving.
    pub fn avg_speed_kmh(&self) -> f64 {
        if self.moving_s == 0 { 0.0 } else { self.distance_km / (self.moving_s as f64 / 3600.0) }
    }
    /// Fuel burnt: from the intake air where the car reports it and its fuel per kg
    /// of air is known ([`Journal::fuel_per_air`]), otherwise from the tank level.
    pub fn fuel_l(&self, fuel_per_air: Option<f64>) -> Option<f64> {
        match (self.air_kg, fuel_per_air) {
            (Some(air), Some(k)) => Some(air * k),
            _ => self.fuel_used_l,
        }
    }

    /// Average consumption in l/100 km, when both fuel and a meaningful distance are
    /// known; `fuel_per_air` as for [`Trip::fuel_l`].
    pub fn consumption_l_per_100km(&self, fuel_per_air: Option<f64>) -> Option<f64> {
        let fuel = self.fuel_l(fuel_per_air)?;
        (self.distance_km >= 1.0 && fuel > 0.0).then(|| fuel / self.distance_km * 100.0)
    }

    /// The trip with its distance and top speed multiplied by `scale` (see
    /// [`Journal::speed_scale`]); the average speed and the consumption follow.
    pub fn scaled(mut self, scale: f64) -> Self {
        self.distance_km *= scale;
        self.max_speed_kmh *= scale as f32;
        self
    }
}

/// One detected fill-up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refuel {
    pub time_ms: u64,
    /// The rise of the tank level the car reported: short of what went in when the
    /// tank was filled above the top of the car's level sender.
    pub added_l: f64,
    pub fuel_after_l: f64,
    pub odometer_km: Option<f64>,
    /// Where the car was parked when it was refuelled, if known.
    #[serde(default)]
    pub pos: Option<Position>,
    /// What went in, from the receipt, as the driver entered it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_l: Option<f64>,
    /// What it cost, from the receipt (in the driver's currency).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    /// Filled to the top (the pump clicked off): two such fill-ups measure the
    /// consumption in between.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub full: bool,
}

impl Refuel {
    /// What went in: from the receipt where entered, else from the tank level.
    pub fn litres(&self) -> f64 {
        self.receipt_l.unwrap_or(self.added_l)
    }
}

/// The fuel measured at the pump: between two fill-ups to the top, what went in at the
/// second one (and at any fill-up in between) is what the car burnt on the way.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Measured {
    /// Litres burnt over the measured stretches...
    pub litres: f64,
    /// ...and the road, as the car counts it (see [`Journal::speed_scale`]): what the
    /// journal recorded, or the odometer where trips are missing.
    pub km: f64,
    /// The litres burnt over the stretches the journal recorded all the way, and the
    /// intake air over them.
    pub recorded_litres: f64,
    pub air_kg: f64,
    /// How many stretches between full fill-ups.
    pub stretches: u32,
}

/// The last reading of a data object, kept so the car's state can be shown while it
/// is out of reach.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LastValue {
    /// Always finite. (A log written before non-finite values were refused may hold
    /// `null` here, which is how JSON spells NaN; it reads as NaN and is dropped.)
    #[serde(deserialize_with = "number_or_nan")]
    pub value: f32,
    pub precision: Option<u32>,
    pub time_ms: u64,
}

fn number_or_nan<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    Ok(Option::<f32>::deserialize(d)?.unwrap_or(f32::NAN))
}

/// Sums over all finished trips.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Totals {
    pub trips: u32,
    pub distance_km: f64,
    pub moving_s: u64,
    pub fuel_used_l: f64,
}

/// Running minimum, maximum and sum of a value.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct Acc {
    min: f32,
    max: f32,
    sum: f64,
    n: u32,
}

impl Acc {
    fn add(&mut self, v: f32) {
        if !v.is_finite() {
            return;
        }
        if self.n == 0 {
            (self.min, self.max) = (v, v);
        } else {
            self.min = self.min.min(v);
            self.max = self.max.max(v);
        }
        self.sum += v as f64;
        self.n += 1;
    }

    fn mean(&self) -> Option<f32> {
        (self.n > 0).then(|| (self.sum / self.n as f64) as f32)
    }

    fn span(&self) -> Option<Span> {
        Some(Span { min: self.min, max: self.max, mean: self.mean()? })
    }
}

/// The trip's statistics as they build up.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct StatsAcc {
    rpm: Acc,
    coolant: Acc,
    oil: Acc,
    outside: Acc,
}

/// The values read since the last [`Sample`] was closed.
#[derive(Debug, Clone, Copy, Default)]
struct Bucket {
    start_ms: Option<u64>,
    last_ms: u64,
    speed: Acc,
    rpm: Acc,
    coolant: Acc,
    oil: Acc,
    outside: Acc,
    fuel: Acc,
    rate: Acc,
    air: Acc,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Active {
    start_ms: u64,
    end_ms: u64,
    /// Distance from integrating speed over time.
    integrated_km: f64,
    moving_s_x1000: u64,
    max_speed_kmh: f32,
    max_rpm: f32,
    start_odometer_km: Option<f64>,
    end_odometer_km: Option<f64>,
    start_fuel_l: Option<f64>,
    end_fuel_l: Option<f64>,
    refuelled: bool,
    paused_at_ms: Option<u64>,
    #[serde(default)]
    start_pos: Option<Position>,
    #[serde(default)]
    end_pos: Option<Position>,
    #[serde(default)]
    stats: StatsAcc,
    /// The route so far; kept in its own file, not in the journal.
    #[serde(skip)]
    track: Vec<TrackPoint>,
    /// The value series so far; also kept in its own file.
    #[serde(skip)]
    samples: Vec<Sample>,
    #[serde(skip)]
    bucket: Bucket,
    #[serde(skip)]
    last_sample: Option<(u64, f32)>, // (time, speed) of the previous speed sample
}

impl Active {
    /// Ends the current sample and adds it to the series.
    fn close_bucket(&mut self) {
        let b = std::mem::take(&mut self.bucket);
        if b.start_ms.is_none() {
            return;
        }
        // the speed has not changed since its last reading: add the road up to now
        if let Some((t0, v0)) = self.last_sample {
            let dt = b.last_ms.saturating_sub(t0);
            if dt > 0 && dt <= MAX_HOLD_MS {
                self.integrated_km += v0 as f64 * dt as f64 / 3_600_000.0;
                if v0 > 0.0 {
                    self.moving_s_x1000 += dt;
                    self.end_ms = b.last_ms;
                }
                self.last_sample = Some((b.last_ms, v0));
            }
        }
        let r = |a: Acc| a.mean().map(|v| (v * 10.0).round() / 10.0);
        // a value that did not come in this time has not changed (see MAX_HOLD_MS)
        let prev = self.samples.last().cloned().unwrap_or_default();
        self.samples.push(Sample {
            time_ms: b.last_ms,
            distance_km: (self.integrated_km * 1000.0).round() / 1000.0,
            speed_kmh: r(b.speed).or(self.last_sample.map(|(_, v)| v)),
            rpm: b.rpm.mean().map(f32::round).or(prev.rpm),
            coolant_c: r(b.coolant).or(prev.coolant_c),
            oil_c: r(b.oil).or(prev.oil_c),
            outside_c: r(b.outside).or(prev.outside_c),
            fuel_l: b.fuel.mean().map(|v| (v * 100.0).round() / 100.0).or(prev.fuel_l),
            fuel_rate_lph: b.rate.mean().map(|v| (v * 100.0).round() / 100.0).or(prev.fuel_rate_lph),
            air_mass_gs: r(b.air).or(prev.air_mass_gs),
        });
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    trips: Vec<Trip>,
    #[serde(default)]
    refuels: Vec<Refuel>,
    #[serde(default)]
    active: Option<Active>,
    #[serde(default)]
    last_fuel_l: Option<f64>,
    #[serde(default)]
    last_odometer_km: Option<f64>,
    /// Latest good reading of every data object seen, by url.
    #[serde(default)]
    last_values: BTreeMap<u32, LastValue>,
    /// The latest position fix.
    #[serde(default)]
    last_fix: Option<Fix>,
    /// Where the car was when the link last dropped.
    #[serde(default)]
    parked: Option<Fix>,
    #[serde(default)]
    profile: CarProfile,
    /// Whether the distances of trips recorded before the speed was held over gaps
    /// have been made up from their series (see [`fill_holes`]).
    #[serde(default)]
    distances_filled: bool,
    /// Tags the driver created, oldest first (the predefined ones are not stored).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    custom_tags: Vec<String>,
}

/// Which finished trips there are: their number and the latest one's start.
type TripsKey = (usize, Option<u64>);
/// A value worked out from the finished trips and the refuels, with what it came from.
type FuelCache = Cell<Option<((TripsKey, u64), Option<f64>)>>;

pub struct Journal {
    path: Option<PathBuf>,
    data: Data,
    /// Whether this connection's first fuel reading has been compared yet.
    fuel_checked: bool,
    last_save_ms: u64,
    /// Routes and series of finished trips when there is no file to keep them in (tests).
    memory_tracks: BTreeMap<u64, Vec<TrackPoint>>,
    memory_samples: BTreeMap<u64, Vec<Sample>>,
    /// Speed samples at or above [`START_SPEED_KMH`] while no trip is running: the
    /// car may be moving off. Replayed into the trip once the move is confirmed.
    moving_off: Vec<(u64, f32)>,
    /// [`Journal::fuel_per_air`], with the finished trips and the refuels it was learnt
    /// from.
    fuel_per_air_cache: FuelCache,
    /// [`Journal::speed_factor`], with the finished trips it was learnt from.
    speed_factor_cache: Cell<Option<(TripsKey, Option<f64>)>>,
    /// Counts changes to the refuels (detected, receipt entered), for the caches.
    refuels_rev: u64,
}

impl Journal {
    /// A journal that lives only in memory.
    pub fn in_memory() -> Self {
        Self::with(None, Data::default())
    }

    fn with(path: Option<PathBuf>, data: Data) -> Self {
        Self {
            path,
            data,
            fuel_checked: false,
            last_save_ms: 0,
            memory_tracks: BTreeMap::new(),
            memory_samples: BTreeMap::new(),
            moving_off: Vec::new(),
            fuel_per_air_cache: Cell::new(None),
            speed_factor_cache: Cell::new(None),
            refuels_rev: 0,
        }
    }

    /// Opens (or creates) the journal stored in `path`. An unreadable file is an
    /// error rather than silently starting empty, so a log is never overwritten. An
    /// empty file holds nothing to protect (what earlier versions could leave behind
    /// after a crash, see [`write_durably`]) and opens as an empty journal.
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let data = match std::fs::read(path) {
            Ok(bytes) if bytes.is_empty() => Data::default(),
            Ok(bytes) => {
                let mut data: Data = serde_json::from_slice(&bytes)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                data.last_values.retain(|_, v| v.value.is_finite());
                data
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Data::default(),
            Err(e) => return Err(e),
        };
        let mut journal = Self::with(Some(path.to_path_buf()), data);
        if let Some(start) = journal.data.active.as_ref().map(|a| a.start_ms) {
            let track = journal.read_track(start);
            let samples = journal.read_samples(start);
            if let Some(a) = &mut journal.data.active {
                a.track = track;
                a.samples = samples;
            }
        }
        if !journal.data.distances_filled {
            journal.fill_old_distances();
        }
        Ok(journal)
    }

    /// Finished trips, oldest first.
    pub fn trips(&self) -> &[Trip] {
        &self.data.trips
    }

    pub fn refuels(&self) -> &[Refuel] {
        &self.data.refuels
    }

    /// The trip in progress (running or paused), as it stands now.
    pub fn active_trip(&self) -> Option<Trip> {
        self.data.active.as_ref().map(summarize)
    }

    /// The latest good reading of every data object seen so far, by url. Survives
    /// restarts, so the car's last known state can be shown while disconnected.
    pub fn last_values(&self) -> &BTreeMap<u32, LastValue> {
        &self.data.last_values
    }

    /// The finished trips as CSV (one row per trip, times in UTC, decimal points).
    pub fn export_csv(&self) -> String {
        self.export_csv_of(None)
    }

    /// As [`Journal::export_csv`], for the trips that started at `starts` only (all
    /// with `None`). Tags are joined with "; ".
    pub fn export_csv_of(&self, starts: Option<&[u64]>) -> String {
        let mut out = String::from(
            "start_utc,end_utc,distance_km,moving_min,avg_speed_kmh,max_speed_kmh,max_rpm,fuel_used_l,l_per_100km,end_odometer_km,type,start_address,end_address,note,tags\n",
        );
        let opt = |v: Option<f64>, digits: usize| v.map(|v| format!("{v:.digits$}")).unwrap_or_default();
        let k = self.fuel_per_air();
        let scale = self.speed_scale();
        let wanted = |t: &&Trip| starts.is_none_or(|s| s.contains(&t.start_ms));
        for t in self.data.trips.iter().filter(wanted).map(|t| t.clone().scaled(scale)) {
            out += &format!(
                "{},{},{:.2},{:.1},{:.1},{:.0},{:.0},{},{},{},{},{},{},{},{}\n",
                iso_utc(t.start_ms),
                iso_utc(t.end_ms),
                t.distance_km,
                t.moving_s as f64 / 60.0,
                t.avg_speed_kmh(),
                t.max_speed_kmh,
                t.max_rpm,
                opt(t.fuel_l(k), 2),
                opt(t.consumption_l_per_100km(k), 1),
                opt(t.end_odometer_km, 0),
                t.kind.as_str(),
                csv_field(t.start_address.as_deref().unwrap_or("")),
                csv_field(t.end_address.as_deref().unwrap_or("")),
                csv_field(&t.note),
                csv_field(&t.tags.join("; ")),
            );
        }
        out
    }

    /// Files a finished trip: its type and a note. Returns false if there is no
    /// finished trip that started at `start_ms`.
    pub fn set_trip_details(&mut self, start_ms: u64, kind: TripKind, note: &str) -> bool {
        let Some(trip) = self.data.trips.iter_mut().find(|t| t.start_ms == start_ms) else { return false };
        trip.kind = kind;
        trip.note = note.trim().to_string();
        self.save();
        true
    }

    /// Stores the addresses the app looked up for a finished trip's ends (`None`
    /// keeps what is there).
    pub fn set_trip_addresses(&mut self, start_ms: u64, start: Option<String>, end: Option<String>) -> bool {
        let Some(trip) = self.data.trips.iter_mut().find(|t| t.start_ms == start_ms) else { return false };
        if start.is_some() {
            trip.start_address = start;
        }
        if end.is_some() {
            trip.end_address = end;
        }
        self.save();
        true
    }

    /// Every tag there is: the predefined ones, then the driver's own in the order they
    /// were created, then any other found on a trip. Names are unique ignoring case.
    pub fn tags(&self) -> Vec<String> {
        let mut out: Vec<String> = PREDEFINED_TAGS.iter().map(|t| t.to_string()).collect();
        let used = self.data.trips.iter().flat_map(|t| t.tags.iter());
        for t in self.data.custom_tags.iter().chain(used) {
            if !out.iter().any(|o| o.to_lowercase() == t.to_lowercase()) {
                out.push(t.clone());
            }
        }
        out
    }

    /// The spelling of `name` as a tag: trimmed, inner spaces collapsed, at most
    /// [`MAX_TAG_CHARS`], and the existing tag's spelling if one matches ignoring case;
    /// `None` for an empty name.
    fn tag_name(&self, name: &str) -> Option<String> {
        let clean: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_TAG_CHARS).collect();
        if clean.is_empty() {
            return None;
        }
        let lower = clean.to_lowercase();
        Some(self.tags().into_iter().find(|t| t.to_lowercase() == lower).unwrap_or(clean))
    }

    /// Creates a tag of the driver's own (nothing happens if it exists); returns its
    /// name as stored, or `None` for an empty name.
    pub fn add_tag(&mut self, name: &str) -> Option<String> {
        let tag = self.tag_name(name)?;
        if !self.tags().contains(&tag) {
            self.data.custom_tags.push(tag.clone());
            self.save();
        }
        Some(tag)
    }

    /// Deletes one of the driver's own tags and takes it off every trip; the predefined
    /// tags stay. Returns false if there is no such tag of the driver's.
    pub fn delete_tag(&mut self, name: &str) -> bool {
        if PREDEFINED_TAGS.iter().any(|t| t.eq_ignore_ascii_case(name)) {
            return false;
        }
        let before = self.data.custom_tags.len();
        self.data.custom_tags.retain(|t| t != name);
        let mut found = self.data.custom_tags.len() != before;
        for trip in &mut self.data.trips {
            let n = trip.tags.len();
            trip.tags.retain(|t| t != name);
            found |= trip.tags.len() != n;
        }
        if found {
            self.save();
        }
        found
    }

    /// Puts `tag` on the finished trips that started at `starts` (`on`), or takes it
    /// off; a new tag becomes one of the driver's own. Returns how many trips changed.
    pub fn tag_trips(&mut self, starts: &[u64], tag: &str, on: bool) -> usize {
        let Some(tag) = (if on { self.add_tag(tag) } else { self.tag_name(tag) }) else { return 0 };
        let mut changed = 0;
        for trip in self.data.trips.iter_mut().filter(|t| starts.contains(&t.start_ms)) {
            let has = trip.tags.contains(&tag);
            if on && !has {
                trip.tags.push(tag.clone());
                changed += 1;
            } else if !on && has {
                trip.tags.retain(|t| *t != tag);
                changed += 1;
            }
        }
        if changed > 0 {
            self.save();
        }
        changed
    }

    /// Files the finished trips that started at `starts` as `kind`, keeping their
    /// notes. Returns how many there were.
    pub fn set_trips_kind(&mut self, starts: &[u64], kind: TripKind) -> usize {
        let mut n = 0;
        for trip in self.data.trips.iter_mut().filter(|t| starts.contains(&t.start_ms)) {
            trip.kind = kind;
            n += 1;
        }
        if n > 0 {
            self.save();
        }
        n
    }

    /// Removes the finished trips that started at `starts`, with their routes and
    /// series. Returns how many there were.
    pub fn delete_trips(&mut self, starts: &[u64]) -> usize {
        let before = self.data.trips.len();
        self.data.trips.retain(|t| !starts.contains(&t.start_ms));
        let n = before - self.data.trips.len();
        if n == 0 {
            return 0;
        }
        for &start in starts {
            self.memory_tracks.remove(&start);
            self.memory_samples.remove(&start);
            self.remove_series(start);
        }
        self.save();
        n
    }

    /// Removes a finished trip and its route.
    pub fn delete_trip(&mut self, start_ms: u64) -> bool {
        let before = self.data.trips.len();
        self.data.trips.retain(|t| t.start_ms != start_ms);
        if self.data.trips.len() == before {
            return false;
        }
        self.memory_tracks.remove(&start_ms);
        self.memory_samples.remove(&start_ms);
        self.remove_series(start_ms);
        self.save();
        true
    }

    pub fn profile(&self) -> CarProfile {
        self.data.profile
    }

    pub fn set_profile(&mut self, profile: CarProfile) {
        let positive = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
        self.data.profile = CarProfile {
            tank_l: positive(profile.tank_l),
            service_every_km: positive(profile.service_every_km),
            service_every_days: profile.service_every_days.filter(|d| *d > 0),
            correct_speed: profile.correct_speed,
        };
        self.save();
    }

    /// Stores what the receipt of a refuel says: the litres, the cost and whether the
    /// tank was filled to the top (`None` clears a value). Returns false if there is
    /// no refuel at `time_ms`.
    pub fn set_refuel_receipt(&mut self, time_ms: u64, litres: Option<f64>, cost: Option<f64>, full: bool) -> bool {
        let Some(r) = self.data.refuels.iter_mut().find(|r| r.time_ms == time_ms) else { return false };
        let positive = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
        r.receipt_l = positive(litres);
        r.cost = positive(cost);
        r.full = full;
        self.refuels_rev += 1;
        self.save();
        true
    }

    /// What the car's speed reads over the true speed, from the routes of the latest
    /// [`SPEED_FACTOR_TRIPS`] trips (see [`speed_factor`]); `None` until enough steady
    /// driving was recorded with positions. Worked out again only when the finished
    /// trips change.
    pub fn speed_factor(&self) -> Option<f64> {
        let key = self.trips_key();
        if let Some((k, v)) = self.speed_factor_cache.get() {
            if k == key {
                return v;
            }
        }
        let n = self.data.trips.len();
        let tracks: Vec<Vec<TrackPoint>> = self.data.trips[n.saturating_sub(SPEED_FACTOR_TRIPS)..]
            .iter()
            .map(|t| self.read_track(t.start_ms))
            .collect();
        let v = speed_factor(&tracks);
        self.speed_factor_cache.set(Some((key, v)));
        v
    }

    /// What to multiply the car's speeds and distances by to get the true ones: the
    /// inverse of [`Journal::speed_factor`], or 1 while it is unknown or the driver
    /// turned the correction off. [`Journal::totals`] and [`Journal::export_csv`] have
    /// it applied; trips, series and routes are kept as the car reported them (see
    /// [`Trip::scaled`], [`scale_samples`]).
    pub fn speed_scale(&self) -> f64 {
        if !self.data.profile.corrects_speed() {
            return 1.0;
        }
        self.speed_factor().map_or(1.0, |f| 1.0 / f)
    }

    /// The fuel measured at the pump over the latest [`MEASURED_STRETCHES`] stretches
    /// between two fill-ups to the top whose receipts are entered (the closing one and
    /// any in between); `None` until there is one.
    pub fn measured(&self) -> Option<Measured> {
        let r = &self.data.refuels;
        let full: Vec<usize> = (0..r.len()).filter(|&i| r[i].full).collect();
        let mut m = Measured::default();
        for pair in full.windows(2).rev().take(MEASURED_STRETCHES) {
            let (a, b) = (&r[pair[0]], &r[pair[1]]);
            let Some(litres) = r[pair[0] + 1..=pair[1]].iter().map(|x| x.receipt_l).sum::<Option<f64>>() else {
                continue;
            };
            // The odometer is read when the link comes up, not while driving, so at a
            // refuel during a trip it can be behind by the road since: the recorded road
            // is finer, the odometer only tells whether trips are missing.
            let odometer = a.odometer_km.zip(b.odometer_km).map(|(a, b)| b - a).filter(|d| *d > 0.0);
            let recorded = self.air_between(a.time_ms, b.time_ms);
            let complete = |km: f64| odometer.is_none_or(|o| km >= 0.9 * o);
            let km = match recorded {
                Some((_, km)) if km > 0.0 && complete(km) => km,
                _ => match odometer {
                    Some(o) => o,
                    None => continue,
                },
            };
            m.litres += litres;
            m.km += km;
            m.stretches += 1;
            if let Some((air, _)) = recorded.filter(|(air, km)| *air > 0.0 && complete(*km)) {
                m.recorded_litres += litres;
                m.air_kg += air;
            }
        }
        (m.stretches > 0).then_some(m)
    }

    /// The intake air (kg) and the road (km, as the car counts it) recorded between two
    /// moments, from the finished trips' series; `None` if a trip in between has no
    /// air readings.
    fn air_between(&self, from_ms: u64, to_ms: u64) -> Option<(f64, f64)> {
        let (mut air, mut km) = (0.0, 0.0);
        for t in self.data.trips.iter().filter(|t| t.end_ms > from_ms && t.start_ms < to_ms) {
            let samples = self.read_samples(t.start_ms);
            let kg = intake_air_kg(&samples)?;
            let mut before = 0.0;
            for (s, kg) in samples.iter().zip(kg) {
                if s.time_ms > from_ms && s.time_ms <= to_ms {
                    air += kg;
                    km += s.distance_km - before;
                }
                before = s.distance_km;
            }
        }
        Some((air, km))
    }

    fn trips_key(&self) -> TripsKey {
        (self.data.trips.len(), self.data.trips.last().map(|t| t.start_ms))
    }

    /// The fuel in the tank as a share of the tank (0–1), when the tank size is
    /// set and the fuel has been read.
    pub fn fuel_fraction(&self) -> Option<f64> {
        let tank = self.data.profile.tank_l?;
        let fuel = self.data.last_values.get(&URL_FUEL_L)?.value as f64;
        Some((fuel / tank).clamp(0.0, 1.0))
    }

    /// How far off the next service is, when an interval is set and the car has
    /// reported its counters. Days count on from the time of the reading.
    pub fn service_status(&self, now_ms: u64) -> Option<ServiceStatus> {
        let p = &self.data.profile;
        let km = p.service_every_km.zip(self.data.last_values.get(&URL_KM_SINCE_SERVICE));
        let days = p.service_every_days.zip(self.data.last_values.get(&URL_DAYS_SINCE_SERVICE));
        if km.is_none() && days.is_none() {
            return None;
        }
        let km_left = km.map(|(every, since)| every - since.value as f64);
        let days_left = days.map(|(every, since)| {
            let elapsed = (now_ms.saturating_sub(since.time_ms) / DAY_MS) as i64;
            every as i64 - since.value.round() as i64 - elapsed
        });
        let read_ms = km.map(|k| k.1.time_ms).into_iter().chain(days.map(|d| d.1.time_ms)).max().unwrap_or(0);
        Some(ServiceStatus { km_left, days_left, read_ms })
    }

    pub fn trip_state(&self) -> TripState {
        match &self.data.active {
            None => TripState::Idle,
            Some(a) if a.paused_at_ms.is_some() => TripState::Paused,
            Some(_) => TripState::Running,
        }
    }

    pub fn totals(&self) -> Totals {
        let k = self.fuel_per_air();
        let scale = self.speed_scale();
        self.data.trips.iter().fold(Totals::default(), |mut t, trip| {
            t.trips += 1;
            t.distance_km += trip.distance_km * scale;
            t.moving_s += trip.moving_s;
            t.fuel_used_l += trip.fuel_l(k).unwrap_or(0.0);
            t
        })
    }

    /// A connection to the dongle was established.
    pub fn on_connected(&mut self, now_ms: u64) {
        self.fuel_checked = false;
        self.tick(now_ms);
    }

    /// The connection was lost or closed: a running trip is paused.
    pub fn on_disconnected(&mut self, now_ms: u64) {
        self.moving_off.clear();
        // the car stays where the phone last was while connected
        self.data.parked = self.data.last_fix.filter(|f| now_ms.saturating_sub(f.time_ms) <= PARKED_FIX_MAX_AGE_MS);
        if let Some(a) = &mut self.data.active {
            if a.paused_at_ms.is_none() {
                a.paused_at_ms = Some(a.end_ms);
                a.last_sample = None;
                a.close_bucket();
            }
        }
        self.save();
    }

    /// Finishes a paused trip whose grace period is over. Call now and then while
    /// disconnected. Returns the trip if one was just finished and kept.
    pub fn tick(&mut self, now_ms: u64) -> Option<Trip> {
        let paused_at = self.data.active.as_ref()?.paused_at_ms?;
        if now_ms.saturating_sub(paused_at) < TRIP_FINISH_AFTER_MS {
            return None;
        }
        self.finish()
    }

    /// Feeds the values of one message from the dongle.
    ///
    /// Values that are not finite numbers (the dongle sends the odd NaN or infinity for
    /// some objects) are ignored: they mean nothing, and JSON cannot hold them.
    pub fn on_values(&mut self, elements: &[DataElement], now_ms: u64) {
        let good = |e: &&DataElement| e.state == state::OK && e.value.is_finite();
        let get = |url| elements.iter().filter(good).find(|e| e.url == url).map(|e| e.value);
        for e in elements.iter().filter(good) {
            self.data.last_values.insert(e.url, LastValue { value: e.value, precision: e.precision, time_ms: now_ms });
        }

        if let Some(odo) = get(URL_ODOMETER) {
            self.data.last_odometer_km = Some(odo as f64);
            if let Some(a) = &mut self.data.active {
                if a.paused_at_ms.is_none() {
                    a.start_odometer_km.get_or_insert(odo as f64);
                    a.end_odometer_km = Some(odo as f64);
                }
            }
        }
        if let Some(fuel) = get(URL_FUEL_L) {
            self.on_fuel(fuel as f64, now_ms);
        }
        if let Some(rpm) = get(URL_RPM) {
            if let Some(a) = self.data.active.as_mut().filter(|a| a.paused_at_ms.is_none()) {
                a.max_rpm = a.max_rpm.max(rpm);
            }
        }
        if let Some(speed) = get(URL_SPEED) {
            self.on_speed(speed, now_ms);
        }
        if let Some(a) = self.data.active.as_mut().filter(|a| a.paused_at_ms.is_none()) {
            if a.bucket.start_ms.is_some_and(|s| now_ms.saturating_sub(s) >= SAMPLE_EVERY_MS) {
                a.close_bucket();
            }
            let b = &mut a.bucket;
            b.start_ms.get_or_insert(now_ms);
            b.last_ms = now_ms;
            let oil = get(URL_OIL).or_else(|| get(URL_OIL_DASH));
            for (v, bucket, stat) in [
                (get(URL_COOLANT), &mut b.coolant, Some(&mut a.stats.coolant)),
                (oil, &mut b.oil, Some(&mut a.stats.oil)),
                (get(URL_OUTSIDE), &mut b.outside, Some(&mut a.stats.outside)),
                (get(URL_SPEED), &mut b.speed, None),
                (get(URL_FUEL_L), &mut b.fuel, None),
                (get(URL_FUEL_RATE), &mut b.rate, None),
                (get(URL_AIR_MASS), &mut b.air, None),
            ] {
                if let Some(v) = v {
                    bucket.add(v);
                    if let Some(stat) = stat {
                        stat.add(v);
                    }
                }
            }
            if let Some(rpm) = get(URL_RPM) {
                b.rpm.add(rpm);
                if rpm > 0.0 {
                    a.stats.rpm.add(rpm);
                }
            }
        }
        if self.data.active.is_some() && now_ms.saturating_sub(self.last_save_ms) >= SAVE_EVERY_MS {
            self.save_at(now_ms);
        }
    }

    fn on_fuel(&mut self, fuel: f64, now_ms: u64) {
        if !self.fuel_checked {
            self.fuel_checked = true;
            if let Some(last) = self.data.last_fuel_l {
                let added = fuel - last;
                if added > REFUEL_MIN_LITRES {
                    self.data.refuels.push(Refuel {
                        time_ms: now_ms,
                        added_l: added,
                        fuel_after_l: fuel,
                        odometer_km: self.data.last_odometer_km,
                        pos: self.data.parked.map(|f| f.pos),
                        receipt_l: None,
                        cost: None,
                        full: false,
                    });
                    self.refuels_rev += 1;
                    if let Some(a) = &mut self.data.active {
                        a.refuelled = true;
                    }
                    self.save_at(now_ms);
                }
            }
        }
        self.data.last_fuel_l = Some(fuel);
        if let Some(a) = self.data.active.as_mut().filter(|a| a.paused_at_ms.is_none()) {
            a.start_fuel_l.get_or_insert(fuel);
            a.end_fuel_l = Some(fuel);
        }
    }

    fn on_speed(&mut self, speed: f32, now_ms: u64) {
        let running = self.data.active.as_ref().is_some_and(|a| a.paused_at_ms.is_none());
        if running {
            self.integrate(speed, now_ms);
            return;
        }
        // not driving: is the car moving off?
        if speed < START_SPEED_KMH {
            self.moving_off.clear();
            return;
        }
        if self.moving_off.last().is_some_and(|&(t, _)| now_ms.saturating_sub(t) > MAX_HOLD_MS) {
            self.moving_off.clear();
        }
        self.moving_off.push((now_ms, speed));
        let first_ms = self.moving_off[0].0;
        if now_ms.saturating_sub(first_ms) < START_HOLD_MS {
            return;
        }
        // a paused trip either resumes or, if it sat too long, ends first
        self.tick(first_ms);
        match &mut self.data.active {
            Some(a) => a.paused_at_ms = None,
            None => {
                let fix = self.data.last_fix.filter(|f| first_ms.saturating_sub(f.time_ms) <= PARKED_FIX_MAX_AGE_MS);
                self.data.active = Some(Active {
                    start_ms: first_ms,
                    end_ms: first_ms,
                    integrated_km: 0.0,
                    moving_s_x1000: 0,
                    max_speed_kmh: 0.0,
                    max_rpm: 0.0,
                    start_odometer_km: self.data.last_odometer_km,
                    end_odometer_km: self.data.last_odometer_km,
                    start_fuel_l: self.data.last_fuel_l,
                    end_fuel_l: self.data.last_fuel_l,
                    refuelled: false,
                    paused_at_ms: None,
                    start_pos: fix.map(|f| f.pos),
                    end_pos: fix.map(|f| f.pos),
                    stats: StatsAcc::default(),
                    track: Vec::new(),
                    samples: Vec::new(),
                    bucket: Bucket::default(),
                    last_sample: None,
                });
                self.save_at(now_ms);
            }
        }
        for (t, v) in std::mem::take(&mut self.moving_off) {
            self.integrate(v, t);
        }
    }

    /// Adds one speed sample to the running trip.
    fn integrate(&mut self, speed: f32, now_ms: u64) {
        let Some(a) = self.data.active.as_mut().filter(|a| a.paused_at_ms.is_none()) else { return };
        if let Some((t0, v0)) = a.last_sample {
            let dt = now_ms.saturating_sub(t0);
            let mean = match dt {
                0..=MAX_SAMPLE_GAP_MS => Some((v0 + speed) as f64 / 2.0),
                _ if dt <= MAX_HOLD_MS => Some(v0 as f64), // unchanged until now
                _ => None,
            };
            if let Some(mean) = mean {
                a.integrated_km += mean * dt as f64 / 3_600_000.0;
                if mean > 0.0 {
                    a.moving_s_x1000 += dt;
                }
            }
        }
        a.last_sample = Some((now_ms, speed));
        a.max_speed_kmh = a.max_speed_kmh.max(speed);
        a.end_ms = now_ms;
    }

    fn finish(&mut self) -> Option<Trip> {
        let mut a = self.data.active.take()?;
        a.close_bucket();
        let trip = summarize(&a);
        let kept = (trip.distance_km >= MIN_TRIP_KM).then(|| {
            self.data.trips.push(trip.clone());
            trip
        });
        if kept.is_some() {
            self.write_series(a.start_ms, &a.track, &a.samples);
        } else {
            self.remove_series(a.start_ms);
        }
        self.save();
        kept
    }

    /// Feeds a position fix from the phone. While a trip is running it extends the
    /// trip's route; the latest fix also becomes the parking position when the link
    /// drops. Fixes are thinned to one per [`TRACK_MIN_INTERVAL_MS`] and
    /// [`TRACK_MIN_DISTANCE_M`].
    pub fn on_position(&mut self, lat: f64, lon: f64, now_ms: u64) {
        if !(lat.is_finite() && lon.is_finite()) || lat.abs() > 90.0 || lon.abs() > 180.0 {
            return;
        }
        let round = |v: f64| (v * 1e6).round() / 1e6; // about 0.1 m; keeps the files small
        let pos = Position { lat: round(lat), lon: round(lon) };
        self.data.last_fix = Some(Fix { pos, time_ms: now_ms });
        let Some(a) = self.data.active.as_mut().filter(|a| a.paused_at_ms.is_none()) else { return };
        a.start_pos.get_or_insert(pos);
        a.end_pos = Some(pos);
        let far_enough = a.track.last().is_none_or(|last| {
            now_ms.saturating_sub(last.0) >= TRACK_MIN_INTERVAL_MS
                && Position { lat: last.1, lon: last.2 }.distance_m(&pos) >= TRACK_MIN_DISTANCE_M
        });
        if far_enough {
            let speed = a.last_sample.map_or(0.0, |(_, v)| v);
            a.track.push(TrackPoint(now_ms, pos.lat, pos.lon, speed));
        }
    }

    /// The route of the trip that started at `start_ms` (finished or in progress);
    /// empty when no position was recorded.
    pub fn track(&self, start_ms: u64) -> Vec<TrackPoint> {
        match &self.data.active {
            Some(a) if a.start_ms == start_ms => a.track.clone(),
            _ => self.read_track(start_ms),
        }
    }

    /// Litres of fuel per kg of intake air for this car: from the receipts once they
    /// measured [`MEASURED_MIN_LITRES`] over recorded road ([`Journal::measured`]),
    /// else learnt from how the tank level fell over the latest [`FUEL_PER_AIR_TRIPS`]
    /// trips against the air the engine took in; `None` until the level has fallen by
    /// [`FUEL_PER_AIR_MIN_LITRES`] (or for a car that does not report the air mass).
    /// Worked out again only when the finished trips or the refuels change.
    pub fn fuel_per_air(&self) -> Option<f64> {
        let key = (self.trips_key(), self.refuels_rev);
        if let Some((k, v)) = self.fuel_per_air_cache.get() {
            if k == key {
                return v;
            }
        }
        let measured = self.measured().filter(|m| m.recorded_litres >= MEASURED_MIN_LITRES && m.air_kg > 0.0);
        let v = measured.map(|m| m.recorded_litres / m.air_kg).or_else(|| {
            let n = self.data.trips.len();
            let series: Vec<Vec<Sample>> = self.data.trips[n.saturating_sub(FUEL_PER_AIR_TRIPS)..]
                .iter()
                .map(|t| self.read_samples(t.start_ms))
                .collect();
            let (fuel, air) = fuel_and_air(&series);
            (fuel >= FUEL_PER_AIR_MIN_LITRES && air > 0.0).then(|| fuel / air)
        });
        self.fuel_per_air_cache.set(Some((key, v)));
        v
    }

    /// The value series of the trip that started at `start_ms` (finished or in
    /// progress); empty for trips recorded before series were kept.
    pub fn samples(&self, start_ms: u64) -> Vec<Sample> {
        match &self.data.active {
            Some(a) if a.start_ms == start_ms => a.samples.clone(),
            _ => self.read_samples(start_ms),
        }
    }

    /// Where the car was when the link last dropped, with the time of that fix.
    pub fn parked(&self) -> Option<Fix> {
        self.data.parked
    }

    /// Routes and value series live next to the journal, small files per trip
    /// (`<start>.json`, `<start>.samples.json`), so the journal itself stays quick to
    /// load and rewrite.
    fn series_file(&self, start_ms: u64, suffix: &str) -> Option<PathBuf> {
        let path = self.path.as_ref()?;
        Some(path.with_extension("tracks").join(format!("{start_ms}{suffix}.json")))
    }

    fn read_file<T: serde::de::DeserializeOwned + Default>(&self, start_ms: u64, suffix: &str) -> Option<T> {
        let file = self.series_file(start_ms, suffix)?;
        Some(std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default())
    }

    fn read_track(&self, start_ms: u64) -> Vec<TrackPoint> {
        self.read_file(start_ms, TRACK_SUFFIX)
            .unwrap_or_else(|| self.memory_tracks.get(&start_ms).cloned().unwrap_or_default())
    }

    fn read_samples(&self, start_ms: u64) -> Vec<Sample> {
        let mut samples = self.read_raw_samples(start_ms);
        fill_holes(&mut samples);
        samples
    }

    fn read_raw_samples(&self, start_ms: u64) -> Vec<Sample> {
        self.read_file(start_ms, SAMPLES_SUFFIX)
            .unwrap_or_else(|| self.memory_samples.get(&start_ms).cloned().unwrap_or_default())
    }

    /// Once, for trips recorded before the speed was held over gaps: adds the road
    /// they left out (up to a third on the motorway), and their intake air.
    fn fill_old_distances(&mut self) {
        for i in 0..self.data.trips.len() {
            let mut samples = self.read_raw_samples(self.data.trips[i].start_ms);
            let Some(raw_km) = samples.last().map(|s| s.distance_km) else { continue };
            let moving_ms = fill_holes(&mut samples);
            let added_km = samples.last().map_or(0.0, |s| s.distance_km) - raw_km;
            let t = &mut self.data.trips[i];
            if t.air_kg.is_none() {
                t.air_kg = intake_air_kg(&samples).map(|kg| kg.iter().sum());
            }
            // only where the distance came from the speed (not from the odometer)
            if added_km > 0.0 && (t.distance_km - raw_km).abs() < 0.5 {
                t.distance_km += added_km;
                t.moving_s += moving_ms / 1000;
            }
        }
        self.data.distances_filled = true;
        self.save();
    }

    /// Writes one series file (nothing for an empty series).
    fn write_file<T: Serialize>(&self, start_ms: u64, suffix: &str, items: &[T]) {
        if items.is_empty() {
            return;
        }
        if let (Some(file), Ok(bytes)) = (self.series_file(start_ms, suffix), serde_json::to_vec(items)) {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = write_durably(&file, &bytes);
        }
    }

    fn write_series(&mut self, start_ms: u64, track: &[TrackPoint], samples: &[Sample]) {
        if self.path.is_some() {
            self.write_file(start_ms, TRACK_SUFFIX, track);
            self.write_file(start_ms, SAMPLES_SUFFIX, samples);
        } else {
            if !track.is_empty() {
                self.memory_tracks.insert(start_ms, track.to_vec());
            }
            if !samples.is_empty() {
                self.memory_samples.insert(start_ms, samples.to_vec());
            }
        }
    }

    fn remove_series(&self, start_ms: u64) {
        for suffix in [TRACK_SUFFIX, SAMPLES_SUFFIX] {
            if let Some(file) = self.series_file(start_ms, suffix) {
                let _ = std::fs::remove_file(file);
            }
        }
    }

    /// Writes the journal to its file now (it is otherwise saved on every change of
    /// state and once a minute during a trip).
    pub fn flush(&self) {
        self.save();
    }

    fn save_at(&mut self, now_ms: u64) {
        self.last_save_ms = now_ms;
        self.save();
    }

    /// Best effort: the journal keeps working in memory if the disk write fails.
    fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Some(a) = &self.data.active {
            self.write_file(a.start_ms, TRACK_SUFFIX, &a.track);
            self.write_file(a.start_ms, SAMPLES_SUFFIX, &a.samples);
        }
        let Ok(bytes) = serde_json::to_vec(&self.data) else { return };
        let _ = write_durably(path, &bytes);
    }
}

const TRACK_SUFFIX: &str = "";
const SAMPLES_SUFFIX: &str = ".samples";

/// Replaces the file at `path` with `bytes` so that a crash or a power loss at any
/// moment leaves either the old contents or the new ones: written to a temporary file,
/// flushed to the disk, renamed over the old file, and the directory flushed too.
/// (A plain write and rename without the flush can leave an empty file behind after
/// the phone goes down, which is how a test phone lost a trip log.)
fn write_durably(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        if let Ok(dir) = std::fs::File::open(dir) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

/// Quotes a free-text CSV field when it needs it (RFC 4180).
fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` for a time in milliseconds since the Unix epoch.
pub fn iso_utc(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // civil-from-days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn summarize(a: &Active) -> Trip {
    // Two sources of distance: the odometer (authoritative, but whole kilometres) and
    // the speed integral (fine-grained, but it misses gaps and inherits the
    // speedometer's few-percent error).
    let odometer_delta = match (a.start_odometer_km, a.end_odometer_km) {
        (Some(s), Some(e)) if e >= s => Some(e - s),
        _ => None,
    };
    let integral = a.integrated_km;
    let distance_km = match odometer_delta {
        // they agree to within the odometer's resolution: keep the finer value
        Some(d) if (d - integral).abs() <= 1.5 => integral,
        // the odometer fell far behind the integral: it is not being updated
        Some(d) if d < integral - (0.1 * integral).max(1.5) => integral,
        // otherwise the integral missed some driving or drifted: trust the odometer
        Some(d) => d,
        None => integral,
    };
    let fuel_used_l = match (a.start_fuel_l, a.end_fuel_l) {
        (Some(start), Some(end)) if !a.refuelled && start >= end => Some(start - end),
        _ => None,
    };
    Trip {
        start_ms: a.start_ms,
        end_ms: a.paused_at_ms.unwrap_or(a.end_ms),
        distance_km,
        moving_s: a.moving_s_x1000 / 1000,
        max_speed_kmh: a.max_speed_kmh,
        max_rpm: a.max_rpm,
        end_odometer_km: a.end_odometer_km,
        fuel_used_l,
        air_kg: intake_air_kg(&a.samples).map(|kg| kg.iter().sum()),
        start_pos: a.start_pos,
        end_pos: a.end_pos,
        kind: TripKind::Unset,
        note: String::new(),
        tags: Vec::new(),
        start_address: None,
        end_address: None,
        stats: TripStats {
            rpm: a.stats.rpm.span(),
            coolant_c: a.stats.coolant.span(),
            oil_c: a.stats.oil.span(),
            outside_c: a.stats.outside.span(),
        },
    }
}
