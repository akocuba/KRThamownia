use crate::measurement::{Measurement, MeasurementStatus, Sample, StreamCounts};
use crate::readiness::Readiness;
use crate::{
    CalculatedReading, Drivetrain, EvaluatedReading, Grams, MeasurementError, Meters, Rpm,
    evaluate_reading,
};
use std::time::Duration;

/// Device counters wrap at 2^32. A forward step this large means that the
/// counter went backwards. hamownia.py uses the same limit.
pub const RESTART_STEP: u32 = 1 << 31;

/// A request that the session rules may reject.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    SetArm(Meters),
    SetDrivetrain(Drivetrain),
    Start,
    Stop,
    Tare,
    ResetRpm,
}

/// An observed fact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    FrameReceived {
        frame: DeviceFrame,
        source: ByteRange,
    },
    /// A reading in the RPM/G format, which carries no counters or load status.
    /// It is only counted and does not affect readiness or a measurement.
    LegacyReadingReceived,
    /// A line that could not be interpreted.
    InvalidLineReceived,
    /// The result of carrying out [`Effect::Send`]. Success only means that the
    /// bytes were written, not that the device completed the operation.
    /// Report it before any bytes received after the write. A confirmation
    /// applied earlier counts as unsolicited, so the session keeps waiting.
    CommandSent {
        command: DeviceCommand,
        succeeded: bool,
    },
    /// The device reported completion, possibly without a request.
    CommandConfirmed(DeviceCommand),
    Disconnected(DisconnectReason),
}

/// External work ordered by the session. Creating it performs nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Send(DeviceCommand),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceCommand {
    Tare,
    ResetRpm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectReason {
    Requested,
    ConnectionLost,
}

/// Why a [`Command`] had no effect on the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    NotConnected,
    MeasurementActive,
    NoActiveMeasurement,
    ArmNotSet,
    DrivetrainNotSet,
    /// A tare or an RPM reset has not been confirmed by the device.
    AwaitingConfirmation,
    NoFreshReading,
    ReadingTooOld,
}

/// A numbered device frame. Both counters wrap at the `u32` boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeviceFrame {
    pub rpm: Rpm,
    pub load: LoadStatus,
    pub device_ms: u32,
    pub sequence: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoadStatus {
    Fresh(Grams),
    Stale,
    Taring,
}

/// Position of one line in the bytes received since the session began,
/// including its terminator. `end` is exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

/// The session's assessment of one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameReport {
    pub decision: FrameDecision,
    /// Calculated whenever the load is fresh and the settings are known.
    pub preview: Option<CalculatedReading>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameDecision {
    Sampled,
    OutsideMeasurement,
    BelowThreshold,
    LoadUnavailable,
    CalculationFailed(MeasurementError),
    /// Identical to the previous frame.
    Repeated,
    /// Same sequence number as the previous frame with different content.
    Conflicting,
    /// A device counter went backwards.
    DeviceRestarted,
}

/// Rules for one connection, from connecting to disconnecting.
///
/// Every input carries the time since the session began. Times must not
/// decrease. Inputs with equal times are applied in call order. The session
/// never reads a clock and performs no input or output.
///
/// ```
/// use hamownia_core::{Command, DeviceCommand, Effect, Session};
/// use std::time::Duration;
/// let effect = Session::new().execute(Duration::ZERO, Command::Tare);
/// assert_eq!(effect, Ok(Some(Effect::Send(DeviceCommand::Tare))));
/// ```
#[derive(Debug, PartialEq)]
pub struct Session {
    /// Not under algorithm 1.
    needs_drivetrain: bool,
    arm: Option<Meters>,
    drivetrain: Option<Drivetrain>,
    readiness: Readiness,
    previous_frame: Option<DeviceFrame>,
    measurements: Vec<Measurement>,
    counts: StreamCounts,
    disconnected: Option<DisconnectReason>,
}

/// How a frame continues the stream of the current connection.
enum Continuity {
    New { device_step: Duration, missing: u32 },
    Repeated,
    Conflicting,
    Restarted,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    /// A session under the current rules.
    pub fn new() -> Self {
        Self {
            needs_drivetrain: true,
            arm: None,
            drivetrain: None,
            readiness: Readiness::default(),
            previous_frame: None,
            measurements: Vec::new(),
            counts: StreamCounts::default(),
            disconnected: None,
        }
    }

    /// Repeats a recording made under algorithm 1, which knew no gear ratio. Its
    /// torque is the one on the pump, and its power is too high.
    pub fn under_algorithm_1() -> Self {
        Self {
            needs_drivetrain: false,
            ..Self::new()
        }
    }

    /// Applies a request or rejects it without changing any state.
    pub fn execute(&mut self, at: Duration, command: Command) -> Result<Option<Effect>, Rejection> {
        if self.disconnected.is_some() {
            return Err(Rejection::NotConnected);
        }
        match command {
            Command::Stop => {
                self.active_measurement()
                    .ok_or(Rejection::NoActiveMeasurement)?
                    .end(at, MeasurementStatus::Stopped);
                Ok(None)
            }
            _ if self.active_measurement().is_some() => Err(Rejection::MeasurementActive),
            Command::SetArm(arm) => {
                self.arm = Some(arm);
                Ok(None)
            }
            Command::SetDrivetrain(drivetrain) => {
                self.drivetrain = Some(drivetrain);
                Ok(None)
            }
            Command::Start => {
                let arm = self.arm.ok_or(Rejection::ArmNotSet)?;
                if self.needs_drivetrain && self.drivetrain.is_none() {
                    return Err(Rejection::DrivetrainNotSet);
                }
                self.readiness.check(at)?;
                let number = self.measurements.len() + 1;
                let measurement = Measurement::start(number, arm, self.drivetrain, at);
                self.measurements.push(measurement);
                Ok(None)
            }
            Command::Tare => Ok(Some(self.request(DeviceCommand::Tare))),
            Command::ResetRpm => Ok(Some(self.request(DeviceCommand::ResetRpm))),
        }
    }

    /// Records a fact. Returns a report for a numbered frame only.
    /// Facts reported after disconnecting are ignored.
    pub fn apply(&mut self, at: Duration, event: Event) -> Option<FrameReport> {
        if self.disconnected.is_some() {
            return None;
        }
        match event {
            Event::FrameReceived { frame, source } => {
                return Some(self.receive_frame(at, frame, source));
            }
            Event::LegacyReadingReceived => {
                self.count_unnumbered_line(|counts| &mut counts.legacy_readings);
            }
            Event::InvalidLineReceived => {
                self.count_unnumbered_line(|counts| &mut counts.invalid_lines);
            }
            Event::CommandSent { command, succeeded } => {
                self.readiness.finish_sending(command, succeeded);
            }
            Event::CommandConfirmed(command) => self.readiness.confirm(command),
            Event::Disconnected(reason) => self.disconnect(at, reason),
        }
        None
    }

    /// Whether the latest device data allows a Start. It does not check the
    /// settings, the connection or an active measurement, and changes nothing.
    pub fn readiness(&self, at: Duration) -> Result<(), Rejection> {
        self.readiness.check(at)
    }

    /// The arm length for the next Start, or for the active measurement.
    pub fn arm(&self) -> Option<Meters> {
        self.arm
    }

    /// Like the arm length.
    pub fn drivetrain(&self) -> Option<Drivetrain> {
        self.drivetrain
    }

    /// All measurements in order of Start, including interrupted and empty ones.
    pub fn measurements(&self) -> &[Measurement] {
        &self.measurements
    }

    /// Counts for the whole session, including frames outside measurements.
    pub fn counts(&self) -> &StreamCounts {
        &self.counts
    }

    /// `None` while connected.
    pub fn disconnect_reason(&self) -> Option<DisconnectReason> {
        self.disconnected
    }

    fn request(&mut self, command: DeviceCommand) -> Effect {
        self.readiness.begin(command);
        Effect::Send(command)
    }

    fn disconnect(&mut self, at: Duration, reason: DisconnectReason) {
        self.disconnected = Some(reason);
        let status = match reason {
            DisconnectReason::Requested => MeasurementStatus::Stopped,
            DisconnectReason::ConnectionLost => MeasurementStatus::ConnectionLost,
        };
        if let Some(measurement) = self.active_measurement() {
            measurement.end(at, status);
        }
    }

    fn receive_frame(
        &mut self,
        at: Duration,
        frame: DeviceFrame,
        source: ByteRange,
    ) -> FrameReport {
        let continuity = self.compare_with_previous(&frame);
        self.update_readiness(at, &frame, &continuity);
        let evaluation = self.evaluate(&frame);
        let decision = match continuity {
            Continuity::Repeated => {
                self.count_reused_sequence(|counts| &mut counts.repeated);
                FrameDecision::Repeated
            }
            Continuity::Conflicting => {
                self.count_reused_sequence(|counts| &mut counts.conflicting);
                FrameDecision::Conflicting
            }
            Continuity::Restarted => {
                self.previous_frame = Some(frame);
                self.counts.frames += 1;
                if let Some(measurement) = self.active_measurement() {
                    measurement.counts.frames += 1;
                    measurement.end(at, MeasurementStatus::DeviceRestarted);
                }
                FrameDecision::DeviceRestarted
            }
            Continuity::New {
                device_step,
                missing,
            } => {
                self.previous_frame = Some(frame);
                self.counts.frames += 1;
                self.counts.missing += u64::from(missing);
                match self.active_measurement() {
                    Some(measurement) => {
                        let elapsed = measurement.accept_frame(at, device_step, missing);
                        measurement.assess(evaluation, |reading| Sample {
                            elapsed,
                            reading,
                            device_ms: frame.device_ms,
                            sequence: frame.sequence,
                            source,
                        })
                    }
                    None => FrameDecision::OutsideMeasurement,
                }
            }
        };
        FrameReport {
            decision,
            preview: evaluation.and_then(|result| result.ok().map(|e| *e.preview())),
        }
    }

    fn compare_with_previous(&self, frame: &DeviceFrame) -> Continuity {
        let Some(previous) = self.previous_frame else {
            return Continuity::New {
                device_step: Duration::ZERO,
                missing: 0,
            };
        };
        let ms_step = frame.device_ms.wrapping_sub(previous.device_ms);
        let sequence_step = frame.sequence.wrapping_sub(previous.sequence);
        if ms_step >= RESTART_STEP || sequence_step >= RESTART_STEP {
            Continuity::Restarted
        } else if sequence_step > 0 {
            Continuity::New {
                device_step: Duration::from_millis(ms_step.into()),
                missing: sequence_step - 1,
            }
        } else if *frame == previous {
            Continuity::Repeated
        } else {
            Continuity::Conflicting
        }
    }

    fn update_readiness(&mut self, at: Duration, frame: &DeviceFrame, continuity: &Continuity) {
        match (frame.load, continuity) {
            (LoadStatus::Stale | LoadStatus::Taring, _) | (_, Continuity::Restarted) => {
                self.readiness.revoke();
            }
            (LoadStatus::Fresh(_), Continuity::New { .. }) => self.readiness.accept_reading(at),
            (LoadStatus::Fresh(_), Continuity::Repeated | Continuity::Conflicting) => {}
        }
    }

    /// `None` without a fresh load or a known setting.
    fn evaluate(&self, frame: &DeviceFrame) -> Option<Result<EvaluatedReading, MeasurementError>> {
        let (LoadStatus::Fresh(load), Some(arm)) = (frame.load, self.arm) else {
            return None;
        };
        let ratio = self.drivetrain.map(Drivetrain::ratio);
        // Never a power that is silently too high.
        if self.needs_drivetrain && ratio.is_none() {
            return None;
        }
        Some(evaluate_reading(frame.rpm, load, arm, ratio))
    }

    /// A reused number belongs to the active measurement only if the frame that
    /// first carried it does. Otherwise it stays in the session counts alone.
    fn count_reused_sequence(&mut self, counter: fn(&mut StreamCounts) -> &mut u64) {
        self.counts.frames += 1;
        *counter(&mut self.counts) += 1;
        if let Some(measurement) = self.active_measurement().filter(|m| m.has_clock()) {
            measurement.counts.frames += 1;
            *counter(&mut measurement.counts) += 1;
        }
    }

    fn count_unnumbered_line(&mut self, counter: fn(&mut StreamCounts) -> &mut u64) {
        *counter(&mut self.counts) += 1;
        if let Some(measurement) = self.active_measurement() {
            *counter(&mut measurement.counts) += 1;
        }
    }

    fn active_measurement(&mut self) -> Option<&mut Measurement> {
        self.measurements
            .last_mut()
            .filter(|measurement| measurement.status() == MeasurementStatus::Active)
    }
}
