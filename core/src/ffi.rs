//! UniFFI facade: the read API ([`crate::link`]) as seen from Kotlin and Swift.
//!
//! The app implements [`ByteTransport`] on top of its Bluetooth channel (Android:
//! an RFCOMM `BluetoothSocket`), hands it to [`Dongle::connect`] with the label PIN,
//! subscribes, and then calls [`Dongle::next_readings`] in a loop on a background
//! thread. All calls block; none may run on the UI thread.

use std::sync::{Arc, Mutex};

use crate::dongle::{self, APP_SUBSCRIPTIONS};
use crate::link::DongleLink;
use crate::tls_client::HsError;
use crate::transport::Transport;

/// Why a transport call failed (raised by the app's [`ByteTransport`]).
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum TransportError {
    #[error("Bluetooth I/O failed: {0}")]
    Io(String),
}

impl From<uniffi::UnexpectedUniFFICallbackError> for TransportError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Io(e.reason)
    }
}

/// The byte channel to the dongle, implemented by the app.
#[uniffi::export(foreign)]
pub trait ByteTransport: Send + Sync {
    /// Sends all of `data`.
    fn send(&self, data: Vec<u8>) -> Result<(), TransportError>;
    /// Blocks until at least one byte is available and returns up to `max_len`
    /// bytes. An empty result means the connection is closed.
    fn recv(&self, max_len: u32) -> Result<Vec<u8>, TransportError>;
}

struct Foreign(Arc<dyn ByteTransport>);

impl Transport for Foreign {
    fn send(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.0.send(data.to_vec()).map_err(std::io::Error::other)
    }
    fn recv(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let data = self.0.recv(buf.len() as u32).map_err(std::io::Error::other)?;
        if data.len() > buf.len() {
            return Err(std::io::Error::other("transport returned more than max_len"));
        }
        buf[..data.len()].copy_from_slice(&data);
        Ok(data.len())
    }
}

#[derive(Debug, thiserror::Error, uniffi::Error, PartialEq)]
#[uniffi(flat_error)]
pub enum DongleError {
    #[error("Bluetooth connection failed")]
    Io,
    #[error("the dongle closed the connection")]
    Closed,
    #[error("the dongle rejected the PIN")]
    WrongPin,
    #[error("the dongle sent TLS alert {0}")]
    Alert(u8),
    #[error("unexpected data from the dongle: {0}")]
    Protocol(String),
}

impl From<HsError> for DongleError {
    fn from(e: HsError) -> Self {
        match e {
            HsError::Io => Self::Io,
            HsError::Closed => Self::Closed,
            HsError::Alert { description, .. } => Self::Alert(description),
            other => Self::Protocol(other.to_string()),
        }
    }
}

/// One live value, in `unit` when the signal is known.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Reading {
    /// Numeric data-object id (`category << 16 | index`).
    pub url: u32,
    /// False when the dongle reports no data for this object right now.
    pub available: bool,
    pub value: f32,
    /// Suggested number of decimals.
    pub precision: u32,
    /// Signal name and unit, when the object's meaning is known.
    pub name: Option<String>,
    pub unit: Option<String>,
}

impl From<dongle::DataElement> for Reading {
    fn from(e: dongle::DataElement) -> Self {
        let sig = dongle::signal(e.url);
        Self {
            url: e.url,
            available: e.state != dongle::state::NODATA,
            value: e.value,
            precision: e.precision.unwrap_or(1),
            name: sig.map(|s| s.name.to_string()),
            unit: sig.map(|s| s.unit.to_string()),
        }
    }
}

/// An authenticated connection to the dongle.
///
/// Calls are serialized: while one thread is blocked in [`Dongle::next_readings`],
/// other calls wait. Subscribe first, then read.
#[derive(uniffi::Object)]
pub struct Dongle {
    link: Mutex<DongleLink<Foreign>>,
}

#[uniffi::export]
impl Dongle {
    /// Authenticates with the PIN printed on the dongle's label (TLS-SRP).
    #[uniffi::constructor]
    pub fn connect(transport: Arc<dyn ByteTransport>, pin: String) -> Result<Arc<Self>, DongleError> {
        let link = DongleLink::connect(Foreign(transport), &pin).map_err(|e| match e {
            // bad_record_mac in reply to our Finished: the SRP secrets differ
            HsError::Alert { description: 20, .. } => DongleError::WrongPin,
            other => other.into(),
        })?;
        Ok(Arc::new(Self { link: Mutex::new(link) }))
    }

    /// Subscribes to one diagnostic parameter, updated every `rate_ms`.
    pub fn subscribe(&self, param_id: u32, rate_ms: u32) -> Result<(), DongleError> {
        self.link.lock().unwrap().subscribe(param_id, rate_ms)?;
        Ok(())
    }

    /// Subscribes to the same parameters, at the same rates, as the original app.
    pub fn subscribe_defaults(&self) -> Result<(), DongleError> {
        let mut link = self.link.lock().unwrap();
        for (param, rate) in APP_SUBSCRIPTIONS {
            link.subscribe(param, rate)?;
        }
        Ok(())
    }

    /// Blocks until the dongle sends its next message and returns the values in it
    /// (possibly none, for messages that carry no readings).
    pub fn next_readings(&self) -> Result<Vec<Reading>, DongleError> {
        let rsp = self.link.lock().unwrap().next_response()?;
        Ok(rsp.elements.into_iter().map(Reading::from).collect())
    }
}

fn elements(readings: &[Reading]) -> Vec<dongle::DataElement> {
    readings
        .iter()
        .map(|r| dongle::DataElement {
            url: r.url,
            state: if r.available { dongle::state::OK } else { dongle::state::NODATA },
            value: r.value,
            precision: Some(r.precision),
        })
        .collect()
}

// ---- trip and refuel journal ----

use crate::journal::{scale_samples, CarProfile, Journal, Refuel, Sample, ServiceStatus, Span, Totals, Trip, TripKind};

#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum JournalError {
    #[error("the trip log could not be read: {0}")]
    Unreadable(String),
}

/// A drive. Times are milliseconds since the Unix epoch.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TripRecord {
    pub start_ms: u64,
    pub end_ms: u64,
    pub distance_km: f64,
    /// Seconds with the car actually moving.
    pub moving_s: u64,
    pub avg_speed_kmh: f64,
    pub max_speed_kmh: f32,
    pub max_rpm: f32,
    pub end_odometer_km: Option<f64>,
    pub fuel_used_l: Option<f64>,
    pub consumption_l_per_100km: Option<f64>,
    /// Where the trip began and ended, when positions were being recorded.
    pub start: Option<GeoPoint>,
    pub end: Option<GeoPoint>,
    /// Filed by the driver.
    pub kind: TripKind,
    pub note: String,
    pub tags: Vec<String>,
    /// Addresses the app looked up for the start and end.
    pub start_address: Option<String>,
    pub end_address: Option<String>,
    /// Engine speed while the engine ran, and the temperatures, over the trip; absent
    /// when the car did not report them or the trip predates these statistics.
    pub rpm: Option<ValueSpan>,
    pub coolant_c: Option<ValueSpan>,
    pub oil_c: Option<ValueSpan>,
    pub outside_c: Option<ValueSpan>,
}

/// The lowest, highest and mean value of something over a trip.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct ValueSpan {
    pub min: f32,
    pub max: f32,
    pub mean: f32,
}

impl From<Span> for ValueSpan {
    fn from(s: Span) -> Self {
        Self { min: s.min, max: s.max, mean: s.mean }
    }
}

/// One point of a trip's value series (the means over about ten seconds).
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct TripSample {
    pub time_ms: u64,
    /// How far into the trip.
    pub distance_km: f64,
    pub speed_kmh: Option<f32>,
    pub rpm: Option<f32>,
    pub coolant_c: Option<f32>,
    pub oil_c: Option<f32>,
    pub outside_c: Option<f32>,
    pub fuel_l: Option<f32>,
    /// Short-term consumption here, l/100 km; see
    /// [`crate::journal::short_term_consumption`].
    pub consumption_l_per_100km: Option<f64>,
}

impl TripSample {
    /// `scale` as for [`Journal::speed_scale`].
    fn series(samples: &[Sample], fuel_per_air: Option<f64>, scale: f64) -> Vec<Self> {
        let mut samples = samples.to_vec();
        scale_samples(&mut samples, scale);
        let consumption = crate::journal::short_term_consumption(&samples, fuel_per_air);
        samples
            .iter()
            .zip(consumption)
            .map(|(s, c)| Self {
                time_ms: s.time_ms,
                distance_km: s.distance_km,
                speed_kmh: s.speed_kmh,
                rpm: s.rpm,
                coolant_c: s.coolant_c,
                oil_c: s.oil_c,
                outside_c: s.outside_c,
                fuel_l: s.fuel_l,
                consumption_l_per_100km: c,
            })
            .collect()
    }
}

/// Facts about the car entered by the driver. Absent values are not set.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct CarSettings {
    pub tank_l: Option<f64>,
    pub service_every_km: Option<f64>,
    pub service_every_days: Option<u32>,
    /// Correct speeds and distances by the speedometer's error learnt from the routes
    /// ([`TripJournal::speed_factor`]).
    pub correct_speed: bool,
}

impl From<CarProfile> for CarSettings {
    fn from(p: CarProfile) -> Self {
        Self {
            tank_l: p.tank_l,
            service_every_km: p.service_every_km,
            service_every_days: p.service_every_days,
            correct_speed: p.corrects_speed(),
        }
    }
}

/// How far off the next service is; negative values are overdue.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct ServiceDue {
    pub km_left: Option<f64>,
    pub days_left: Option<i64>,
    /// True within 1000 km or 30 days of the service.
    pub soon: bool,
    /// When the car's counters were last read.
    pub read_ms: u64,
}

impl From<ServiceStatus> for ServiceDue {
    fn from(s: ServiceStatus) -> Self {
        Self { km_left: s.km_left, days_left: s.days_left, soon: s.due_soon(), read_ms: s.read_ms }
    }
}

/// A place, in degrees (WGS 84).
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct GeoPoint {
    pub lat: f64,
    pub lon: f64,
}

impl From<crate::journal::Position> for GeoPoint {
    fn from(p: crate::journal::Position) -> Self {
        Self { lat: p.lat, lon: p.lon }
    }
}

/// One point of a trip's route.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct RoutePoint {
    pub time_ms: u64,
    pub lat: f64,
    pub lon: f64,
    pub speed_kmh: f32,
}

/// Where the car was left, and when.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct ParkedAt {
    pub lat: f64,
    pub lon: f64,
    pub time_ms: u64,
}

impl TripRecord {
    /// `fuel_per_air` as for [`Trip::fuel_l`], `scale` as for [`Journal::speed_scale`].
    fn new(t: Trip, fuel_per_air: Option<f64>, scale: f64) -> Self {
        let t = t.scaled(scale);
        Self {
            avg_speed_kmh: t.avg_speed_kmh(),
            consumption_l_per_100km: t.consumption_l_per_100km(fuel_per_air),
            fuel_used_l: t.fuel_l(fuel_per_air),
            start_ms: t.start_ms,
            end_ms: t.end_ms,
            distance_km: t.distance_km,
            moving_s: t.moving_s,
            max_speed_kmh: t.max_speed_kmh,
            max_rpm: t.max_rpm,
            end_odometer_km: t.end_odometer_km,
            start: t.start_pos.map(GeoPoint::from),
            end: t.end_pos.map(GeoPoint::from),
            kind: t.kind,
            note: t.note,
            tags: t.tags,
            start_address: t.start_address,
            end_address: t.end_address,
            rpm: t.stats.rpm.map(ValueSpan::from),
            coolant_c: t.stats.coolant_c.map(ValueSpan::from),
            oil_c: t.stats.oil_c.map(ValueSpan::from),
            outside_c: t.stats.outside_c.map(ValueSpan::from),
        }
    }
}

/// A detected fill-up.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RefuelRecord {
    pub time_ms: u64,
    /// What went in: from the receipt where entered, else the rise of the tank level.
    pub litres: f64,
    /// The rise of the tank level the car reported (short when the tank was filled to
    /// the top).
    pub added_l: f64,
    pub fuel_after_l: f64,
    pub odometer_km: Option<f64>,
    pub position: Option<GeoPoint>,
    /// From the receipt, as the driver entered it.
    pub receipt_l: Option<f64>,
    pub cost: Option<f64>,
    /// Filled to the top.
    pub full: bool,
}

impl From<&Refuel> for RefuelRecord {
    fn from(r: &Refuel) -> Self {
        Self {
            time_ms: r.time_ms,
            litres: r.litres(),
            added_l: r.added_l,
            fuel_after_l: r.fuel_after_l,
            odometer_km: r.odometer_km,
            position: r.pos.map(GeoPoint::from),
            receipt_l: r.receipt_l,
            cost: r.cost,
            full: r.full,
        }
    }
}

/// The consumption measured at the pump, between fill-ups to the top.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct MeasuredConsumption {
    pub l_per_100km: f64,
    pub litres: f64,
    /// The road over the measured stretches (corrected as the trips are).
    pub distance_km: f64,
    /// How many stretches between full fill-ups.
    pub stretches: u32,
}

/// A remembered value: what a data object last read, and when.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LastReading {
    pub url: u32,
    pub value: f32,
    pub precision: u32,
    pub time_ms: u64,
    pub name: Option<String>,
    pub unit: Option<String>,
}

/// Sums over all finished trips.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct JournalTotals {
    pub trips: u32,
    pub distance_km: f64,
    pub moving_s: u64,
    pub fuel_used_l: f64,
}

impl From<Totals> for JournalTotals {
    fn from(t: Totals) -> Self {
        Self { trips: t.trips, distance_km: t.distance_km, moving_s: t.moving_s, fuel_used_l: t.fuel_used_l }
    }
}

/// The log of trips and refuels, fed from the live values. The app tells it when the
/// link comes and goes and passes every batch of readings with the current time
/// (milliseconds since the Unix epoch). See [`crate::journal`] for the rules.
#[derive(uniffi::Object)]
pub struct TripJournal {
    inner: Mutex<Journal>,
}

#[uniffi::export]
impl TripJournal {
    /// Opens (or creates) the journal file at `path`.
    #[uniffi::constructor]
    pub fn open(path: String) -> Result<Arc<Self>, JournalError> {
        let journal = Journal::open(std::path::Path::new(&path))
            .map_err(|e| JournalError::Unreadable(e.to_string()))?;
        Ok(Arc::new(Self { inner: Mutex::new(journal) }))
    }

    pub fn on_connected(&self, now_ms: u64) {
        self.inner.lock().unwrap().on_connected(now_ms);
    }

    pub fn on_disconnected(&self, now_ms: u64) {
        self.inner.lock().unwrap().on_disconnected(now_ms);
    }

    pub fn on_readings(&self, readings: Vec<Reading>, now_ms: u64) {
        self.inner.lock().unwrap().on_values(&elements(&readings), now_ms);
    }

    /// Finishes a paused trip whose grace period has passed; returns it if so.
    pub fn tick(&self, now_ms: u64) -> Option<TripRecord> {
        let mut j = self.inner.lock().unwrap();
        let trip = j.tick(now_ms)?;
        Some(TripRecord::new(trip, j.fuel_per_air(), j.speed_scale()))
    }

    /// Finished trips, newest first.
    pub fn trips(&self) -> Vec<TripRecord> {
        let j = self.inner.lock().unwrap();
        let (k, scale) = (j.fuel_per_air(), j.speed_scale());
        j.trips().iter().rev().map(|t| TripRecord::new(t.clone(), k, scale)).collect()
    }

    /// The trip in progress (running or paused), if any.
    pub fn active_trip(&self) -> Option<TripRecord> {
        let j = self.inner.lock().unwrap();
        j.active_trip().map(|t| TripRecord::new(t, j.fuel_per_air(), j.speed_scale()))
    }

    /// Detected refuels, newest first.
    pub fn refuels(&self) -> Vec<RefuelRecord> {
        self.inner.lock().unwrap().refuels().iter().rev().map(RefuelRecord::from).collect()
    }

    /// Stores what the receipt of the refuel at `time_ms` says (`None` clears a value);
    /// false if there is no such refuel.
    pub fn set_refuel_receipt(&self, time_ms: u64, litres: Option<f64>, cost: Option<f64>, full: bool) -> bool {
        self.inner.lock().unwrap().set_refuel_receipt(time_ms, litres, cost, full)
    }

    /// The consumption measured from the receipts between fill-ups to the top; `None`
    /// until there are two such fill-ups with the receipt of the later one entered.
    pub fn measured_consumption(&self) -> Option<MeasuredConsumption> {
        let j = self.inner.lock().unwrap();
        let m = j.measured()?;
        let km = m.km * j.speed_scale();
        (km > 0.0).then(|| MeasuredConsumption {
            l_per_100km: m.litres / km * 100.0,
            litres: m.litres,
            distance_km: km,
            stretches: m.stretches,
        })
    }

    /// How much the car's speed reads high (1.06 = 6 % more than the true speed),
    /// learnt from the routes; `None` until enough driving was recorded with positions.
    pub fn speed_factor(&self) -> Option<f64> {
        self.inner.lock().unwrap().speed_factor()
    }

    /// What the app multiplies live speed readings by to show the true speed, as the
    /// journal does with the trips: 1 while the factor is unknown or the correction is
    /// off.
    pub fn speed_scale(&self) -> f64 {
        self.inner.lock().unwrap().speed_scale()
    }

    pub fn totals(&self) -> JournalTotals {
        self.inner.lock().unwrap().totals().into()
    }

    /// The last known value of every data object seen, with the time it was read, so
    /// the car's state can be shown while it is out of reach.
    pub fn last_values(&self) -> Vec<LastReading> {
        self.inner
            .lock()
            .unwrap()
            .last_values()
            .iter()
            .map(|(&url, v)| {
                let sig = dongle::signal(url);
                LastReading {
                    url,
                    value: v.value,
                    precision: v.precision.unwrap_or(1),
                    time_ms: v.time_ms,
                    name: sig.map(|s| s.name.to_string()),
                    unit: sig.map(|s| s.unit.to_string()),
                }
            })
            .collect()
    }

    /// Feeds a position fix from the phone (degrees, WGS 84). See
    /// [`crate::journal::Journal::on_position`].
    pub fn on_position(&self, lat: f64, lon: f64, now_ms: u64) {
        self.inner.lock().unwrap().on_position(lat, lon, now_ms);
    }

    /// The route of the trip that started at `start_ms`; empty if none was recorded.
    pub fn track(&self, start_ms: u64) -> Vec<RoutePoint> {
        let j = self.inner.lock().unwrap();
        let scale = j.speed_scale() as f32;
        j.track(start_ms)
            .into_iter()
            .map(|p| RoutePoint { time_ms: p.0, lat: p.1, lon: p.2, speed_kmh: p.3 * scale })
            .collect()
    }

    /// The value series of the trip that started at `start_ms`, with the short-term
    /// consumption along it; empty for trips recorded before series were kept.
    pub fn samples(&self, start_ms: u64) -> Vec<TripSample> {
        let j = self.inner.lock().unwrap();
        TripSample::series(&j.samples(start_ms), j.fuel_per_air(), j.speed_scale())
    }

    /// Where the car was when the link last dropped.
    pub fn parked(&self) -> Option<ParkedAt> {
        self.inner.lock().unwrap().parked().map(|f| ParkedAt { lat: f.pos.lat, lon: f.pos.lon, time_ms: f.time_ms })
    }

    /// True while a trip is being recorded (the car is connected and has moved).
    pub fn trip_running(&self) -> bool {
        self.inner.lock().unwrap().trip_state() == crate::journal::TripState::Running
    }

    /// The finished trips as CSV text.
    pub fn export_csv(&self) -> String {
        self.inner.lock().unwrap().export_csv()
    }

    /// Files the finished trip that started at `start_ms`; false if there is none.
    pub fn set_trip_details(&self, start_ms: u64, kind: TripKind, note: String) -> bool {
        self.inner.lock().unwrap().set_trip_details(start_ms, kind, &note)
    }

    /// Stores looked-up addresses for a finished trip's ends (`None` keeps the old one).
    pub fn set_trip_addresses(&self, start_ms: u64, start: Option<String>, end: Option<String>) -> bool {
        self.inner.lock().unwrap().set_trip_addresses(start_ms, start, end)
    }

    /// Deletes a finished trip and its route; false if there is none.
    pub fn delete_trip(&self, start_ms: u64) -> bool {
        self.inner.lock().unwrap().delete_trip(start_ms)
    }

    /// Every tag: the predefined ones, the driver's own, any other used on a trip.
    pub fn tags(&self) -> Vec<String> {
        self.inner.lock().unwrap().tags()
    }

    /// Creates a tag of the driver's own; returns its stored name (`None` if empty).
    pub fn add_tag(&self, name: String) -> Option<String> {
        self.inner.lock().unwrap().add_tag(&name)
    }

    /// Deletes one of the driver's own tags and takes it off every trip.
    pub fn delete_tag(&self, name: String) -> bool {
        self.inner.lock().unwrap().delete_tag(&name)
    }

    /// Puts a tag on the finished trips that started at `starts`, or takes it off;
    /// returns how many changed.
    pub fn tag_trips(&self, starts: Vec<u64>, tag: String, on: bool) -> u32 {
        self.inner.lock().unwrap().tag_trips(&starts, &tag, on) as u32
    }

    /// Files the finished trips that started at `starts` as `kind`; returns how many.
    pub fn set_trips_kind(&self, starts: Vec<u64>, kind: TripKind) -> u32 {
        self.inner.lock().unwrap().set_trips_kind(&starts, kind) as u32
    }

    /// Deletes the finished trips that started at `starts`; returns how many.
    pub fn delete_trips(&self, starts: Vec<u64>) -> u32 {
        self.inner.lock().unwrap().delete_trips(&starts) as u32
    }

    /// The finished trips that started at `starts` as CSV text.
    pub fn export_csv_of(&self, starts: Vec<u64>) -> String {
        self.inner.lock().unwrap().export_csv_of(Some(&starts))
    }

    pub fn car_settings(&self) -> CarSettings {
        self.inner.lock().unwrap().profile().into()
    }

    /// Stores the car's settings; non-positive values clear a setting.
    pub fn set_car_settings(&self, settings: CarSettings) {
        self.inner.lock().unwrap().set_profile(CarProfile {
            tank_l: settings.tank_l,
            service_every_km: settings.service_every_km,
            service_every_days: settings.service_every_days,
            correct_speed: Some(settings.correct_speed),
        });
    }

    /// The last known fuel in the tank as a share of the tank (0–1), when the tank
    /// size is set.
    pub fn fuel_fraction(&self) -> Option<f64> {
        self.inner.lock().unwrap().fuel_fraction()
    }

    /// How far off the next service is, when an interval is set and the car has
    /// reported its counters.
    pub fn service_due(&self, now_ms: u64) -> Option<ServiceDue> {
        self.inner.lock().unwrap().service_status(now_ms).map(ServiceDue::from)
    }
}

/// The tags every journal offers; the driver's own come on top (see
/// [`TripJournal::tags`]).
#[uniffi::export]
pub fn predefined_tags() -> Vec<String> {
    crate::journal::PREDEFINED_TAGS.iter().map(|t| t.to_string()).collect()
}

// ---- recording the value stream ----

#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum RecordingError {
    #[error("the recording could not be written: {0}")]
    Io(String),
}

/// Records the value stream to a file (JSON Lines, see [`crate::recording`]) so a
/// drive can be replayed later at the desk. Feed it the same calls as the
/// [`TripJournal`]. Writing is best effort: after a failed write (disk full) the
/// recording stops and [`ValueRecorder::failed`] turns true.
#[derive(uniffi::Object)]
pub struct ValueRecorder {
    inner: Mutex<Option<crate::recording::Recorder>>,
}

impl ValueRecorder {
    fn with(&self, f: impl FnOnce(&mut crate::recording::Recorder) -> std::io::Result<()>) {
        let mut guard = self.inner.lock().unwrap();
        if let Some(rec) = guard.as_mut() {
            if f(rec).is_err() {
                *guard = None;
            }
        }
    }
}

#[uniffi::export]
impl ValueRecorder {
    /// Opens `path` for appending (creating it and its directory if needed).
    #[uniffi::constructor]
    pub fn open(path: String, now_ms: u64) -> Result<Arc<Self>, RecordingError> {
        let rec = crate::recording::Recorder::open(std::path::Path::new(&path), now_ms)
            .map_err(|e| RecordingError::Io(e.to_string()))?;
        Ok(Arc::new(Self { inner: Mutex::new(Some(rec)) }))
    }

    pub fn on_connected(&self, now_ms: u64) {
        self.with(|r| r.connected(now_ms));
    }

    pub fn on_disconnected(&self, now_ms: u64) {
        self.with(|r| r.disconnected(now_ms));
    }

    pub fn on_readings(&self, readings: Vec<Reading>, now_ms: u64) {
        self.with(|r| r.values(&elements(&readings), now_ms));
    }

    /// True once a write has failed; nothing more is recorded.
    pub fn failed(&self) -> bool {
        self.inner.lock().unwrap().is_none()
    }
}
