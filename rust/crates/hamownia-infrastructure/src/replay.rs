//! Repeats a recorded session with the rules of its algorithm, without a device.

use crate::arduino_protocol::{DecodedLine, FrameDecoder};
use crate::raw_stream::{RawCounts, RawMonitor};
use crate::session_file::{
    Entry, MeasurementResult, Record, RecordedSession, Request, StartSettings,
};
use hamownia_core::{
    ALGORITHM_VERSION, ByteRange, DeviceCommand, Drivetrain, Effect, Event, FrameReport,
    Measurement, Meters, Rejection, Rpm, Session,
};
use std::collections::VecDeque;
use std::time::Duration;

/// Results of the rules and their differences from the record. The rules are those
/// of the recorded algorithm, or the current ones when it is newer.
///
/// Entries are applied one by one, so the caller may pause between them. The
/// results depend only on recorded times. Device work ordered by the session is
/// compared with the record and never carried out.
#[derive(Debug, PartialEq)]
pub struct Replay {
    algorithm: u32,
    session: Session,
    decoder: FrameDecoder,
    raw: RawMonitor,
    lines: Vec<ReplayedLine>,
    mismatches: Vec<Mismatch>,
    applied: u64,
    unsent: VecDeque<(u64, DeviceCommand)>,
    /// Numbers of the entries that started the measurements, in the same order.
    starts: Vec<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReplayedLine {
    /// Number of the entry that delivered the end of the line.
    pub entry: u64,
    pub at: Duration,
    pub line: DecodedLine,
    /// Present for numbered frames only.
    pub report: Option<FrameReport>,
}

/// A recorded fact that the current rules do not reproduce. The results always
/// follow the current rules. `entry` is the number of the recorded input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mismatch {
    AlgorithmVersion {
        recorded: u32,
        current: u32,
    },
    /// `None` means that the request was accepted.
    Decision {
        entry: u64,
        recorded: Option<Rejection>,
        replayed: Option<Rejection>,
    },
    StartArm {
        entry: u64,
        recorded: Option<Meters>,
        replayed: Option<Meters>,
    },
    StartDrivetrain {
        entry: u64,
        recorded: Option<Drivetrain>,
        replayed: Option<Drivetrain>,
    },
    StartThreshold {
        entry: u64,
        recorded: Rpm,
        current: Rpm,
    },
    /// The record reports a send that the session did not order at that point.
    UnexpectedSend {
        entry: u64,
        command: DeviceCommand,
    },
    /// A closed record has no send result for the command ordered by this entry.
    MissingSendResult {
        entry: u64,
        command: DeviceCommand,
    },
}

/// Replays a whole record without pauses.
pub fn replay_session(recorded: &RecordedSession) -> Replay {
    let mut replay = Replay::new(recorded.info.algorithm_version);
    for entry in &recorded.entries {
        replay.apply(entry);
    }
    replay
}

impl Replay {
    pub fn new(recorded_algorithm: u32) -> Self {
        let (algorithm, session) = match recorded_algorithm {
            1 => (1, Session::under_algorithm_1()),
            _ => (ALGORITHM_VERSION, Session::new()),
        };
        let mismatch = (algorithm != recorded_algorithm).then_some(Mismatch::AlgorithmVersion {
            recorded: recorded_algorithm,
            current: algorithm,
        });
        Self {
            algorithm,
            session,
            decoder: FrameDecoder::default(),
            raw: RawMonitor::default(),
            lines: Vec::new(),
            mismatches: mismatch.into_iter().collect(),
            applied: 0,
            unsent: VecDeque::new(),
            starts: Vec::new(),
        }
    }

    /// The version of the rules that gave the results.
    pub fn algorithm(&self) -> u32 {
        self.algorithm
    }

    /// Applies the next entry of the record.
    pub fn apply(&mut self, entry: &Entry) {
        self.applied += 1;
        let at = entry.at;
        match &entry.record {
            Record::Connected => {}
            Record::BytesReceived(bytes) => self.receive(at, bytes),
            Record::Requested { request, rejection } => self.request(at, request, *rejection),
            Record::CommandSent { command, succeeded } => {
                self.match_send(*command);
                let (command, succeeded) = (*command, *succeeded);
                self.session
                    .apply(at, Event::CommandSent { command, succeeded });
            }
            Record::Disconnected(reason) => {
                self.session.apply(at, Event::Disconnected(*reason));
                let missing = self.unsent.drain(..);
                self.mismatches.extend(
                    missing.map(|(entry, command)| Mismatch::MissingSendResult { entry, command }),
                );
            }
        }
    }

    /// The session after the last applied entry. If its disconnect reason is
    /// `None`, the record was not closed. A measurement that is still active then
    /// was interrupted at an unknown time and for an unknown reason.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Every line in stream order, including invalid ones.
    pub fn lines(&self) -> &[ReplayedLine] {
        &self.lines
    }

    pub fn raw_counts(&self) -> RawCounts {
        self.raw.counts()
    }

    /// Number of the entry that delivered the end of the line with these bytes.
    pub fn entry_of(&self, source: ByteRange) -> Option<u64> {
        let found = self
            .lines
            .binary_search_by_key(&source.start, |line| line.line.source.start);
        found.ok().map(|index| self.lines[index].entry)
    }

    pub fn mismatches(&self) -> &[Mismatch] {
        &self.mismatches
    }

    /// The replayed measurements in a form comparable with the recorded results.
    pub fn results(&self) -> impl Iterator<Item = (&Measurement, MeasurementResult)> {
        (self.session.measurements().iter().zip(&self.starts))
            .map(|(measurement, start)| (measurement, MeasurementResult::new(*start, measurement)))
    }

    /// Recorded results of measurements that the current rules do not start.
    pub fn unmatched_results<'r>(
        &self,
        recorded: &'r RecordedSession,
    ) -> impl Iterator<Item = &'r MeasurementResult> {
        (recorded.results.iter()).filter(|result| !self.starts.contains(&result.start_event))
    }

    /// Bytes received after the last complete line.
    pub fn unfinished_line(&self) -> Option<ByteRange> {
        self.decoder.unfinished_line()
    }

    fn receive(&mut self, at: Duration, bytes: &[u8]) {
        for line in self.decoder.feed(bytes) {
            self.raw.receive(at, &line);
            let report = (line.event()).and_then(|event| self.session.apply(at, event));
            self.lines.push(ReplayedLine {
                entry: self.applied,
                at,
                line,
                report,
            });
        }
    }

    fn request(&mut self, at: Duration, request: &Request, recorded: Option<Rejection>) {
        let entry = self.applied;
        if let Request::Start(settings) = request {
            self.compare_settings(settings);
        }
        let outcome = self.session.execute(at, request.command());
        if let Ok(Some(Effect::Send(command))) = outcome {
            self.unsent.push_back((entry, command));
        }
        if matches!(request, Request::Start(_)) && outcome.is_ok() {
            self.starts.push(entry);
        }
        let replayed = outcome.err();
        if replayed != recorded {
            self.mismatches.push(Mismatch::Decision {
                entry,
                recorded,
                replayed,
            });
        }
    }

    fn compare_settings(&mut self, recorded: &StartSettings) {
        let entry = self.applied;
        let current = StartSettings::current(&self.session);
        if recorded.arm != current.arm {
            self.mismatches.push(Mismatch::StartArm {
                entry,
                recorded: recorded.arm,
                replayed: current.arm,
            });
        }
        if recorded.drivetrain != current.drivetrain {
            self.mismatches.push(Mismatch::StartDrivetrain {
                entry,
                recorded: recorded.drivetrain,
                replayed: current.drivetrain,
            });
        }
        if recorded.min_sample_rpm != current.min_sample_rpm {
            self.mismatches.push(Mismatch::StartThreshold {
                entry,
                recorded: recorded.min_sample_rpm,
                current: current.min_sample_rpm,
            });
        }
    }

    fn match_send(&mut self, command: DeviceCommand) {
        let entry = self.applied;
        if self
            .unsent
            .front()
            .is_some_and(|(_, next)| *next == command)
        {
            self.unsent.pop_front();
        } else {
            self.mismatches
                .push(Mismatch::UnexpectedSend { entry, command });
        }
    }
}
