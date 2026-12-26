//! Receives data from a connected device: a recording to a file and a short
//! check of the device. Times count from the connection.

mod control;
mod gate;
mod probe;
mod silence;
mod storage;
mod tare;

pub use control::{
    CurvePoint, FailedRequest, Indication, LOAD_LIMIT, MeasurementSummary, OperatorRequest, Peak,
    Phase, SessionState, SharedState, StorageState, control,
};
pub use gate::{NotReady, StartGate};
pub use probe::{ProbeReport, ProbeResult, probe};
pub use storage::{BatchWriter, QUEUE_CAPACITY, Saved, Storage, StorageFailure, StorageOutcome};
pub use tare::{LineFormat, RequestedTare};

use crate::arduino_protocol::{Message, encode_command};
use crate::raw_stream::{self, RawCounts};
use crate::recording::{EntryStore, ReceivedLine, Recording};
use crate::serial::DevicePort;
use crate::session_file::Request;
use hamownia_core::{
    DeviceCommand, DisconnectReason, Drivetrain, Effect, Grams, Measurement, MeasurementStatus,
    Meters,
};
use silence::{SilenceChange, SilenceMonitor};
use std::io;
use std::time::Duration;
use tare::{TareChange, TareMonitor};

const PROGRESS_INTERVAL: Duration = Duration::from_secs(5);
const PRESENCE_INTERVAL: Duration = Duration::from_secs(1);
/// How long after the connection a measurement may wait for its Start.
pub const READINESS_LIMIT: Duration = Duration::from_secs(30);
/// More than the port can deliver between two reads.
const READ_BUFFER: usize = 4096;
/// The part of the last line kept for display.
const SHOWN_LINE: usize = 256;

#[derive(Debug, Clone, Copy, Default)]
pub struct RecordingOptions {
    /// No read starts after this time. A read that is already waiting may end
    /// slightly later, and its bytes are kept. Counts from the connection, or
    /// from the Start of a measurement.
    pub duration: Option<Duration>,
    /// Make one measurement with these settings. It starts on its own when the
    /// load is allowed, and its end is the end of the recording.
    pub measurement: Option<MeasurementSettings>,
    /// Send one tare after the one made by the sketch at startup.
    pub tare: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasurementSettings {
    pub arm: Meters,
    pub drivetrain: Drivetrain,
}

/// What the operator should see during the recording.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Progress {
        at: Duration,
        progress: Progress,
    },
    SilenceBegan {
        measuring: bool,
    },
    /// Contains the whole time without data.
    SilenceEnded(Duration),
    LoadAllowed {
        load: Grams,
        format: LineFormat,
    },
    /// The device may have restarted. The load must be removed again.
    LoadForbidden,
    MeasurementStarted,
    TareSent,
    TareNotSent,
    TareUnconfirmed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub bytes: u64,
    /// Without raw sensor data.
    pub recognized_lines: u64,
    pub invalid_lines: u64,
    pub raw: RawCounts,
    /// The beginning of the last ended line without its terminator. Raw sensor
    /// data is skipped.
    pub last_line: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingEnd {
    DurationReached,
    Requested,
    ConnectionLost,
    /// The measurement could not start within [`READINESS_LIMIT`].
    NotReady,
    /// The device restarted during the measurement.
    DeviceRestarted,
    /// The store rejected an entry, so the record has no end.
    StorageStopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TareRequest {
    NotRequested,
    /// The end of the startup tare was not seen, so nothing was sent.
    NotReached,
    SendingFailed,
    /// Written to the port, but not confirmed. RPM/G never confirms.
    Sent,
    Confirmed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordingReport {
    pub end: RecordingEnd,
    pub ended_at: Duration,
    pub progress: Progress,
    pub silences: u64,
    /// Whether the condition for loading was met at the end. During a measurement
    /// it still changes, although the operator gets no advice about the load.
    pub load_allowed: bool,
    pub tare: TareRequest,
}

/// Records until the time passes, `stop` returns true or a failure occurs.
/// The caller finishes the store afterwards.
///
/// `now` gives the time since the connection and must not decrease.
pub fn record<P: DevicePort, S: EntryStore>(
    port: &mut P,
    recording: &mut Recording<S>,
    options: RecordingOptions,
    mut now: impl FnMut() -> Duration,
    mut stop: impl FnMut() -> bool,
    mut notify: impl FnMut(Notice),
) -> RecordingReport {
    let mut live = Live {
        port,
        recording,
        progress: Progress::default(),
        line: Vec::new(),
        silence: SilenceMonitor::default(),
        silences: 0,
        next_presence_check: Duration::ZERO,
        tare_monitor: TareMonitor::default(),
        tare: if options.tare {
            TareRequest::NotReached
        } else {
            TareRequest::NotRequested
        },
    };
    let mut next_progress = PROGRESS_INTERVAL;
    let mut buffer = [0; READ_BUFFER];
    if let Some(MeasurementSettings { arm, drivetrain }) = options.measurement {
        for request in [Request::SetArm(arm), Request::SetDrivetrain(drivetrain)] {
            if live.recording.request(now(), request).is_err() {
                return live.finish(RecordingEnd::StorageStopped, now());
            }
        }
    }
    let end = loop {
        let at = now();
        if live.recording.store_mut().check().is_err() {
            break RecordingEnd::StorageStopped;
        }
        if stop() {
            break RecordingEnd::Requested;
        }
        let started_at = live.measurement().map(Measurement::started_at);
        if options.measurement.is_some() && started_at.is_none() {
            if at >= READINESS_LIMIT {
                break RecordingEnd::NotReady;
            }
        } else if (options.duration)
            .is_some_and(|duration| at >= started_at.unwrap_or_default() + duration)
        {
            break RecordingEnd::DurationReached;
        }
        if at >= next_progress {
            let progress = live.progress.clone();
            notify(Notice::Progress { at, progress });
            // A pause of the program does not cause a series of overdue messages.
            next_progress = at + PROGRESS_INTERVAL;
        }
        let followed = match live.step(&mut buffer, &mut now, &mut notify) {
            Ok(true) if options.measurement.is_some() => {
                live.follow_measurement(&mut now, &mut notify)
            }
            other => other.map(|_| ()),
        };
        if let Err(end) = followed {
            break end;
        }
    };
    live.finish(end, now())
}

/// The state of a recording between two reads.
struct Live<'a, P, S> {
    port: &'a mut P,
    recording: &'a mut Recording<S>,
    progress: Progress,
    /// The beginning of the unfinished line.
    line: Vec<u8>,
    silence: SilenceMonitor,
    silences: u64,
    next_presence_check: Duration,
    tare_monitor: TareMonitor,
    tare: TareRequest,
}

impl<P: DevicePort, S: EntryStore> Live<'_, P, S> {
    /// Handles one read and returns whether it completed a line. Raw sensor data
    /// alone does not count. An error ends the recording.
    fn step(
        &mut self,
        buffer: &mut [u8],
        now: &mut impl FnMut() -> Duration,
        notify: &mut impl FnMut(Notice),
    ) -> Result<bool, RecordingEnd> {
        let count = read_available(self.port, buffer).map_err(|_| RecordingEnd::ConnectionLost)?;
        let at = now();
        if self.silence.check(at) == Some(SilenceChange::Began) {
            self.silences += 1;
            notify(Notice::SilenceBegan {
                measuring: self.measurement().is_some(),
            });
        }
        if let Some(change) = self.tare_monitor.check(at) {
            self.notify_tare(change, notify);
        }
        if count > 0 {
            return self.receive(at, &buffer[..count], now, notify);
        }
        if self.silence.is_silent() && at >= self.next_presence_check {
            self.next_presence_check = at + PRESENCE_INTERVAL;
            if !self.port.is_present() {
                return Err(RecordingEnd::ConnectionLost);
            }
        }
        Ok(false)
    }

    /// Starts the only measurement, also after a requested tare, because sending
    /// it takes the readiness back. Otherwise ends the recording together with it.
    fn follow_measurement(
        &mut self,
        now: &mut impl FnMut() -> Duration,
        notify: &mut impl FnMut(Notice),
    ) -> Result<(), RecordingEnd> {
        match self.measurement().map(Measurement::status) {
            None if self.tare_monitor.is_ready() => {
                let decision =
                    (self.recording.start(now())).map_err(|_| RecordingEnd::StorageStopped)?;
                // After a rejection the next line gives another chance.
                if decision.is_ok() {
                    self.silence.startup_finished();
                    notify(Notice::MeasurementStarted);
                }
                Ok(())
            }
            Some(MeasurementStatus::DeviceRestarted) => Err(RecordingEnd::DeviceRestarted),
            _ => Ok(()),
        }
    }

    fn measurement(&self) -> Option<&Measurement> {
        self.recording.session().measurements().last()
    }

    fn receive(
        &mut self,
        at: Duration,
        bytes: &[u8],
        now: &mut impl FnMut() -> Duration,
        notify: &mut impl FnMut(Notice),
    ) -> Result<bool, RecordingEnd> {
        let lines = self
            .recording
            .receive(at, bytes)
            .map_err(|_| RecordingEnd::StorageStopped)?;
        self.count(bytes, &lines);
        // Raw data alone must not hide missing frames.
        if !self.recording.received_ordinary_data(&lines) {
            return Ok(false);
        }
        if let Some(SilenceChange::Ended(silence)) = self.silence.receive(at) {
            notify(Notice::SilenceEnded(silence));
        }
        // All lines came before the command, so none of them can confirm it.
        for change in (self.tare_monitor).receive(at, lines.iter().map(|line| line.line)) {
            self.notify_tare(change, notify);
        }
        let confirmation = Ok(Message::Confirmation(DeviceCommand::Tare));
        if self.tare == TareRequest::Sent
            && lines.iter().any(|line| line.line.content == confirmation)
        {
            self.tare = TareRequest::Confirmed;
        }
        if self.tare == TareRequest::NotReached && self.tare_monitor.is_finished() {
            self.send_tare(now, notify)?;
        }
        Ok(!lines.is_empty())
    }

    fn count(&mut self, bytes: &[u8], lines: &[ReceivedLine]) {
        self.progress.bytes += bytes.len() as u64;
        for line in lines {
            match line.line.content {
                Ok(Message::Raw(_)) => {}
                Ok(_) => self.progress.recognized_lines += 1,
                Err(_) => self.progress.invalid_lines += 1,
            }
        }
        self.progress.raw = self.recording.raw_counts();
        for &byte in bytes {
            if byte == b'\n' && raw_stream::is_raw(&self.line) {
                self.line.clear();
            } else if byte == b'\n' {
                if self.line.last() == Some(&b'\r') {
                    self.line.pop();
                }
                self.progress.last_line = std::mem::take(&mut self.line);
            } else if self.line.len() < SHOWN_LINE {
                self.line.push(byte);
            }
        }
    }

    /// While a requested tare has not been sent, the end of the startup tare
    /// matters to the program only. After the Start nothing is said about the
    /// load, because the measurement needs it and a restart ends the recording.
    fn notify_tare(&self, change: TareChange, notify: &mut impl FnMut(Notice)) {
        let notice = match change {
            TareChange::Unconfirmed => Notice::TareUnconfirmed,
            _ if self.tare == TareRequest::NotReached || self.measurement().is_some() => return,
            TareChange::Finished { load, format } => Notice::LoadAllowed { load, format },
            TareChange::Invalidated => Notice::LoadForbidden,
        };
        notify(notice);
    }

    fn send_tare(
        &mut self,
        now: &mut impl FnMut() -> Duration,
        notify: &mut impl FnMut(Notice),
    ) -> Result<(), RecordingEnd> {
        let decision = self
            .recording
            .request(now(), Request::Tare)
            .map_err(|_| RecordingEnd::StorageStopped)?;
        // Without Start the session never rejects a tare, but the decision is its own.
        let sent = matches!(decision, Ok(Some(Effect::Send(DeviceCommand::Tare))))
            && self
                .port
                .write_all(encode_command(DeviceCommand::Tare))
                .is_ok();
        let at = now();
        if decision.is_ok() {
            self.recording
                .command_sent(at, DeviceCommand::Tare, sent)
                .map_err(|_| RecordingEnd::StorageStopped)?;
        }
        if sent {
            self.tare = TareRequest::Sent;
            self.tare_monitor.tare_sent(at);
            if self.tare_monitor.format() == Some(LineFormat::RpmG) {
                self.silence.rpm_g_tare_sent(at);
            }
            notify(Notice::TareSent);
        } else {
            self.tare = TareRequest::SendingFailed;
            self.tare_monitor.sending_failed();
            notify(Notice::TareNotSent);
        }
        Ok(())
    }

    /// Stops an active measurement, unless the lost connection has ended it.
    fn close(&mut self, reason: DisconnectReason, at: Duration) -> Result<(), S::Error> {
        let status = self.measurement().map(Measurement::status);
        if status == Some(MeasurementStatus::Active) && reason == DisconnectReason::Requested {
            // The session never rejects a Stop of an active measurement.
            let _ = self.recording.request(at, Request::Stop)?;
        }
        self.recording.disconnect(at, reason)
    }

    fn finish(mut self, end: RecordingEnd, at: Duration) -> RecordingReport {
        let reason = match end {
            RecordingEnd::DurationReached
            | RecordingEnd::Requested
            | RecordingEnd::NotReady
            | RecordingEnd::DeviceRestarted => Some(DisconnectReason::Requested),
            RecordingEnd::ConnectionLost => Some(DisconnectReason::ConnectionLost),
            RecordingEnd::StorageStopped => None,
        };
        let stored = match reason {
            Some(reason) => self.close(reason, at),
            None => Ok(()),
        };
        let end = if stored.is_ok() {
            end
        } else {
            RecordingEnd::StorageStopped
        };
        RecordingReport {
            end,
            ended_at: at,
            progress: self.progress,
            silences: self.silences,
            load_allowed: self.tare_monitor.is_finished() && self.tare != TareRequest::NotReached,
            tare: self.tare,
        }
    }
}

/// Returns 0 when nothing arrived in the time given by the port.
fn read_available(port: &mut impl DevicePort, buffer: &mut [u8]) -> io::Result<usize> {
    match port.read(buffer) {
        // A stream without any more data, unlike a silent one.
        Ok(0) => Err(io::ErrorKind::UnexpectedEof.into()),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(0)
        }
        result => result,
    }
}
