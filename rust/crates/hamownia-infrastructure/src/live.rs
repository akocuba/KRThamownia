//! Receives data from a connected device: a recording to a file and a short
//! check of the device. Times count from the connection.

mod probe;
mod silence;
mod storage;
mod tare;

pub use probe::{LineEnding, ProbeReport, ProbeResult, probe};
pub use storage::{BatchWriter, QUEUE_CAPACITY, Saved, Storage, StorageFailure, StorageOutcome};
pub use tare::LineFormat;

use crate::arduino_protocol::{Message, encode_command};
use crate::recording::{EntryStore, Recording};
use crate::serial::DevicePort;
use crate::session_file::Request;
use hamownia_core::{DeviceCommand, DisconnectReason, Effect, Grams};
use silence::{SilenceChange, SilenceMonitor};
use std::io;
use std::time::Duration;
use tare::{TareChange, TareMonitor};

const PROGRESS_INTERVAL: Duration = Duration::from_secs(5);
const PRESENCE_INTERVAL: Duration = Duration::from_secs(1);
/// More than the port can deliver between two reads.
const READ_BUFFER: usize = 4096;
/// The part of the last line kept for display.
const SHOWN_LINE: usize = 256;

#[derive(Debug, Clone, Copy, Default)]
pub struct RecordingOptions {
    /// No read starts after this time. A read that is already waiting may end
    /// slightly later, and its bytes are kept.
    pub duration: Option<Duration>,
    /// Send one tare after the one made by the sketch at startup.
    pub tare: bool,
}

/// What the operator should see during the recording.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Progress {
        at: Duration,
        progress: Progress,
    },
    SilenceBegan,
    /// Contains the whole time without data.
    SilenceEnded(Duration),
    LoadAllowed {
        load: Grams,
        format: LineFormat,
    },
    /// The device may have restarted. The load must be removed again.
    LoadForbidden,
    TareSent,
    TareNotSent,
    TareUnconfirmed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub bytes: u64,
    pub recognized_lines: u64,
    pub invalid_lines: u64,
    /// The beginning of the last ended line without its terminator.
    pub last_line: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingEnd {
    DurationReached,
    Requested,
    ConnectionLost,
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
    /// Whether the last advice to the operator was that the load is allowed.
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
    let end = loop {
        let at = now();
        if live.recording.store_mut().check().is_err() {
            break RecordingEnd::StorageStopped;
        }
        if stop() {
            break RecordingEnd::Requested;
        }
        if options.duration.is_some_and(|duration| at >= duration) {
            break RecordingEnd::DurationReached;
        }
        if at >= next_progress {
            let progress = live.progress.clone();
            notify(Notice::Progress { at, progress });
            // A pause of the program does not cause a series of overdue messages.
            next_progress = at + PROGRESS_INTERVAL;
        }
        if let Err(end) = live.step(&mut buffer, &mut now, &mut notify) {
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
    /// Handles one read. An error ends the recording.
    fn step(
        &mut self,
        buffer: &mut [u8],
        now: &mut impl FnMut() -> Duration,
        notify: &mut impl FnMut(Notice),
    ) -> Result<(), RecordingEnd> {
        let count = read_available(self.port, buffer).map_err(|_| RecordingEnd::ConnectionLost)?;
        let at = now();
        if self.silence.check(at) == Some(SilenceChange::Began) {
            self.silences += 1;
            notify(Notice::SilenceBegan);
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
        Ok(())
    }

    fn receive(
        &mut self,
        at: Duration,
        bytes: &[u8],
        now: &mut impl FnMut() -> Duration,
        notify: &mut impl FnMut(Notice),
    ) -> Result<(), RecordingEnd> {
        let lines = self
            .recording
            .receive(at, bytes)
            .map_err(|_| RecordingEnd::StorageStopped)?;
        self.count(bytes, lines.iter().map(|line| &line.line.content));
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
        Ok(())
    }

    fn count<'l, E: 'l>(
        &mut self,
        bytes: &[u8],
        lines: impl Iterator<Item = &'l Result<Message, E>>,
    ) {
        self.progress.bytes += bytes.len() as u64;
        for line in lines {
            match line {
                Ok(_) => self.progress.recognized_lines += 1,
                Err(_) => self.progress.invalid_lines += 1,
            }
        }
        for &byte in bytes {
            if byte == b'\n' {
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
    /// matters to the program only.
    fn notify_tare(&self, change: TareChange, notify: &mut impl FnMut(Notice)) {
        let notice = match change {
            TareChange::Unconfirmed => Notice::TareUnconfirmed,
            _ if self.tare == TareRequest::NotReached => return,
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

    fn finish(self, end: RecordingEnd, at: Duration) -> RecordingReport {
        let reason = match end {
            RecordingEnd::DurationReached | RecordingEnd::Requested => {
                Some(DisconnectReason::Requested)
            }
            RecordingEnd::ConnectionLost => Some(DisconnectReason::ConnectionLost),
            RecordingEnd::StorageStopped => None,
        };
        let end = match reason.map(|reason| self.recording.disconnect(at, reason)) {
            Some(Err(_)) => RecordingEnd::StorageStopped,
            _ => end,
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
