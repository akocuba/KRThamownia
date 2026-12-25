//! Recordings and device checks with a simulated port and clock.
#![cfg(test)]

mod common;

use common::TestDirectory;
use hamownia_core::{DisconnectReason, Drivetrain, GearRatio, Grams, MeasurementStatus, Meters};
use hamownia_infrastructure::live::{
    BatchWriter, LineFormat, MeasurementSettings, Notice, ProbeResult, RecordingEnd,
    RecordingOptions, RecordingReport, Storage, StorageFailure, TareRequest, probe, record,
};
use hamownia_infrastructure::recording::{MemoryStore, Recording};
use hamownia_infrastructure::replay::replay_session;
use hamownia_infrastructure::serial::DevicePort;
use hamownia_infrastructure::session_file::{
    ApplicationInfo, Entry, MeasurementResult, Record, Request, SessionFileError, SessionInfo,
    SessionWriter, read_session,
};
use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime};

/// Only ends a test that hangs. No rule depends on it.
const HANG_GUARD: Duration = Duration::from_secs(120);

const RPM_G: &[u8] = b"RPM:0.0;G:0.3\r\n";

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn frame(sequence: u32, state: &str) -> Vec<u8> {
    let device_ms = 200 * sequence;
    format!("RPM:0.0;G:0.3;MS:{device_ms};SEQ:{sequence};STATE:{state}\r\n").into_bytes()
}

/// Delivers chunks at given times. The clock moves only during reads.
struct TestPort<'a> {
    clock: &'a Cell<Duration>,
    chunks: VecDeque<(Duration, Vec<u8>)>,
    /// Chunks after a tare, counted from it.
    answer: Vec<(Duration, Vec<u8>)>,
    /// How long a read waits when nothing arrives.
    timeout: Duration,
    /// The time from which reads fail, if they ever do.
    fails_at: Option<Duration>,
    /// The time from which the system does not list the port.
    vanishes_at: Option<Duration>,
    rejects_writes: bool,
    written: Vec<(Duration, u8)>,
}

impl<'a> TestPort<'a> {
    fn new(clock: &'a Cell<Duration>) -> Self {
        Self {
            clock,
            chunks: VecDeque::new(),
            answer: Vec::new(),
            timeout: ms(20),
            fails_at: None,
            vanishes_at: None,
            rejects_writes: false,
            written: Vec::new(),
        }
    }

    fn chunk(mut self, at_ms: u64, bytes: impl AsRef<[u8]>) -> Self {
        self.chunks.push_back((ms(at_ms), bytes.as_ref().to_vec()));
        self
    }

    /// The same chunk every 200 ms, both ends included.
    fn every_200_ms(mut self, from_ms: u64, to_ms: u64, bytes: &[u8]) -> Self {
        for at in (from_ms..=to_ms).step_by(200) {
            self = self.chunk(at, bytes);
        }
        self
    }
}

impl Read for TestPort<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let end = self.clock.get() + self.timeout;
        let next = self.chunks.front().map(|(at, _)| *at);
        if let Some(at) = self.fails_at
            && at <= end
            && next.is_none_or(|next| next > at)
        {
            self.clock.set(at.max(self.clock.get()));
            return Err(io::Error::other("unplugged"));
        }
        if next.is_none_or(|at| at > end) {
            self.clock.set(end);
            return Err(io::ErrorKind::TimedOut.into());
        }
        let (at, bytes) = self.chunks.pop_front().unwrap();
        self.clock.set(at.max(self.clock.get()));
        buffer[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
}

impl Write for TestPort<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.rejects_writes {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let now = self.clock.get();
        self.written.extend(bytes.iter().map(|byte| (now, *byte)));
        for (after, bytes) in self.answer.drain(..) {
            self.chunks.push_back((now + after, bytes));
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl DevicePort for TestPort<'_> {
    fn is_present(&mut self) -> bool {
        self.vanishes_at.is_none_or(|at| self.clock.get() < at)
    }
}

struct Recorded {
    report: RecordingReport,
    entries: Vec<Entry>,
    results: Vec<MeasurementResult>,
    notices: Vec<(Duration, Notice)>,
}

impl Recorded {
    /// Milliseconds and notices other than the progress.
    fn notices(&self) -> Vec<(u64, Notice)> {
        let important = |notice: &Notice| !matches!(notice, Notice::Progress { .. });
        let notices = self.notices.iter().filter(|(_, notice)| important(notice));
        notices
            .map(|(at, notice)| (at.as_millis() as u64, notice.clone()))
            .collect()
    }

    fn bytes(&self) -> Vec<u8> {
        received(&self.entries)
    }
}

fn received(entries: &[Entry]) -> Vec<u8> {
    let chunks = entries.iter().filter_map(|entry| match &entry.record {
        Record::BytesReceived(bytes) => Some(bytes.as_slice()),
        _ => None,
    });
    chunks.collect::<Vec<_>>().concat()
}

fn run(port: &mut TestPort<'_>, options: RecordingOptions) -> Recorded {
    let clock = port.clock;
    let mut recording = Recording::new(MemoryStore::default());
    let mut notices = Vec::new();
    let report = record(
        port,
        &mut recording,
        options,
        || clock.get(),
        || false,
        |notice| notices.push((clock.get(), notice)),
    );
    let store = recording.into_store();
    Recorded {
        report,
        entries: store.entries,
        results: store.results,
        notices,
    }
}

/// The ratio 1, with which the torque on the engine is the one on the pump.
fn direct() -> Drivetrain {
    Drivetrain::from_ratio(GearRatio::new(1.0).unwrap())
}

fn for_seconds(seconds: u64) -> RecordingOptions {
    RecordingOptions {
        duration: Some(Duration::from_secs(seconds)),
        measurement: None,
        tare: false,
    }
}

fn with_tare(seconds: u64) -> RecordingOptions {
    RecordingOptions {
        measurement: None,
        tare: true,
        ..for_seconds(seconds)
    }
}

fn load_allowed(format: LineFormat) -> Notice {
    Notice::LoadAllowed {
        load: hamownia_core::Grams::new(0.3).unwrap(),
        format,
    }
}

#[test]
fn read_waiting_at_the_deadline_is_kept_and_no_other_begins() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock)
        .chunk(59_990, "first\r\n")
        .chunk(60_005, "waiting\r\n")
        .chunk(60_006, "too late\r\n");
    let recorded = run(&mut port, for_seconds(60));
    assert_eq!(recorded.bytes(), b"first\r\nwaiting\r\n");
    assert_eq!(recorded.report.end, RecordingEnd::DurationReached);
    let last = recorded.entries.last().unwrap();
    assert_eq!(last.at, ms(60_005));
    assert_eq!(
        last.record,
        Record::Disconnected(DisconnectReason::Requested)
    );
}

fn measuring(seconds: u64) -> RecordingOptions {
    RecordingOptions {
        measurement: Some(MeasurementSettings {
            arm: Meters::new(0.5).unwrap(),
            drivetrain: direct(),
        }),
        ..for_seconds(seconds)
    }
}

/// A frame with a load that gives a sample.
fn loaded_frame(sequence: u32) -> Vec<u8> {
    let text = String::from_utf8(frame(sequence, "OK")).unwrap();
    let text = text.replace("RPM:0.0;G:0.3", "RPM:3000.0;G:-1000.0");
    text.into_bytes()
}

/// Requests and the end of the session, with their times in milliseconds.
fn requests(entries: &[Entry]) -> Vec<(u64, &'static str)> {
    let requests = entries.iter().filter_map(|entry| {
        let name = match &entry.record {
            Record::Requested {
                rejection: Some(_), ..
            } => "rejected",
            Record::Requested { request, .. } => match request {
                Request::SetArm(_) => "arm",
                Request::SetDrivetrain(_) => "gear",
                Request::Start(_) => "start",
                Request::Stop => "stop",
                Request::Tare => "tare",
                Request::ResetRpm => "reset",
            },
            Record::Disconnected(_) => "end",
            _ => return None,
        };
        Some((entry.at.as_millis() as u64, name))
    });
    requests.collect()
}

#[test]
fn measurement_starts_with_the_permission_and_lasts_the_given_time() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock)
        .chunk(1000, frame(1, "TARING"))
        .chunk(1200, frame(2, "OK"))
        .chunk(1400, frame(3, "OK"));
    // The last frame comes after the time counted from the connection.
    for (at, sequence) in [(1600, 4), (2000, 5), (3380, 6), (3420, 7)] {
        port = port.chunk(at, loaded_frame(sequence));
    }
    let recorded = run(&mut port, measuring(2));
    assert_eq!(
        recorded.notices()[..2],
        [
            (1400, load_allowed(LineFormat::Extended)),
            (1400, Notice::MeasurementStarted),
        ]
    );
    let expected = [
        (0, "arm"),
        (0, "gear"),
        (1400, "start"),
        (3400, "stop"),
        (3400, "end"),
    ];
    assert_eq!(requests(&recorded.entries), expected);
    assert_eq!(recorded.report.end, RecordingEnd::DurationReached);
    let [result] = recorded.results.as_slice() else {
        panic!("expected one result");
    };
    assert_eq!(result.status, MeasurementStatus::Stopped);
    assert_eq!(result.samples.len(), 3);
}

#[test]
fn break_in_a_measurement_says_nothing_about_the_load() {
    let clock = Cell::new(Duration::ZERO);
    let samples = [loaded_frame(12), loaded_frame(13)].concat();
    let port = || {
        TestPort::new(&clock)
            .chunk(1000, frame(10, "OK"))
            .chunk(1200, frame(11, "OK"))
            .chunk(4200, samples.clone())
            .chunk(5000, frame(14, "OK"))
    };
    let allowed = (1200, load_allowed(LineFormat::Extended));
    let recorded = run(&mut port(), measuring(4));
    assert_eq!(
        recorded.notices(),
        [
            allowed.clone(),
            (1200, Notice::MeasurementStarted),
            (2200, Notice::SilenceBegan { measuring: true }),
            (4200, Notice::SilenceEnded(ms(3000))),
        ]
    );
    assert_eq!(recorded.report.end, RecordingEnd::DurationReached);
    assert_eq!(recorded.report.silences, 1);
    assert_eq!(recorded.results[0].samples.len(), 2);

    // Without a measurement the same break may mean a restart with a tare.
    clock.set(Duration::ZERO);
    let recorded = run(&mut port(), for_seconds(5));
    let after_break = Notice::LoadAllowed {
        load: Grams::new(-1000.0).unwrap(),
        format: LineFormat::Extended,
    };
    assert_eq!(
        recorded.notices(),
        [allowed, (2200, Notice::LoadForbidden), (4200, after_break),]
    );
}

#[test]
fn measurement_waits_for_its_start_at_most_thirty_seconds() {
    let clock = Cell::new(Duration::ZERO);
    let ready_from = |at: u64| {
        TestPort::new(&clock)
            .every_200_ms(1000, at - 200, &frame(1, "TARING"))
            .chunk(at, frame(2, "OK"))
            .chunk(at + 200, frame(3, "OK"))
    };
    let mut port = ready_from(29_780);
    let recorded = run(&mut port, measuring(1));
    assert_eq!(recorded.report.end, RecordingEnd::DurationReached);
    assert_eq!(requests(&recorded.entries)[2], (29_980, "start"));

    for mut port in [
        ready_from(29_820),
        TestPort::new(&clock).every_200_ms(1000, 40_000, RPM_G),
        TestPort::new(&clock),
    ] {
        clock.set(Duration::ZERO);
        let recorded = run(&mut port, measuring(1));
        assert_eq!(recorded.report.end, RecordingEnd::NotReady);
        assert_eq!(recorded.report.ended_at, ms(30_000));
        let expected = [(0, "arm"), (0, "gear"), (30_000, "end")];
        assert_eq!(requests(&recorded.entries), expected);
        assert_eq!(recorded.results, []);
    }
}

#[test]
fn start_waits_for_a_fresh_reading_after_the_permission() {
    let clock = Cell::new(Duration::ZERO);
    let together = [frame(1, "OK"), frame(2, "OK"), frame(3, "STALE")].concat();
    let mut port = TestPort::new(&clock)
        .chunk(1000, together)
        .chunk(1200, frame(4, "STALE"))
        .chunk(1400, frame(5, "OK"));
    let recorded = run(&mut port, measuring(1));
    let expected = [
        (0, "arm"),
        (0, "gear"),
        (1400, "start"),
        (2400, "stop"),
        (2400, "end"),
    ];
    assert_eq!(requests(&recorded.entries), expected);
}

#[test]
fn rejected_start_is_repeated_only_after_another_line() {
    let clock = Cell::new(Duration::ZERO);
    let line = |ms: u32, sequence: u32| {
        format!("RPM:3000.0;G:-1000.0;MS:{ms};SEQ:{sequence};STATE:OK\r\n")
    };
    // The second frame lost a digit of its time, so the session sees a restart.
    let damaged = || {
        TestPort::new(&clock)
            .chunk(100, line(2000, 10))
            .chunk(300, line(220, 11))
    };
    let (beginning, rest) = ("RPM:3000.0;G:-1", "000.0;MS:2400;SEQ:12;STATE:OK\r\n");
    let mut port = damaged()
        .chunk(480, beginning)
        .chunk(500, rest)
        .chunk(700, line(2600, 13));
    let recorded = run(&mut port, measuring(1));
    let expected = [
        (0, "arm"),
        (0, "gear"),
        (300, "rejected"),
        (500, "start"),
        (1500, "stop"),
        (1500, "end"),
    ];
    assert_eq!(requests(&recorded.entries), expected);
    assert_eq!(recorded.results[0].samples.len(), 1);
    assert_eq!(save_and_replay(&recorded.entries).mismatches(), []);

    // Silence after the damaged frame.
    clock.set(Duration::ZERO);
    let recorded = run(&mut damaged(), measuring(1));
    let expected = [(0, "arm"), (0, "gear"), (300, "rejected"), (30_000, "end")];
    assert_eq!(requests(&recorded.entries), expected);
    assert_eq!(recorded.report.end, RecordingEnd::NotReady);
}

#[test]
fn measurement_with_a_tare_starts_after_its_confirmation() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock)
        .chunk(1000, frame(1, "OK"))
        .chunk(1200, frame(2, "OK"));
    port.answer = vec![
        // Frames sent before the device received the request.
        (ms(10), frame(3, "OK")),
        (ms(200), frame(4, "OK")),
        (ms(400), frame(5, "TARING")),
        (ms(2000), b"TARE_OK\r\n".to_vec()),
        (ms(2200), frame(6, "OK")),
        (ms(2400), frame(7, "OK")),
    ];
    let options = RecordingOptions {
        tare: true,
        ..measuring(1)
    };
    let recorded = run(&mut port, options);
    assert_eq!(recorded.report.tare, TareRequest::Confirmed);
    let expected = [
        (0, "arm"),
        (0, "gear"),
        (1200, "tare"),
        (3600, "start"),
        (4600, "stop"),
        (4600, "end"),
    ];
    assert_eq!(requests(&recorded.entries), expected);
}

#[test]
fn measurement_does_not_start_without_the_requested_tare() {
    let clock = Cell::new(Duration::ZERO);
    let options = RecordingOptions {
        tare: true,
        ..measuring(1)
    };
    for (rejects_writes, tare) in [
        (true, TareRequest::SendingFailed),
        (false, TareRequest::Sent),
    ] {
        clock.set(Duration::ZERO);
        let mut port = TestPort::new(&clock);
        for sequence in 0..160 {
            port = port.chunk(1000 + 200 * u64::from(sequence), frame(sequence, "OK"));
        }
        port.rejects_writes = rejects_writes;
        let recorded = run(&mut port, options);
        assert_eq!(recorded.report.tare, tare);
        assert_eq!(recorded.report.end, RecordingEnd::NotReady);
        let expected = [(0, "arm"), (0, "gear"), (1200, "tare"), (30_000, "end")];
        assert_eq!(requests(&recorded.entries), expected);
    }
}

#[test]
fn interrupted_measurement_ends_the_recording_with_its_result() {
    let clock = Cell::new(Duration::ZERO);
    let ready = || {
        TestPort::new(&clock)
            .chunk(1000, frame(10, "OK"))
            .chunk(1200, frame(11, "OK"))
            .chunk(1400, loaded_frame(12))
    };
    // After the restart the device would be ready for another Start.
    let restarted = ready()
        .chunk(1600, frame(0, "OK"))
        .chunk(1800, frame(1, "OK"))
        .chunk(2000, loaded_frame(2));
    let mut unplugged = ready().chunk(1600, loaded_frame(13));
    unplugged.fails_at = Some(ms(1700));
    for (mut port, end, ended_at, status, samples) in [
        (
            restarted,
            RecordingEnd::DeviceRestarted,
            1600,
            MeasurementStatus::DeviceRestarted,
            1,
        ),
        (
            unplugged,
            RecordingEnd::ConnectionLost,
            1700,
            MeasurementStatus::ConnectionLost,
            2,
        ),
    ] {
        clock.set(Duration::ZERO);
        let recorded = run(&mut port, measuring(60));
        assert_eq!(recorded.report.end, end);
        let expected = [(0, "arm"), (0, "gear"), (1200, "start"), (ended_at, "end")];
        assert_eq!(requests(&recorded.entries), expected);
        let [result] = recorded.results.as_slice() else {
            panic!("expected one result");
        };
        assert_eq!((result.status, result.samples.len()), (status, samples));
        let expected = [
            (1200, load_allowed(LineFormat::Extended)),
            (1200, Notice::MeasurementStarted),
        ];
        assert_eq!(recorded.notices(), expected);
    }
}

#[test]
fn request_ends_the_recording_before_the_time() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock);
    let mut recording = Recording::new(MemoryStore::default());
    let report = record(
        &mut port,
        &mut recording,
        for_seconds(60),
        || clock.get(),
        || clock.get() >= ms(12_300),
        |_| {},
    );
    assert_eq!(report.end, RecordingEnd::Requested);
    assert_eq!(report.ended_at, ms(12_300));
}

#[test]
fn unrecognized_and_unfinished_data_is_recorded() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock)
        .every_200_ms(1000, 3000, b"boot v1\r\n")
        .chunk(3100, b"\xff\x00;G\nRPM:12");
    let recorded = run(&mut port, for_seconds(4));
    let expected = [b"boot v1\r\n".repeat(11).as_slice(), b"\xff\x00;G\nRPM:12"].concat();
    assert_eq!(recorded.bytes(), expected);
    let progress = &recorded.report.progress;
    assert_eq!(progress.bytes, expected.len() as u64);
    assert_eq!((progress.recognized_lines, progress.invalid_lines), (0, 12));
    assert_eq!(progress.last_line, b"\xff\x00;G");
    assert_eq!(recorded.report.end, RecordingEnd::DurationReached);
}

#[test]
fn progress_is_reported_every_five_seconds() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock).every_200_ms(4600, 16_000, RPM_G);
    let recorded = run(&mut port, for_seconds(16));
    let progress: Vec<_> = (recorded.notices.iter())
        .filter_map(|(_, notice)| match notice {
            Notice::Progress { at, progress } => Some((at.as_secs(), progress.recognized_lines)),
            _ => None,
        })
        .collect();
    assert_eq!(progress, [(5, 3), (10, 28), (15, 53)]);
}

#[test]
fn port_error_and_vanished_port_end_the_recording() {
    let lost = Record::Disconnected(DisconnectReason::ConnectionLost);
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock).every_200_ms(4600, 40_000, RPM_G);
    port.fails_at = Some(ms(40_200));
    let recorded = run(&mut port, for_seconds(60));
    assert_eq!(recorded.report.end, RecordingEnd::ConnectionLost);
    let last = recorded.entries.last().unwrap();
    assert_eq!((last.at, &last.record), (ms(40_200), &lost));
    assert_eq!(recorded.bytes(), RPM_G.repeat(178));

    // Some drivers stay silent after the cable is unplugged.
    clock.set(Duration::ZERO);
    let mut port = TestPort::new(&clock).every_200_ms(4600, 40_000, RPM_G);
    port.vanishes_at = Some(ms(42_500));
    let recorded = run(&mut port, for_seconds(60));
    assert_eq!(recorded.report.end, RecordingEnd::ConnectionLost);
    assert_eq!(recorded.entries.last().unwrap().record, lost);
    assert!((ms(42_500)..ms(43_100)).contains(&recorded.report.ended_at));
}

#[test]
fn silence_does_not_end_the_recording() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock)
        .chunk(20, "7;G:12.0\r\n")
        .every_200_ms(4600, 12_000, RPM_G)
        .every_200_ms(15_200, 20_000, RPM_G);
    let recorded = run(&mut port, for_seconds(20));
    assert_eq!(
        recorded.notices(),
        [
            (10_000, load_allowed(LineFormat::RpmG)),
            (13_000, Notice::SilenceBegan { measuring: false }),
            (13_000, Notice::LoadForbidden),
            (15_200, Notice::SilenceEnded(ms(3_200))),
        ]
    );
    assert_eq!(recorded.report.silences, 1);
    assert_eq!(recorded.report.end, RecordingEnd::DurationReached);
    assert!(!recorded.report.load_allowed);

    clock.set(Duration::ZERO);
    let recorded = run(&mut TestPort::new(&clock), for_seconds(60));
    assert_eq!(
        recorded.notices(),
        [(10_000, Notice::SilenceBegan { measuring: false })]
    );
    assert_eq!(recorded.report.progress.bytes, 0);
}

#[test]
fn extended_tare_is_sent_once_and_awaited() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock).chunk(20, frame(300, "OK"));
    for sequence in 0..10 {
        port = port.chunk(1500 + 200 * u64::from(sequence), frame(sequence, "TARING"));
    }
    port = port
        .chunk(3450, "TARE_OK\r\n")
        .chunk(3500, frame(10, "OK"))
        .chunk(3700, frame(11, "OK"));
    port.answer = vec![
        (ms(10), frame(12, "OK")),
        (ms(200), frame(13, "TARING")),
        (ms(2000), b"TARE_OK\r\n".to_vec()),
        (ms(2200), frame(14, "OK")),
        (ms(2400), frame(15, "OK")),
        (ms(2600), frame(16, "OK")),
    ];
    let recorded = run(&mut port, with_tare(7));
    assert_eq!(port.written, [(ms(3700), b't')]);
    assert_eq!(
        recorded.notices(),
        [
            (3700, Notice::TareSent),
            (6100, load_allowed(LineFormat::Extended)),
        ]
    );
    assert_eq!(recorded.report.tare, TareRequest::Confirmed);
    assert!(recorded.report.load_allowed);
    let session = save_and_replay(&recorded.entries);
    assert_eq!(session.mismatches(), []);
    let tares = recorded.entries.iter().filter(|entry| {
        matches!(
            entry.record,
            Record::Requested { .. } | Record::CommandSent { .. }
        )
    });
    assert_eq!(tares.count(), 2);
}

#[test]
fn rpm_g_tare_is_sent_after_the_startup_time() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock).every_200_ms(4600, 10_000, RPM_G);
    // The old sketch is silent for two seconds and sends no confirmation.
    // One line was already on its way when the tare was sent.
    port.answer = vec![(ms(10), RPM_G.to_vec())];
    let later = (0..30).map(|index| (ms(2100 + 200 * index), RPM_G.to_vec()));
    port.answer.extend(later);
    let recorded = run(&mut port, with_tare(17));
    assert_eq!(port.written, [(ms(10_000), b't')]);
    assert_eq!(
        recorded.notices(),
        [
            (10_000, Notice::TareSent),
            (15_100, load_allowed(LineFormat::RpmG)),
        ]
    );
    assert_eq!(recorded.report.tare, TareRequest::Sent);
}

#[test]
fn extended_tare_does_not_tolerate_a_longer_silence() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock);
    for sequence in 0..56 {
        port = port.chunk(1000 + 200 * u64::from(sequence), frame(sequence, "STALE"));
    }
    port = port
        .chunk(12_200, frame(56, "OK"))
        .chunk(12_400, frame(57, "OK"));
    port.answer = vec![(ms(100), frame(58, "TARING"))];
    let recorded = run(&mut port, with_tare(15));
    assert_eq!(
        recorded.notices(),
        [
            (12_400, Notice::TareSent),
            (13_500, Notice::SilenceBegan { measuring: false })
        ]
    );
}

#[test]
fn tare_is_not_sent_without_the_end_of_the_startup_tare() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock);
    for sequence in 0..60 {
        port = port.chunk(1500 + 200 * u64::from(sequence), frame(sequence, "STALE"));
    }
    let recorded = run(&mut port, with_tare(12));
    assert_eq!(port.written, []);
    assert_eq!(recorded.notices(), []);
    assert_eq!(recorded.report.tare, TareRequest::NotReached);
    assert!(!recorded.report.load_allowed);
}

#[test]
fn unconfirmed_and_failed_tares_do_not_end_the_recording() {
    let ready = |clock| {
        let mut port = TestPort::new(clock);
        for sequence in 0..60 {
            port = port.chunk(1500 + 200 * u64::from(sequence), frame(sequence, "OK"));
        }
        port
    };
    let clock = Cell::new(Duration::ZERO);
    let recorded = run(&mut ready(&clock), with_tare(12));
    assert_eq!(
        recorded.notices(),
        [(1700, Notice::TareSent), (6700, Notice::TareUnconfirmed)]
    );
    assert_eq!(recorded.report.end, RecordingEnd::DurationReached);
    assert_eq!(recorded.report.tare, TareRequest::Sent);

    clock.set(Duration::ZERO);
    let mut port = ready(&clock);
    port.rejects_writes = true;
    let recorded = run(&mut port, with_tare(12));
    assert_eq!(recorded.notices(), [(1700, Notice::TareNotSent)]);
    assert_eq!(recorded.report.end, RecordingEnd::DurationReached);
    assert_eq!(recorded.report.tare, TareRequest::SendingFailed);
    assert_eq!(save_and_replay(&recorded.entries).mismatches(), []);
}

fn create(path: &Path) -> SessionWriter {
    let application = ApplicationInfo {
        version: "0.1.0".to_owned(),
        commit: None,
        dirty: None,
        profile: "debug".to_owned(),
    };
    SessionWriter::create(
        path,
        &SessionInfo::new(application, SystemTime::now(), None),
    )
    .unwrap()
}

fn save_and_replay(entries: &[Entry]) -> hamownia_infrastructure::replay::Replay {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    create(&path).append(entries, &[]).unwrap();
    replay_session(&read_session(&path).unwrap())
}

/// Waits for a permission before each batch. `false` makes the batch fail.
struct ControlledWriter {
    writer: SessionWriter,
    /// Told about every batch before it waits for the permission.
    batches: Sender<usize>,
    permissions: Receiver<bool>,
}

impl BatchWriter for ControlledWriter {
    fn append(
        &mut self,
        entries: &[Entry],
        results: &[MeasurementResult],
    ) -> Result<(), SessionFileError> {
        // A test may not need to know.
        let _ = self.batches.send(entries.len());
        if self.permissions.recv().unwrap_or(true) {
            self.writer.append(entries, results)
        } else {
            Err(SessionFileError::Database("disk is full".to_owned()))
        }
    }
}

fn bytes_at(at_ms: u64, text: &str) -> Entry {
    Entry {
        at: ms(at_ms),
        record: Record::BytesReceived(text.into()),
    }
}

#[test]
fn full_queue_ends_the_recording_without_a_gap() {
    use hamownia_infrastructure::recording::EntryStore;
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let (allow, permissions) = channel();
    let (batches, taken) = channel();
    let writer = ControlledWriter {
        writer: create(&path),
        batches,
        permissions,
    };
    let mut storage = Storage::start(writer, 4);
    storage.store(bytes_at(1, "a")).unwrap();
    // The first batch is taken from the queue and waits for the permission.
    assert_eq!(taken.recv(), Ok(1));
    for (at, text) in [(2, "b"), (3, "c"), (4, "d"), (5, "e")] {
        storage.store(bytes_at(at, text)).unwrap();
    }
    assert!(storage.store(bytes_at(6, "f")).is_err());
    drop(allow);
    // The queue is empty again, but a later entry would hide the missing one.
    // A busy computer may divide its entries into more batches.
    let mut committed = 0;
    while committed < 4 {
        committed += taken.recv().unwrap();
    }
    assert!(storage.store(bytes_at(7, "g")).is_err());
    let outcome = storage.finish();
    assert!(matches!(
        outcome.failure,
        Some(StorageFailure::Overloaded { unfinished: false })
    ));
    assert_eq!((outcome.saved.number, outcome.saved.at), (6, ms(5)));
    let recorded = read_session(&path).unwrap();
    assert_eq!(received(&recorded.entries), b"abcde");
    assert!(!recorded.is_closed());
}

#[test]
fn waiting_entries_are_committed_before_the_end() {
    use hamownia_infrastructure::recording::EntryStore;
    let directory = TestDirectory::new();
    let (batches, taken) = channel();
    let writer = ControlledWriter {
        writer: create(&directory.file("session.krt")),
        batches,
        permissions: channel().1,
    };
    let mut storage = Storage::start(writer, 100);
    storage.store(bytes_at(1, "a")).unwrap();
    // The storage stays open. The exact time has a test with a simulated clock.
    assert_eq!(taken.recv_timeout(HANG_GUARD), Ok(1));
    assert!(storage.finish().failure.is_none());
}

#[test]
fn blocked_storage_does_not_hold_up_the_end_forever() {
    use hamownia_infrastructure::recording::EntryStore;
    let directory = TestDirectory::new();
    let (allow, permissions) = channel::<bool>();
    let (batches, taken) = channel();
    let writer = ControlledWriter {
        writer: create(&directory.file("session.krt")),
        batches,
        permissions,
    };
    let mut storage = Storage::start(writer, 1);
    storage.store(bytes_at(1, "a")).unwrap();
    assert_eq!(taken.recv(), Ok(1));
    storage.store(bytes_at(2, "b")).unwrap();
    assert!(storage.store(bytes_at(3, "c")).is_err());
    // The permission never comes. The exact time has a test with a simulated clock.
    let outcome = storage.finish();
    assert!(matches!(
        outcome.failure,
        Some(StorageFailure::Overloaded { unfinished: true })
    ));
    assert_eq!((outcome.saved.number, outcome.saved.at), (1, ms(0)));
    // The abandoned thread closes the file before the directory disappears.
    drop(allow);
    while taken.recv_timeout(HANG_GUARD).is_ok() {}
}

#[test]
fn first_failed_batch_is_the_last_one() {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let (allow, permissions) = channel();
    for permission in [true, false, true] {
        allow.send(permission).unwrap();
    }
    let writer = ControlledWriter {
        writer: create(&path),
        batches: channel().0,
        permissions,
    };
    // A real clock, because the batches depend on it.
    let started = std::time::Instant::now();
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock).every_200_ms(0, 60_000, RPM_G);
    let mut recording = Recording::new(Storage::start(writer, 1000));
    let report = record(
        &mut port,
        &mut recording,
        for_seconds(60),
        || {
            while started.elapsed() < clock.get() {
                std::thread::sleep(ms(1));
            }
            clock.get()
        },
        || false,
        |_| {},
    );
    assert_eq!(report.end, RecordingEnd::StorageStopped);
    let outcome = recording.into_store().finish();
    assert!(matches!(outcome.failure, Some(StorageFailure::Write(_))));
    let recorded = read_session(&path).unwrap();
    assert_eq!(recorded.entries.len() as u64, outcome.saved.number);
    assert_eq!(recorded.entries.last().unwrap().at, outcome.saved.at);
    assert!(outcome.saved.at < report.ended_at && outcome.saved.number > 0);
    assert!(!recorded.is_closed());
}

#[test]
fn result_is_stored_with_the_entries_and_is_not_one_of_them() {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let mut recording = Recording::new(Storage::start(create(&path), 100));
    let arm = Request::SetArm(Meters::new(0.5).unwrap());
    recording.request(ms(0), arm).unwrap().unwrap();
    let gear = Request::SetDrivetrain(direct());
    recording.request(ms(0), gear).unwrap().unwrap();
    recording.receive(ms(100), &frame(1, "OK")).unwrap();
    recording.start(ms(200)).unwrap().unwrap();
    recording.request(ms(300), Request::Stop).unwrap().unwrap();
    let outcome = recording.into_store().finish();
    assert!(outcome.failure.is_none());
    let recorded = read_session(&path).unwrap();
    assert_eq!((outcome.saved.number, recorded.entries.len()), (6, 6));
    assert_eq!(outcome.saved.at, ms(300));
    let results = recorded.results.iter().map(|result| result.start_event);
    assert_eq!(results.collect::<Vec<_>>(), [5]);
}

#[test]
fn failed_batch_with_a_result_keeps_the_earlier_bytes() {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let (allow, permissions) = channel();
    let (batches, taken) = channel();
    let writer = ControlledWriter {
        writer: create(&path),
        batches,
        permissions,
    };
    let mut recording = Recording::new(Storage::start(writer, 100));
    let arm = Request::SetArm(Meters::new(0.5).unwrap());
    recording.request(ms(0), arm).unwrap().unwrap();
    let gear = Request::SetDrivetrain(direct());
    recording.request(ms(0), gear).unwrap().unwrap();
    recording.receive(ms(100), &frame(1, "OK")).unwrap();
    recording.start(ms(200)).unwrap().unwrap();
    let sampled = b"RPM:3000.0;G:-1000.0;MS:400;SEQ:2;STATE:OK\r\n";
    recording.receive(ms(300), sampled).unwrap();
    // A busy computer may divide the entries into more batches.
    let mut committed = 0;
    while committed < 5 {
        allow.send(true).unwrap();
        committed += taken.recv().unwrap();
    }

    // The Stop and the result go to the batch that fails.
    allow.send(false).unwrap();
    recording.request(ms(400), Request::Stop).unwrap().unwrap();
    assert_eq!(recording.session().measurements()[0].samples().len(), 1);
    let outcome = recording.into_store().finish();
    assert!(matches!(outcome.failure, Some(StorageFailure::Write(_))));
    assert_eq!(outcome.saved.number, 6);

    let recorded = read_session(&path).unwrap();
    assert_eq!((recorded.entries.len(), recorded.is_closed()), (6, false));
    assert_eq!(recorded.results, []);
    let replay = replay_session(&recorded);
    let (measurement, replayed) = replay.results().next().unwrap();
    assert_eq!(measurement.status(), MeasurementStatus::Active);
    assert_eq!(replayed.samples.len(), 1);
}

#[test]
fn result_and_end_of_the_session_are_reported_as_saved_separately() {
    let directory = TestDirectory::new();
    // The queue has room for the entries before the Stop and for the given
    // number of the last items: the Stop, the result and the end.
    for (last_items, results, closed) in [(1, 0, false), (2, 1, false), (3, 1, true)] {
        let path = directory.file(&format!("{last_items}.krt"));
        let (allow, permissions) = channel();
        let (batches, taken) = channel();
        let writer = ControlledWriter {
            writer: create(&path),
            batches,
            permissions,
        };
        let mut recording = Recording::new(Storage::start(writer, 4 + last_items));
        let arm = Request::SetArm(Meters::new(0.5).unwrap());
        recording.request(ms(0), arm).unwrap().unwrap();
        // The first batch is taken from the queue and waits for the permission.
        assert_eq!(taken.recv(), Ok(1));
        let gear = Request::SetDrivetrain(direct());
        recording.request(ms(0), gear).unwrap().unwrap();
        recording.receive(ms(100), &frame(1, "OK")).unwrap();
        recording.start(ms(200)).unwrap().unwrap();
        recording.receive(ms(300), &loaded_frame(2)).unwrap();
        // Some of these do not fit.
        let _ = recording.request(ms(400), Request::Stop);
        let _ = recording.disconnect(ms(400), DisconnectReason::Requested);
        drop(allow);
        let saved = recording.into_store().finish().saved;
        assert_eq!((saved.results, saved.closed), (results, closed));
        let recorded = read_session(&path).unwrap();
        assert_eq!(recorded.results.len() as u64, results);
        assert_eq!(recorded.is_closed(), closed);
    }
}

#[test]
fn consecutive_batches_leave_no_gap() {
    use hamownia_infrastructure::recording::EntryStore;
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let mut storage = Storage::start(create(&path), 1000);
    let mut expected = Vec::new();
    for at in (0..2500).step_by(100) {
        let text = format!("{at},");
        expected.extend_from_slice(text.as_bytes());
        storage.store(bytes_at(at, &text)).unwrap();
        std::thread::sleep(ms(100));
    }
    assert!(storage.finish().failure.is_none());
    let recorded = read_session(&path).unwrap();
    assert_eq!(received(&recorded.entries), expected);
    assert_eq!(recorded.entries.len(), 26);
}

fn check_device(mut port: TestPort<'_>) -> ProbeResult {
    let clock = port.clock;
    let result = probe(&mut port, || clock.get());
    assert_eq!(port.written, []);
    result
}

#[test]
fn probe_recognizes_both_formats() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::new(&clock)
        .chunk(10, "0;G:0.3\r\n")
        .every_200_ms(4600, 30_000, RPM_G);
    let ProbeResult::Recognized(report) = check_device(port) else {
        panic!("expected a recognized device");
    };
    assert_eq!(report.format, Some(LineFormat::RpmG));
    assert_eq!((report.lines, report.invalid_lines), (26, 1));
    assert_eq!(report.first_line_at, ms(4600));
    assert_eq!(report.mean_interval, Some(ms(200)));

    clock.set(Duration::ZERO);
    let mut port = TestPort::new(&clock);
    for sequence in 0..60 {
        port = port.chunk(9900 + 200 * u64::from(sequence), frame(sequence, "TARING"));
    }
    let ProbeResult::Recognized(report) = check_device(port) else {
        panic!("expected a recognized device");
    };
    assert_eq!(report.format, Some(LineFormat::Extended));
    assert_eq!(report.first_line_at, ms(9900));

    clock.set(Duration::ZERO);
    let port = TestPort::new(&clock)
        .chunk(1000, "RPM:0.0;G:0.3\n")
        .chunk(1200, frame(1, "OK"));
    let ProbeResult::Recognized(report) = check_device(port) else {
        panic!("expected a recognized device");
    };
    assert_eq!((report.format, report.lines), (None, 2));
}

#[test]
fn probe_counts_again_after_the_restart() {
    let clock = Cell::new(Duration::ZERO);
    // A complete line from before the restart, then a new start of the sketch.
    let port = TestPort::new(&clock)
        .chunk(15, RPM_G)
        .every_200_ms(5200, 30_000, RPM_G);
    let ProbeResult::Recognized(report) = check_device(port) else {
        panic!("expected a recognized device");
    };
    assert_eq!(report.first_line_at, ms(5200));
    assert_eq!(report.mean_interval, Some(ms(200)));
    assert_eq!(report.lines, 26);

    // A device that sends rarely must not make the check endless.
    clock.set(Duration::ZERO);
    let mut port = TestPort::new(&clock);
    for at in (500..60_000).step_by(1500) {
        port = port.chunk(at, RPM_G);
    }
    let ProbeResult::Recognized(report) = check_device(port) else {
        panic!("expected a recognized device");
    };
    // Lines at 9.5, 11, 12.5 and 14 s.
    assert_eq!((report.lines, report.first_line_at), (4, ms(9500)));
    assert!(clock.get() < ms(15_000));

    // A single line without a return of the data is still reported.
    clock.set(Duration::ZERO);
    let ProbeResult::Recognized(report) = check_device(TestPort::new(&clock).chunk(15, RPM_G))
    else {
        panic!("expected a recognized device");
    };
    assert_eq!((report.lines, report.first_line_at), (1, ms(15)));
}

#[test]
fn probe_tells_silence_unknown_data_and_a_lost_port_apart() {
    let clock = Cell::new(Duration::ZERO);
    assert_eq!(check_device(TestPort::new(&clock)), ProbeResult::NoData);
    assert_eq!(clock.get(), ms(10_000));

    clock.set(Duration::ZERO);
    let port = TestPort::new(&clock).every_200_ms(1000, 30_000, b"boot v1\r\n");
    let ProbeResult::Unrecognized {
        bytes,
        invalid_lines,
    } = check_device(port)
    else {
        panic!("expected unknown data");
    };
    assert_eq!(bytes, invalid_lines * 9);

    clock.set(Duration::ZERO);
    let mut port = TestPort::new(&clock).chunk(1000, RPM_G);
    port.fails_at = Some(ms(2000));
    assert_eq!(check_device(port), ProbeResult::ConnectionLost);
}
