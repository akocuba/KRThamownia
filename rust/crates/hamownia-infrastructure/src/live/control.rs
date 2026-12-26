//! One session controlled by an operator, with any number of measurements.

mod state;
mod store;

pub use state::{
    CurvePoint, FailedRequest, Indication, LOAD_LIMIT, MeasurementSummary, Peak, Phase,
    SessionState, SharedState, StorageState,
};

use super::gate::{NotReady, StartGate};
use super::silence::SilenceMonitor;
use super::storage::Storage;
use super::tare::{LineFormat, RequestedTare};
use super::{PRESENCE_INTERVAL, READ_BUFFER, read_available};
use crate::arduino_protocol::encode_command;
use crate::recording::Recording;
use crate::serial::DevicePort;
use crate::session_file::{Request, SessionFileError};
use hamownia_core::{
    DisconnectReason, Drivetrain, Effect, FrameDecision, MeasurementStatus, Meters, Rejection,
};
use state::{CurveBreaks, Indicators};
use std::convert::Infallible;
use std::time::Duration;
use store::TolerantStore;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OperatorRequest {
    /// Applies to the next measurements. A different length is rejected during
    /// a measurement. The length already in force is not recorded again.
    SetArm(Meters),
    /// Like [`Self::SetArm`].
    SetDrivetrain(Drivetrain),
    Start,
    Stop,
    /// Sends one tare. The operator repeats it when the device does not confirm.
    Tare,
    /// Stops an active measurement and ends the session.
    Disconnect,
}

/// Runs a session until the operator disconnects or the connection is lost.
///
/// Unlike [`record`](super::record), it goes on after a storage failure and after
/// a restart of the device, because the operator decides what to do next. The
/// port is released before the wait for the disk. When the function returns, the
/// phase in `shared` is [`Phase::Closed`].
///
/// Without a file, `storage` explains why. Measurements are then possible, but
/// they exist only in `shared`.
///
/// `now` gives the time since the connection and must not decrease.
/// `next_request` gives the waiting requests in order and never blocks.
pub fn control<P: DevicePort>(
    mut port: P,
    storage: Result<Storage, SessionFileError>,
    shared: &SharedState,
    mut now: impl FnMut() -> Duration,
    mut next_request: impl FnMut() -> Option<OperatorRequest>,
) {
    let mut control = Control {
        recording: Recording::new(TolerantStore::new(storage)),
        gate: StartGate::default(),
        silence: SilenceMonitor::default(),
        next_presence_check: Duration::ZERO,
        last_data: None,
        indicators: Indicators::default(),
        curve_breaks: CurveBreaks::default(),
        was_ready_again: false,
        failed_request: None,
        shared,
    };
    control.publish(now(), Phase::Connected);
    let reason = control.run(&mut port, &mut now, &mut next_request);
    control.close(now(), reason);
    drop(port);
    control.finish(now(), reason);
}

struct Control<'a> {
    recording: Recording<TolerantStore>,
    gate: StartGate,
    silence: SilenceMonitor,
    next_presence_check: Duration,
    last_data: Option<Duration>,
    indicators: Indicators,
    curve_breaks: CurveBreaks,
    was_ready_again: bool,
    failed_request: Option<FailedRequest>,
    shared: &'a SharedState,
}

impl Control<'_> {
    fn run(
        &mut self,
        port: &mut impl DevicePort,
        now: &mut impl FnMut() -> Duration,
        next_request: &mut impl FnMut() -> Option<OperatorRequest>,
    ) -> DisconnectReason {
        let mut buffer = [0; READ_BUFFER];
        loop {
            while let Some(request) = next_request() {
                match request {
                    OperatorRequest::SetArm(arm) => self.set_arm(now(), arm),
                    OperatorRequest::SetDrivetrain(drivetrain) => {
                        self.set_drivetrain(now(), drivetrain);
                    }
                    OperatorRequest::Start => self.start(now()),
                    OperatorRequest::Stop => self.stop(now()),
                    OperatorRequest::Tare => self.tare(port, now),
                    OperatorRequest::Disconnect => return DisconnectReason::Requested,
                }
            }
            let Ok(count) = read_available(port, &mut buffer) else {
                return DisconnectReason::ConnectionLost;
            };
            let at = now();
            self.gate.pass_time(at);
            self.silence.check(at);
            if count > 0 {
                self.receive(at, &buffer[..count]);
            } else if self.silence.is_silent() && at >= self.next_presence_check {
                self.next_presence_check = at + PRESENCE_INTERVAL;
                if !port.is_present() {
                    return DisconnectReason::ConnectionLost;
                }
            }
            self.publish(at, Phase::Connected);
        }
    }

    fn set_arm(&mut self, at: Duration, arm: Meters) {
        // The window may repeat the length before it sees this one in the state.
        // Recording that during a measurement would look like a rejected change.
        if self.recording.session().arm() == Some(arm) {
            return;
        }
        if stored(self.recording.request(at, Request::SetArm(arm))).is_ok() {
            self.indicators.forget_calculations();
        }
    }

    /// Follows the rules of [`Self::set_arm`].
    fn set_drivetrain(&mut self, at: Duration, drivetrain: Drivetrain) {
        if self.recording.session().drivetrain() == Some(drivetrain) {
            return;
        }
        let request = Request::SetDrivetrain(drivetrain);
        if stored(self.recording.request(at, request)).is_ok() {
            self.indicators.forget_calculations();
        }
    }

    /// A Start stopped by the gate never reaches the session or the file.
    fn start(&mut self, at: Duration) {
        let decision = self
            .gate
            .check(self.recording.session(), at)
            .and_then(|()| stored(self.recording.start(at)).map_err(NotReady::Session));
        self.failed_request = decision.err().map(FailedRequest::StartRejected);
        if decision.is_ok() {
            self.was_ready_again = false;
            self.curve_breaks = CurveBreaks::default();
        }
    }

    fn stop(&mut self, at: Duration) {
        // The measurement may have just ended on its own.
        let _ = stored(self.recording.request(at, Request::Stop));
    }

    /// During a measurement the session rejects a tare, so the file shows it. A
    /// tare stopped by the gate never reaches the session.
    fn tare(&mut self, port: &mut impl DevicePort, now: &mut impl FnMut() -> Duration) {
        let at = now();
        let allowed = self.gate.check_tare(self.recording.session(), at);
        if let Err(reason) = allowed
            && !self.is_measuring()
        {
            // The second click of a double one changes nothing.
            let is_repeated = self.gate.requested_tare() == Some(RequestedTare::Awaited)
                || self.failed_request == Some(FailedRequest::TareNotSent);
            if !is_repeated {
                self.failed_request = Some(FailedRequest::TareRejected(reason));
            }
            return;
        }
        match stored(self.recording.request(at, Request::Tare)) {
            Ok(Some(Effect::Send(command))) => {
                let sent = port.write_all(encode_command(command)).is_ok();
                let at = now();
                stored(self.recording.command_sent(at, command, sent));
                self.gate.tare_requested(at, sent);
                self.failed_request = (!sent).then_some(FailedRequest::TareNotSent);
            }
            Ok(None) => {}
            Err(rejection) => {
                let reason = NotReady::Session(rejection);
                self.failed_request = Some(FailedRequest::TareRejected(reason));
            }
        }
    }

    fn is_measuring(&self) -> bool {
        let last = self.recording.session().measurements().last();
        last.is_some_and(|last| last.status() == MeasurementStatus::Active)
    }

    fn receive(&mut self, at: Duration, bytes: &[u8]) {
        let lines = stored(self.recording.receive(at, bytes));
        // Raw data alone must not hide missing frames.
        if self.recording.received_ordinary_data(&lines) {
            self.silence.receive(at);
            self.last_data = Some(at);
            self.gate.receive(at, lines.iter().map(|line| line.line));
        }
        for line in &lines {
            self.indicators.receive(at, line);
            match line.report.map(|report| report.decision) {
                Some(FrameDecision::Sampled) => self.curve_breaks.add_sample(),
                Some(FrameDecision::LoadUnavailable) => self.curve_breaks.break_line(),
                _ => {}
            }
        }
    }

    /// Stops an active measurement, unless the lost connection ends it.
    fn close(&mut self, at: Duration, reason: DisconnectReason) {
        if self.is_measuring() && reason == DisconnectReason::Requested {
            self.stop(at);
        }
        stored(self.recording.disconnect(at, reason));
        self.publish(at, Phase::Closing(reason));
    }

    fn finish(mut self, at: Duration, reason: DisconnectReason) {
        self.recording.store_mut().finish();
        self.publish(at, Phase::Closed(reason));
    }

    fn publish(&mut self, at: Duration, phase: Phase) {
        let storage = self.recording.store_mut().state(at);
        let measuring = self.is_measuring();
        let session = self.recording.session();
        let readiness = if phase == Phase::Connected {
            self.gate.check(session, at)
        } else {
            Err(NotReady::Session(Rejection::NotConnected))
        };
        if readiness.is_ok() {
            self.was_ready_again |= !measuring;
            self.silence.startup_finished();
        }
        self.shared.update(|state| {
            state.at = at;
            state.phase = phase;
            state.readiness = readiness;
            state.was_ready_again = self.was_ready_again;
            state.tare_allowed = phase == Phase::Connected
                && !measuring
                && self.gate.check_tare(session, at).is_ok();
            state.requested_tare = self.gate.requested_tare();
            state.failed_request = self.failed_request;
            state.arm = session.arm();
            state.drivetrain = session.drivetrain();
            state.last_data = self.last_data;
            state.silent = phase == Phase::Connected && self.silence.is_silent();
            state.load_missing = measuring && self.indicators.is_load_missing(at);
            state.old_firmware = self.gate.format() == Some(LineFormat::RpmG);
            self.indicators.describe(state);
            state.describe_measurements(session.measurements(), &self.curve_breaks);
            state.storage = storage;
        });
    }
}

/// The store keeps its failure to itself, so that the measurement goes on.
fn stored<T>(result: Result<T, Infallible>) -> T {
    let Ok(value) = result;
    value
}
