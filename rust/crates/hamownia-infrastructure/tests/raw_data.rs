//! Raw sensor data mixed with frames, for `record` and for a session with
//! a window. The streams are real output of the sketch.
#![cfg(test)]

mod common;

use common::TestDirectory;
use hamownia_core::{Chain, DisconnectReason, Drivetrain, Gear, MeasurementStatus, Meters};
use hamownia_infrastructure::live::{
    FailedRequest, MeasurementSettings, NotReady, Notice, OperatorRequest, Phase, ProbeResult,
    QUEUE_CAPACITY, RecordingEnd, RecordingOptions, RecordingReport, SessionState, SharedState,
    Storage, control, probe, record,
};
use hamownia_infrastructure::raw_stream::RawCounts;
use hamownia_infrastructure::recording::{MemoryStore, Recording};
use hamownia_infrastructure::replay::{Replay, replay_session};
use hamownia_infrastructure::serial::DevicePort;
use hamownia_infrastructure::session_file::{
    ApplicationInfo, Entry, Record, RecordedSession, SessionInfo, SessionWriter, read_session,
};
use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::time::{Duration, SystemTime};

/// tests/test_firmware.py keeps both files equal to the output of the sketch.
const FULL_SPEED: &str = include_str!("../../../../tests/firmware/raw_full_speed.txt");
const OVERFLOW: &str = include_str!("../../../../tests/firmware/raw_overflow.txt");

const EDGES: &str = "P0A3F-07BFA480+1148-52+32-8000*42";
const LOAD: &str = "W01C207BFB120 -182344*BE";

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn frame(sequence: u32, rpm: f64) -> String {
    let device_ms = 200 * sequence;
    format!("RPM:{rpm:.1};G:-500.0;MS:{device_ms};SEQ:{sequence};STATE:OK")
}

/// Lines with the time in microseconds when their first byte leaves the board.
#[derive(Clone, Default)]
struct Stream(Vec<(u64, String)>);

impl Stream {
    /// With the counts from the first line of the file.
    fn saved(text: &str) -> (Self, RawCounts) {
        let (counts, lines) = text.split_once('\n').unwrap();
        let mut counts = counts.split_whitespace().skip(1).step_by(2);
        let mut next = || counts.next().unwrap().parse().unwrap();
        let counts = RawCounts {
            edges: next(),
            lost_edges: next(),
            loads: next(),
            zeros: next(),
            ..RawCounts::default()
        };
        let lines = lines.lines().map(|line| {
            let (at, line) = line.split_once(' ').unwrap();
            (at.parse().unwrap(), line.to_owned())
        });
        (Self(lines.collect()), counts)
    }

    /// Frames every 200 ms and raw lines every 10 ms, both ends included.
    fn regular(frames_ms: (u64, u64), raw_ms: (u64, u64)) -> Self {
        let frames = (frames_ms.0..=frames_ms.1).step_by(200);
        let frames = frames.map(|at| (1000 * at, frame((at / 200) as u32, 3000.0)));
        let raw = (raw_ms.0..=raw_ms.1).step_by(10);
        let raw = raw.map(|at| {
            let line = if at % 100 == 0 { LOAD } else { EDGES };
            (1000 * at + 5000, line.to_owned())
        });
        let mut lines: Vec<_> = frames.chain(raw).collect();
        lines.sort();
        Self(lines)
    }
}

/// Delivers the bytes that have arrived until each read, so lines are divided
/// at any place. The clock moves only during reads.
struct TestPort<'a> {
    clock: &'a Cell<Duration>,
    bytes: VecDeque<(Duration, u8)>,
}

impl<'a> TestPort<'a> {
    fn new(clock: &'a Cell<Duration>, stream: &Stream) -> Self {
        clock.set(Duration::ZERO);
        let bytes = stream.0.iter().flat_map(|(start, line)| {
            // One byte takes 86.8 us.
            let bytes = line.bytes().chain(*b"\r\n");
            (1..)
                .zip(bytes)
                .map(move |(count, byte)| (Duration::from_micros(start + 87 * count), byte))
        });
        Self {
            clock,
            bytes: bytes.collect(),
        }
    }
}

impl Read for TestPort<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // Not a divisor of the intervals between lines.
        let now = self.clock.get() + ms(13);
        self.clock.set(now);
        let mut count = 0;
        while let Some((_, byte)) = self.bytes.pop_front_if(|(at, _)| *at <= now) {
            buffer[count] = byte;
            count += 1;
        }
        if count == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(count)
    }
}

impl Write for TestPort<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl DevicePort for TestPort<'_> {
    fn is_present(&mut self) -> bool {
        true
    }
}

struct Recorded {
    report: RecordingReport,
    session: RecordedSession,
    /// Without the progress.
    notices: Vec<(u64, Notice)>,
}

/// `record --arm 0.60 --gear 6`
fn record_measurement(stream: &Stream, seconds: u64) -> Recorded {
    let clock = Cell::new(Duration::ZERO);
    let mut recording = Recording::new(MemoryStore::default());
    let mut notices = Vec::new();
    let options = RecordingOptions {
        duration: Some(Duration::from_secs(seconds)),
        measurement: Some(MeasurementSettings {
            arm: Meters::new(0.6).unwrap(),
            drivetrain: sixth_gear(),
        }),
        tare: false,
    };
    let report = record(
        &mut TestPort::new(&clock, stream),
        &mut recording,
        options,
        || clock.get(),
        || false,
        |notice| {
            if !matches!(notice, Notice::Progress { .. }) {
                notices.push((clock.get().as_millis() as u64, notice));
            }
        },
    );
    let store = recording.into_store();
    // A real file begins with the connection.
    let connected = Entry {
        at: Duration::ZERO,
        record: Record::Connected,
    };
    Recorded {
        report,
        session: RecordedSession {
            info: session_info(),
            entries: [vec![connected], store.entries].concat(),
            results: store.results,
        },
        notices,
    }
}

fn session_info() -> SessionInfo {
    let application = ApplicationInfo {
        version: "1".to_owned(),
        commit: None,
        dirty: None,
        profile: "test".to_owned(),
    };
    SessionInfo::new(application, SystemTime::now(), None)
}

/// A session with a window. Returns every state and the recorded file.
fn operate(
    stream: &Stream,
    requests: &[(u64, OperatorRequest)],
) -> (Vec<SessionState>, RecordedSession) {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let writer = SessionWriter::create(&path, &session_info()).unwrap();
    let clock = Cell::new(Duration::ZERO);
    let shared = SharedState::default();
    let mut history = Vec::new();
    let read = || {
        let mut state = SessionState::default();
        shared.read(&mut state);
        state
    };
    let mut requests = requests.iter().peekable();
    control(
        TestPort::new(&clock, stream),
        Ok(Storage::start(writer, QUEUE_CAPACITY)),
        &shared,
        || clock.get(),
        || {
            let state = read();
            let due = requests.next_if(|(at, _)| ms(*at) <= state.at);
            history.push(state);
            due.map(|(_, request)| *request)
        },
    );
    history.push(read());
    (history, read_session(&path).unwrap())
}

fn sixth_gear() -> Drivetrain {
    Drivetrain::from_gear(Gear::new(6).unwrap(), Chain::default())
}

fn set_arm() -> OperatorRequest {
    OperatorRequest::SetArm(Meters::new(0.6).unwrap())
}

fn state_at(history: &[SessionState], at_ms: u64) -> &SessionState {
    let mut states = history.iter().rev();
    states.find(|state| state.at <= ms(at_ms)).unwrap()
}

fn assert_no_invalid_lines(replay: &Replay) {
    assert_eq!(replay.session().counts().invalid_lines, 0);
    assert_eq!(replay.mismatches(), []);
}

#[test]
fn recorded_sketch_output_agrees_with_what_the_sketch_sent() {
    for (name, saved) in [("full speed", FULL_SPEED), ("overflow", OVERFLOW)] {
        let (stream, sent) = Stream::saved(saved);
        assert!(sent.edges > 1000 && sent.loads > 40 && sent.zeros == 1);
        assert_eq!(sent.lost_edges > 0, name == "overflow");
        let recorded = record_measurement(&stream, 2);
        // The recording ends before the stream, so the rest is received below.
        let progress = &recorded.report.progress;
        assert_eq!(progress.invalid_lines, 0, "{name}");
        assert_eq!(recorded.report.end, RecordingEnd::DurationReached);
        assert_eq!(recorded.report.silences, 0);
        assert!(progress.last_line.starts_with(b"RPM:"));
        let replay = replay_session(&recorded.session);
        assert_no_invalid_lines(&replay);
        assert_eq!(replay.raw_counts(), progress.raw);
        let [result] = recorded.session.results.as_slice() else {
            panic!("expected one result");
        };
        assert_eq!(result.status, MeasurementStatus::Stopped);
        assert!(result.samples.len() > 5, "{name}: {}", result.samples.len());
        assert!(replay.results().all(|(_, replayed)| replayed == *result));

        // The whole stream, with a file and a window.
        let requests = [
            (0, set_arm()),
            (0, OperatorRequest::SetDrivetrain(sixth_gear())),
            (2700, OperatorRequest::Start),
            (4900, OperatorRequest::Stop),
            (5100, OperatorRequest::Disconnect),
        ];
        let (history, session) = operate(&stream, &requests);
        let end = history.last().unwrap();
        assert_eq!(end.failed_request, None);
        assert_eq!(end.phase, Phase::Closed(DisconnectReason::Requested));
        assert!(end.storage.closed && !end.storage.failed);
        assert!(end.measurements[0].samples > 5);
        assert!(history.iter().all(|state| !state.silent));
        let replay = replay_session(&session);
        assert_no_invalid_lines(&replay);
        assert_eq!(replay.raw_counts(), sent, "{name}");
        assert_eq!(replay.unfinished_line(), None);
        let bytes: usize = stream.0.iter().map(|(_, line)| line.len() + 2).sum();
        let last = replay.lines().last().unwrap();
        assert_eq!(last.line.source.end, bytes as u64);
    }
}

#[test]
fn damaged_raw_lines_are_counted_with_the_data_they_held() {
    let (mut stream, sent) = Stream::saved(FULL_SPEED);
    let count_edges = |line: &str| line.matches(['+', '-']).count() as u64;
    let middle = stream.0.len() / 2;
    let is_edges = |line: &str| line.starts_with('P');
    let damaged = (middle..)
        .find(|index| is_edges(&stream.0[*index].1))
        .unwrap();
    let lost_edges = count_edges(&stream.0[damaged].1);
    stream.0[damaged].1.replace_range(8..9, "x");
    let load = (damaged..)
        .find(|index| stream.0[*index].1.starts_with('W'))
        .unwrap();
    stream.0[load].1.pop();
    let (_, session) = operate(&stream, &[(5100, OperatorRequest::Disconnect)]);
    let replay = replay_session(&session);
    let expected = RawCounts {
        edges: sent.edges - lost_edges,
        lost_edges,
        loads: sent.loads - 1,
        lost_loads: 1,
        damaged_lines: 2,
        ..sent
    };
    assert_eq!(replay.raw_counts(), expected);
    // Real errors stay visible.
    assert_eq!(replay.session().counts().invalid_lines, 2);
}

#[test]
fn a_pause_and_a_restart_of_the_board_are_no_loss() {
    let lines = [
        // The board has worked for 40 minutes, then no raw data for 20 s.
        (0, "W00058F0D1800 -182344*D6"),
        (20_000, "W0006903E4500 -182344*58"),
        // Restarted.
        (22_000, "W000000061A80 -182344*57"),
    ];
    let stream = Stream(
        lines
            .map(|(at, line)| (1000 * at, line.to_owned()))
            .to_vec(),
    );
    let (_, session) = operate(&stream, &[(23_000, OperatorRequest::Disconnect)]);
    let expected = RawCounts {
        loads: 3,
        ..RawCounts::default()
    };
    assert_eq!(replay_session(&session).raw_counts(), expected);

    // Without frames it ends only after 30 s.
    let recorded = record_measurement(&stream, 60);
    assert_eq!(recorded.report.progress.raw, expected);
}

#[test]
fn raw_lines_between_frames_do_not_delay_the_readiness() {
    let with_raw = Stream::regular((1000, 3000), (0, 3000));
    let without_raw = Stream::regular((1000, 3000), (1, 0));
    let mut damaged = Stream::regular((1000, 3000), (0, 3000));
    for (_, line) in &mut damaged.0 {
        if line.starts_with('W') {
            line.pop();
        }
    }
    for stream in [with_raw, without_raw, damaged] {
        let recorded = record_measurement(&stream, 1);
        let [(allowed_at, _), (started_at, started)] = recorded.notices.as_slice() else {
            panic!("{:?}", recorded.notices);
        };
        assert_eq!(*started, Notice::MeasurementStarted);
        // The second frame has just arrived.
        assert!((1200..1220).contains(allowed_at) && allowed_at == started_at);
    }
}

#[test]
fn raw_data_alone_never_allows_a_start() {
    let stream = Stream::regular((1, 0), (0, 40_000));
    let recorded = record_measurement(&stream, 60);
    assert_eq!(recorded.report.end, RecordingEnd::NotReady);
    assert_eq!(recorded.report.progress.recognized_lines, 0);
    assert_eq!(recorded.report.progress.last_line, b"");
    assert_eq!(recorded.report.silences, 1);
    let [(at, Notice::SilenceBegan { measuring: false })] = recorded.notices.as_slice() else {
        panic!("{:?}", recorded.notices);
    };
    // As for a device that sends nothing.
    assert!((10_000..10_020).contains(at));

    let requests = [
        (0, set_arm()),
        (0, OperatorRequest::SetDrivetrain(sixth_gear())),
        (5000, OperatorRequest::Start),
        (12_000, OperatorRequest::Disconnect),
    ];
    let (history, session) = operate(&stream, &requests);
    let end = history.last().unwrap();
    let rejected = FailedRequest::StartRejected(NotReady::Taring);
    assert_eq!(end.failed_request, Some(rejected));
    assert_eq!((end.last_data, end.measurements.len()), (None, 0));
    assert!(state_at(&history, 11_000).silent);
    assert_no_invalid_lines(&replay_session(&session));

    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock, &stream);
    let result = probe(&mut port, || clock.get());
    let ProbeResult::Unrecognized { invalid_lines, .. } = result else {
        panic!("{result:?}");
    };
    assert_eq!(invalid_lines, 0);
}

#[test]
fn start_is_rejected_when_only_raw_data_still_comes() {
    let stream = Stream::regular((1000, 3000), (0, 8000));
    let requests = [
        (0, set_arm()),
        (0, OperatorRequest::SetDrivetrain(sixth_gear())),
        // The last frame is still fresh, then no longer.
        (3500, OperatorRequest::Start),
        (3600, OperatorRequest::Stop),
        (4100, OperatorRequest::Start),
        (7000, OperatorRequest::Disconnect),
    ];
    let (history, _) = operate(&stream, &requests);
    let end = history.last().unwrap();
    assert_eq!(end.measurements.len(), 1);
    // Missing frames may also mean a restart, so the tare is not certain either.
    let rejected = FailedRequest::StartRejected(NotReady::Taring);
    assert_eq!(end.failed_request, Some(rejected));
}

#[test]
fn missing_frames_in_a_measurement_are_noticed_despite_raw_data() {
    let mut stream = Stream::regular((1000, 3000), (0, 9000));
    let returned = Stream::regular((6000, 8000), (1, 0));
    stream.0.extend(returned.0);
    stream.0.sort();
    let recorded = record_measurement(&stream, 7);
    let [
        _allowed,
        (_, Notice::MeasurementStarted),
        (began, Notice::SilenceBegan { measuring: true }),
        (ended, Notice::SilenceEnded(silence)),
    ] = &recorded.notices[..4]
    else {
        panic!("{:?}", recorded.notices);
    };
    assert!((4000..4030).contains(began), "{began}");
    assert!((6000..6020).contains(ended), "{ended}");
    assert!((ms(2980)..ms(3020)).contains(silence), "{silence:?}");

    let requests = [
        (0, set_arm()),
        (0, OperatorRequest::SetDrivetrain(sixth_gear())),
        (1300, OperatorRequest::Start),
        (8500, OperatorRequest::Disconnect),
    ];
    let (history, _) = operate(&stream, &requests);
    assert!(!state_at(&history, 3900).silent);
    let missing = state_at(&history, 5500);
    assert!(missing.silent && missing.load_missing);
    // The window shows the time since the last frame.
    let last_data = missing.last_data.unwrap();
    assert!((ms(3000)..ms(3020)).contains(&last_data), "{last_data:?}");
    assert_eq!(missing.measurements[0].status, MeasurementStatus::Active);
    assert!(!state_at(&history, 7000).silent);
}
