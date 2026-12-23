use super::super::gate::NotReady;
use super::super::storage::StorageFailure;
use crate::arduino_protocol::Message;
use crate::recording::ReceivedLine;
use hamownia_core::{
    DisconnectReason, FrameDecision, Measurement, MeasurementStatus, Meters, Sample,
};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// An older reading is not shown as the current one. The session applies the
/// same limit to a Start.
const MAX_SHOWN_AGE: Duration = Duration::from_secs(1);

/// Passes the state of a session to the thread that draws it.
#[derive(Debug, Default)]
pub struct SharedState(Mutex<SessionState>);

/// Everything that an operator sees about one session.
#[derive(Debug, Clone)]
pub struct SessionState {
    /// Time of this state since the connection.
    pub at: Duration,
    pub phase: Phase,
    /// Whether a Start would be accepted. The arm length is not checked here.
    pub readiness: Result<(), NotReady>,
    /// Why the last Start was rejected. Cleared by the next accepted one.
    pub rejected_start: Option<NotReady>,
    pub arm: Option<Meters>,
    pub rpm: Indication,
    /// In N·m.
    pub torque: Indication,
    /// In metric horsepower.
    pub power: Indication,
    /// In order of Start. The last one may be active.
    pub measurements: Vec<MeasurementSummary>,
    /// Samples of the last measurement, in order.
    pub curve: Vec<CurvePoint>,
    pub storage: StorageState,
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
    pub rpm: f64,
    pub torque: f64,
    pub power: f64,
}

/// "Saved" always means a committed transaction, never data in the queue.
#[derive(Debug, Clone, Default)]
pub struct StorageState {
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
            rejected_start: None,
            arm: None,
            rpm: Indication::default(),
            torque: Indication::default(),
            power: Indication::default(),
            measurements: Vec::new(),
            curve: Vec::new(),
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

    pub(super) fn describe_measurements(&mut self, measurements: &[Measurement]) {
        if measurements.len() != self.measurements.len() {
            self.curve.clear();
        }
        self.measurements = measurements.iter().map(MeasurementSummary::new).collect();
        let samples = measurements.last().map_or(&[][..], Measurement::samples);
        let new = &samples[self.curve.len()..];
        self.curve.extend(new.iter().map(CurvePoint::new));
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
            rpm: sample.reading.rpm.value(),
            torque: calculation.torque.newton_meters(),
            power: calculation.power.metric_horsepower(),
        }
    }
}

/// The last values from the device, independent of measurements.
#[derive(Debug, Default)]
pub struct Indicators {
    rpm: Reading,
    torque: Reading,
    power: Reading,
}

#[derive(Debug, Default)]
struct Reading {
    last: Option<(Duration, f64)>,
    /// A later frame came without this value.
    withdrawn: bool,
}

impl Indicators {
    pub fn receive(&mut self, at: Duration, line: &ReceivedLine) {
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
        if let Some(reading) = report.preview {
            let calculation = reading.calculation;
            self.torque.set(at, calculation.torque.newton_meters());
            self.power.set(at, calculation.power.metric_horsepower());
        } else {
            self.torque.withdrawn = true;
            self.power.withdrawn = true;
        }
    }

    /// Values calculated with the previous arm length must not be shown any more.
    pub fn forget_load(&mut self) {
        self.torque = Reading::default();
        self.power = Reading::default();
    }

    pub fn describe(&self, state: &mut SessionState) {
        let connected = state.phase == Phase::Connected;
        for (indication, reading) in [
            (&mut state.rpm, &self.rpm),
            (&mut state.torque, &self.torque),
            (&mut state.power, &self.power),
        ] {
            let current = |(received, _): &(Duration, f64)| {
                connected && !reading.withdrawn && state.at - *received < MAX_SHOWN_AGE
            };
            *indication = Indication {
                now: reading.last.filter(current).map(|(_, value)| value),
                last: reading.last.map(|(_, value)| value),
            };
        }
    }
}

impl Reading {
    fn set(&mut self, at: Duration, value: f64) {
        self.last = Some((at, value));
        self.withdrawn = false;
    }
}
