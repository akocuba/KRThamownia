use super::super::gate::NotReady;
use super::super::storage::StorageFailure;
use super::super::tare::RequestedTare;
use crate::arduino_protocol::Message;
use crate::recording::ReceivedLine;
use hamownia_core::{
    DeviceCommand, DisconnectReason, Drivetrain, FrameDecision, Grams, LoadStatus, MAX_READING_AGE,
    Measurement, MeasurementStatus, Meters, Sample,
};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// A line through a longer break would pretend that something was measured there.
const MIN_CURVE_BREAK: Duration = Duration::from_secs(1);

/// The highest load of the load cell agreed with the operators, in kilograms.
/// Nothing stops at it.
pub const LOAD_LIMIT: f64 = 9.0;
const WARNING_START: f64 = 7.0;
/// Below the start, so that a trembling load does not make the warning blink.
const WARNING_END: f64 = 6.5;

/// Passes the state of a session to the thread that draws it.
#[derive(Debug, Default)]
pub struct SharedState(Mutex<SessionState>);

/// Everything that an operator sees about one session.
#[derive(Debug, Clone)]
pub struct SessionState {
    /// Time of this state since the connection.
    pub at: Duration,
    pub phase: Phase,
    /// Whether a Start would be accepted. The arm length and the gear are not
    /// checked here.
    pub readiness: Result<(), NotReady>,
    /// Whether a Start has been possible since the last measurement ended. Later
    /// that end no longer explains why there is no readiness.
    pub was_ready_again: bool,
    /// Whether a tare would be sent now.
    pub tare_allowed: bool,
    pub requested_tare: Option<RequestedTare>,
    /// The last Start or tare, if it failed.
    pub failed_request: Option<FailedRequest>,
    pub arm: Option<Meters>,
    pub drivetrain: Option<Drivetrain>,
    /// When any bytes other than raw sensor data came last. `None` before the
    /// first ones.
    pub last_data: Option<Duration>,
    /// Whether the device has been silent for too long. After the connection it
    /// gets more time for its restart.
    pub silent: bool,
    /// Whether an active measurement has had no fresh load for so long that it
    /// could not even start.
    pub load_missing: bool,
    /// The last reading came in the RPM/G format, which never allows a Start.
    pub old_firmware: bool,
    pub rpm: Indication,
    /// On the engine shaft, in N·m.
    pub torque: Indication,
    /// In metric horsepower.
    pub power: Indication,
    /// Since the last tare, with the sign from the device. In kilograms, rounded
    /// to one decimal, so that no text or color can disagree with another.
    pub load: Indication,
    /// The size of the last load, while it is near [`LOAD_LIMIT`] or above. One
    /// frame without a fresh load does not remove it, unlike `load.now`.
    pub load_warning: Option<f64>,
    /// In order of Start. The last one may be active.
    pub measurements: Vec<MeasurementSummary>,
    /// Samples of the last measurement, in order.
    pub curve: Vec<CurvePoint>,
    /// Whole curves of the measurements before the last one, in the same order.
    /// They never change, so all copies of the state share them.
    pub earlier_curves: Vec<Arc<[CurvePoint]>>,
    pub storage: StorageState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailedRequest {
    StartRejected(NotReady),
    TareRejected(NotReady),
    /// The port did not take it.
    TareNotSent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Connected,
    /// The port is released or about to be, and the last data are being saved.
    Closing(DisconnectReason),
    Closed(DisconnectReason),
}

/// One quantity read from the device.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Indication {
    /// `None` when the last value is too old or the load is not known now.
    pub now: Option<f64>,
    pub last: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasurementSummary {
    /// Counted from 1 in every session.
    pub number: usize,
    pub arm: Meters,
    /// Always known in a live session.
    pub drivetrain: Option<Drivetrain>,
    pub status: MeasurementStatus,
    pub samples: usize,
    /// `None` without samples. In N·m.
    pub max_torque: Option<Peak>,
    /// `None` without samples. In metric horsepower.
    pub max_power: Option<Peak>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Peak {
    pub value: f64,
    pub rpm: f64,
}

/// Units: RPM, N·m, metric horsepower.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePoint {
    /// Since Start.
    pub elapsed: Duration,
    pub rpm: f64,
    pub torque: f64,
    pub power: f64,
    /// Whether no line leads here from the previous point.
    pub starts_line: bool,
}

/// "Saved" always means a committed transaction, never data in the queue.
#[derive(Debug, Clone, Default)]
pub struct StorageState {
    /// Without a file nothing is stored from the beginning.
    pub has_file: bool,
    /// Time of the last saved entry since the connection.
    pub saved_until: Duration,
    /// Results are saved in order, so these are the first ones.
    pub saved_measurements: u64,
    /// Age of the oldest entry that is not saved yet.
    pub waiting: Option<Duration>,
    /// Once set, it stays set and nothing more is stored in this session.
    pub failed: bool,
    /// May become known later than the failure.
    pub cause: Option<Arc<StorageFailure>>,
    /// Whether the end of the session is saved.
    pub closed: bool,
}

impl SharedState {
    /// Copies the state, but only those points of the curve that `state` does not
    /// have yet. Use the same `state` for one session only.
    pub fn read(&self, state: &mut SessionState) {
        let shared = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut curve = std::mem::take(&mut state.curve);
        if state.measurements.len() != shared.measurements.len() {
            curve.clear();
        }
        curve.extend_from_slice(&shared.curve[curve.len()..]);
        *state = SessionState {
            curve,
            earlier_curves: shared.earlier_curves.clone(),
            measurements: shared.measurements.clone(),
            storage: shared.storage.clone(),
            ..*shared
        };
    }

    pub(super) fn update(&self, change: impl FnOnce(&mut SessionState)) {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

impl Default for SessionState {
    /// A session that has just been connected.
    fn default() -> Self {
        Self {
            at: Duration::ZERO,
            phase: Phase::Connected,
            readiness: Err(NotReady::Taring),
            was_ready_again: false,
            tare_allowed: false,
            requested_tare: None,
            failed_request: None,
            arm: None,
            drivetrain: None,
            last_data: None,
            silent: false,
            load_missing: false,
            old_firmware: false,
            rpm: Indication::default(),
            torque: Indication::default(),
            power: Indication::default(),
            load: Indication::default(),
            load_warning: None,
            measurements: Vec::new(),
            curve: Vec::new(),
            earlier_curves: Vec::new(),
            storage: StorageState::default(),
        }
    }
}

impl SessionState {
    pub fn active_measurement(&self) -> Option<&MeasurementSummary> {
        (self.measurements.last()).filter(|last| last.status == MeasurementStatus::Active)
    }

    pub fn is_saved(&self, measurement: &MeasurementSummary) -> bool {
        measurement.number as u64 <= self.storage.saved_measurements
    }

    /// Ended measurements with samples that exist only on the screen.
    pub fn unsaved_measurements(&self) -> impl Iterator<Item = &MeasurementSummary> {
        self.measurements.iter().filter(|measurement| {
            measurement.status != MeasurementStatus::Active
                && measurement.samples > 0
                && !self.is_saved(measurement)
        })
    }

    pub(super) fn describe_measurements(
        &mut self,
        measurements: &[Measurement],
        breaks: &CurveBreaks,
    ) {
        // The curve is already whole here, because samples come only with received
        // bytes and the state is published after them. Two measurements may start
        // between two calls, and then the first of them has no samples.
        while self.earlier_curves.len() + 1 < measurements.len() {
            self.earlier_curves
                .push(std::mem::take(&mut self.curve).into());
        }
        self.measurements = measurements.iter().map(MeasurementSummary::new).collect();
        let samples = measurements.last().map_or(&[][..], Measurement::samples);
        for index in self.curve.len()..samples.len() {
            let previous = index.checked_sub(1).map(|previous| &samples[previous]);
            let late = previous.is_none_or(|previous| {
                samples[index].elapsed.saturating_sub(previous.elapsed) >= MIN_CURVE_BREAK
            });
            self.curve.push(CurvePoint {
                starts_line: late || breaks.are_before(index),
                ..CurvePoint::new(&samples[index])
            });
        }
    }
}

impl MeasurementSummary {
    fn new(measurement: &Measurement) -> Self {
        let peak = |sample: Option<&Sample>, value: fn(&CurvePoint) -> f64| {
            let point = CurvePoint::new(sample?);
            Some(Peak {
                value: value(&point),
                rpm: point.rpm,
            })
        };
        Self {
            number: measurement.number(),
            arm: measurement.arm(),
            drivetrain: measurement.drivetrain(),
            status: measurement.status(),
            samples: measurement.samples().len(),
            max_torque: peak(measurement.max_torque(), |point| point.torque),
            max_power: peak(measurement.max_power(), |point| point.power),
        }
    }
}

impl CurvePoint {
    fn new(sample: &Sample) -> Self {
        let calculation = sample.reading.calculation;
        Self {
            elapsed: sample.elapsed,
            rpm: sample.reading.rpm.value(),
            torque: calculation.torque.newton_meters(),
            power: calculation.power.metric_horsepower(),
            starts_line: false,
        }
    }
}

/// Places in one measurement where a frame came without a fresh load.
#[derive(Debug, Default)]
pub struct CurveBreaks {
    samples: usize,
    /// Indexes of the samples after the breaks, in order.
    before: Vec<usize>,
}

impl CurveBreaks {
    pub fn add_sample(&mut self) {
        self.samples += 1;
    }

    pub fn break_line(&mut self) {
        if self.before.last() != Some(&self.samples) {
            self.before.push(self.samples);
        }
    }

    fn are_before(&self, sample: usize) -> bool {
        self.before.binary_search(&sample).is_ok()
    }
}

/// The last values from the device, independent of measurements.
#[derive(Debug, Default)]
pub struct Indicators {
    rpm: Reading,
    torque: Reading,
    power: Reading,
    load: Reading,
    near_limit: bool,
    /// When a fresh load came last.
    load_at: Option<Duration>,
}

#[derive(Debug, Default)]
struct Reading {
    last: Option<(Duration, f64)>,
    /// A later frame came without this value.
    withdrawn: bool,
}

impl Indicators {
    pub fn receive(&mut self, at: Duration, line: &ReceivedLine) {
        // The old firmware repeats the last load when the load cell is silent, so
        // only the speed can be trusted.
        if let Ok(Message::LegacyReading { rpm, .. }) = line.line.content {
            self.rpm.set(at, rpm.value());
            self.torque.withdrawn = true;
            self.power.withdrawn = true;
            self.withdraw_uncertain_load();
            return;
        }
        // The previous values were calculated with another zero.
        if line.line.content == Ok(Message::Confirmation(DeviceCommand::Tare)) {
            self.forget_calculations();
            self.load = Reading::default();
            self.near_limit = false;
        }
        let (Ok(Message::Frame(frame)), Some(report)) = (line.line.content, line.report) else {
            return;
        };
        // A reused number says nothing new about the device.
        if matches!(
            report.decision,
            FrameDecision::Repeated | FrameDecision::Conflicting
        ) {
            return;
        }
        self.rpm.set(at, frame.rpm.value());
        // The preview needs also the settings, which may come later.
        match frame.load {
            LoadStatus::Fresh(load) => {
                self.load_at = Some(at);
                self.set_load(at, load);
            }
            LoadStatus::Stale => self.load.withdrawn = true,
            LoadStatus::Taring => self.withdraw_uncertain_load(),
        }
        if let Some(reading) = report.preview {
            let calculation = reading.calculation;
            self.torque.set(at, calculation.torque.newton_meters());
            self.power.set(at, calculation.power.metric_horsepower());
        } else {
            self.torque.withdrawn = true;
            self.power.withdrawn = true;
        }
    }

    fn set_load(&mut self, at: Duration, load: Grams) {
        // Adding zero turns -0 into 0.
        let kilograms = (load.value() / 100.0).round() / 10.0 + 0.0;
        self.load.set(at, kilograms);
        let threshold = if self.near_limit {
            WARNING_END
        } else {
            WARNING_START
        };
        self.near_limit = kilograms.abs() >= threshold;
    }

    /// The zero changes or nobody knows whether the load cell works, so the last
    /// load is no reason for a warning.
    fn withdraw_uncertain_load(&mut self) {
        self.load.withdrawn = true;
        self.near_limit = false;
    }

    /// Values calculated with the previous settings or zero must not be shown
    /// any more. The load itself does not depend on the settings.
    pub fn forget_calculations(&mut self) {
        self.torque = Reading::default();
        self.power = Reading::default();
    }

    pub fn is_load_missing(&self, at: Duration) -> bool {
        (self.load_at).is_none_or(|load_at| at - load_at >= MAX_READING_AGE)
    }

    pub fn describe(&self, state: &mut SessionState) {
        let connected = state.phase == Phase::Connected;
        for (indication, reading) in [
            (&mut state.rpm, &self.rpm),
            (&mut state.torque, &self.torque),
            (&mut state.power, &self.power),
            (&mut state.load, &self.load),
        ] {
            let current = |(received, _): &(Duration, f64)| {
                connected && !reading.withdrawn && state.at - *received < MAX_READING_AGE
            };
            *indication = Indication {
                now: reading.last.filter(current).map(|(_, value)| value),
                last: reading.last.map(|(_, value)| value),
            };
        }
        let warns = connected && self.near_limit && !self.is_load_missing(state.at);
        state.load_warning = state.load.last.filter(|_| warns).map(f64::abs);
    }
}

impl Reading {
    fn set(&mut self, at: Duration, value: f64) {
        self.last = Some((at, value));
        self.withdrawn = false;
    }
}
