//! Sessions controlled by an operator, with a simulated port and clock.
#![cfg(test)]

mod common;

use common::TestDirectory;
use hamownia_core::{
    Chain, DeviceCommand, DisconnectReason, Drivetrain, Gear, GearRatio, MeasurementStatus, Meters,
    Rejection,
};
use hamownia_infrastructure::live::OperatorRequest::{
    Disconnect, SetArm, SetDrivetrain, Start, Stop, Tare,
};
use hamownia_infrastructure::live::{
    BatchWriter, CurvePoint, FailedRequest, Indication, NotReady, OperatorRequest, Phase,
    QUEUE_CAPACITY, RequestedTare, SessionState, SharedState, Storage, StorageFailure, control,
};
use hamownia_infrastructure::replay::replay_session;
use hamownia_infrastructure::serial::DevicePort;
use hamownia_infrastructure::session_file::{
    ApplicationInfo, Entry, MeasurementResult, Record, RecordedSession, Request, SessionFileError,
    SessionInfo, SessionWriter, read_session,
};
use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

/// Only ends a test that hangs. No rule depends on it.
const HANG_GUARD: Duration = Duration::from_secs(60);

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn meters(value: f64) -> Meters {
    Meters::new(value).unwrap()
}

/// The ratio 1, with which the torque on the engine is the one on the pump.
fn direct() -> Drivetrain {
    Drivetrain::from_ratio(GearRatio::new(1.0).unwrap())
}

fn frame(sequence: u32, state: &str, rpm: f64, load: f64) -> Vec<u8> {
    let device_ms = 200 * sequence;
    format!("RPM:{rpm:.1};G:{load:.1};MS:{device_ms};SEQ:{sequence};STATE:{state}\r\n").into_bytes()
}

fn ok(sequence: u32, rpm: f64, load: f64) -> Vec<u8> {
    frame(sequence, "OK", rpm, load)
}

/// Delivers chunks at given times. The clock moves only during reads.
struct TestPort<'a> {
    clock: &'a Cell<Duration>,
    chunks: VecDeque<(Duration, Vec<u8>)>,
    /// After the chunks, a loaded frame comes every 200 ms.
    endless: bool,
    /// The time from which reads fail, if they ever do.
    fails_at: Option<Duration>,
    present: bool,
    /// Results of the next writes. Later ones succeed.
    write_results: VecDeque<bool>,
    writes: Rc<Cell<usize>>,
    /// Permits the writes of the storage as soon as the port is released.
    permit: Option<Sender<()>>,
}

impl<'a> TestPort<'a> {
    fn new(clock: &'a Cell<Duration>) -> Self {
        Self {
            clock,
            chunks: VecDeque::new(),
            endless: false,
            fails_at: None,
            present: true,
            write_results: VecDeque::new(),
            writes: Rc::default(),
            permit: None,
        }
    }

    /// Ready at 1200 ms, with SEQ 2.
    fn ready(clock: &'a Cell<Duration>) -> Self {
        Self::new(clock)
            .chunk(1000, ok(1, 0.0, 0.0))
            .chunk(1200, ok(2, 0.0, 0.0))
    }

    fn endless(clock: &'a Cell<Duration>) -> Self {
        Self {
            endless: true,
            ..Self::new(clock)
        }
    }

    fn chunk(mut self, at_ms: u64, bytes: impl AsRef<[u8]>) -> Self {
        self.chunks.push_back((ms(at_ms), bytes.as_ref().to_vec()));
        self
    }
}

impl Read for TestPort<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let end = self.clock.get() + ms(20);
        if let Some(at) = self.fails_at.filter(|at| *at <= end) {
            self.clock.set(at.max(self.clock.get()));
            return Err(io::Error::other("unplugged"));
        }
        if self.endless && self.chunks.is_empty() {
            let sequence = (self.clock.get().as_millis() / 200 + 1) as u32;
            let at = 200 * u64::from(sequence);
            self.chunks
                .push_back((ms(at), ok(sequence, 3000.0, -1000.0)));
        }
        if self.chunks.front().is_none_or(|(at, _)| *at > end) {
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
        assert_eq!(bytes, b"t");
        self.writes.set(self.writes.get() + 1);
        if self.write_results.pop_front() == Some(false) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl DevicePort for TestPort<'_> {
    fn is_present(&mut self) -> bool {
        self.present
    }
}

/// Keeps everything it gets. With `permits`, every write waits for one, and all
/// writes are permitted once the sender is dropped.
#[derive(Default)]
struct TestWriter {
    entries: Arc<Mutex<Vec<Entry>>>,
    permits: Option<Receiver<()>>,
    fails: bool,
}

impl BatchWriter for TestWriter {
    fn append(
        &mut self,
        entries: &[Entry],
        _: &[MeasurementResult],
    ) -> Result<(), SessionFileError> {
        if let Some(permits) = &self.permits {
            let _ = permits.recv_timeout(HANG_GUARD);
        }
        if self.fails {
            return Err(SessionFileError::Database("disk full".to_owned()));
        }
        self.entries.lock().unwrap().extend_from_slice(entries);
        Ok(())
    }
}

fn any_storage() -> Storage {
    Storage::start(TestWriter::default(), QUEUE_CAPACITY)
}

/// Every state seen by the screen, in order. The last one is the end.
struct History(Vec<SessionState>);

impl History {
    /// The last state published until this time.
    fn at(&self, at_ms: u64) -> &SessionState {
        let mut states = self.0.iter().rev();
        states.find(|state| state.at <= ms(at_ms)).unwrap()
    }

    fn end(&self) -> &SessionState {
        self.0.last().unwrap()
    }
}

/// `decide` sees each new state and may answer with a request. It is asked again
/// until it has none.
fn run(
    port: TestPort<'_>,
    storage: Storage,
    decide: impl FnMut(&SessionState) -> Option<OperatorRequest>,
) -> History {
    run_with(port, Ok(storage), decide)
}

fn run_with(
    port: TestPort<'_>,
    storage: Result<Storage, SessionFileError>,
    mut decide: impl FnMut(&SessionState) -> Option<OperatorRequest>,
) -> History {
    let clock = port.clock;
    let shared = SharedState::default();
    let mut state = SessionState::default();
    let mut history = Vec::new();
    control(
        port,
        storage,
        &shared,
        || clock.get(),
        || {
            shared.read(&mut state);
            history.push(state.clone());
            decide(&state)
        },
    );
    shared.read(&mut state);
    history.push(state);
    History(history)
}

fn run_script(
    port: TestPort<'_>,
    storage: Storage,
    requests: &[(u64, OperatorRequest)],
) -> History {
    let mut requests = requests.iter().peekable();
    run(port, storage, |state| {
        let due = requests.next_if(|(at, _)| ms(*at) <= state.at);
        due.map(|(_, request)| *request)
    })
}

fn now(value: f64) -> Indication {
    Indication {
        now: Some(value),
        last: Some(value),
    }
}

fn past(value: f64) -> Indication {
    Indication {
        now: None,
        last: Some(value),
    }
}

/// Two decimals, as shown to the operator.
fn rounded(indication: Indication) -> (Option<String>, Option<String>) {
    let text = |value: f64| format!("{value:.2}");
    (indication.now.map(text), indication.last.map(text))
}

fn samples(state: &SessionState) -> Vec<usize> {
    let measurements = state.measurements.iter();
    measurements
        .map(|measurement| measurement.samples)
        .collect()
}

fn storage_in(path: &Path) -> Storage {
    let application = ApplicationInfo {
        version: "1".to_owned(),
        commit: None,
        dirty: None,
        profile: "test".to_owned(),
    };
    let info = SessionInfo::new(application, SystemTime::now(), None);
    Storage::start(SessionWriter::create(path, &info).unwrap(), QUEUE_CAPACITY)
}

#[test]
fn two_measurements_in_one_file_agree_with_the_replay() {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let storage = storage_in(&path);
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 299.0, -5000.0))
        .chunk(1600, ok(4, 300.0, -1000.0))
        .chunk(1800, ok(5, 6000.0, -4000.0))
        .chunk(2000, ok(6, 10_000.0, -3500.0))
        .chunk(2200, ok(7, 13_000.0, -6000.0))
        .chunk(2400, ok(8, 13_000.0, -6000.0))
        .chunk(2600, ok(9, 3000.0, -1000.0));
    let history = run_script(
        port,
        storage,
        &[
            (0, SetArm(meters(0.5))),
            (0, SetDrivetrain(direct())),
            (1200, Start),
            (2000, Stop),
            (2200, SetArm(meters(0.6))),
            (2400, Start),
            (2600, Stop),
            (2800, Disconnect),
        ],
    );

    let between = history.at(2200);
    assert_eq!(between.rpm, now(13_000.0));
    let first = between.measurements[0];
    assert_eq!((first.number, first.samples), (1, 3));
    assert_eq!(first.status, MeasurementStatus::Stopped);
    let (torque, power) = (first.max_torque.unwrap(), first.max_power.unwrap());
    assert_eq!(format!("{:.2} {}", torque.value, torque.rpm), "19.61 6000");
    assert_eq!(format!("{:.2} {}", power.value, power.rpm), "24.43 10000");
    assert_eq!(between.curve.len(), 3);

    let end = history.end();
    assert_eq!(end.phase, Phase::Closed(DisconnectReason::Requested));
    assert!(end.storage.closed && !end.storage.failed);
    assert_eq!(end.measurements[0], first);
    assert_eq!(end.measurements[1].arm, meters(0.6));
    assert!(end.measurements.iter().all(|m| end.is_saved(m)));

    let recorded = read_session(&path).unwrap();
    let replay = replay_session(&recorded);
    assert_eq!(replay.mismatches(), []);
    let replayed: Vec<_> = replay.results().map(|(_, result)| result).collect();
    assert_eq!(replayed, recorded.results);
    assert_eq!(recorded.results.len(), 2);
    for (summary, result) in end.measurements.iter().zip(&recorded.results) {
        assert_eq!(summary.samples, result.samples.len());
        let peak = |peak: hamownia_infrastructure::live::Peak| (peak.value, peak.rpm);
        assert_eq!(
            summary.max_torque.map(peak),
            result.max_torque.map(|sample| (sample.torque, sample.rpm))
        );
        assert_eq!(
            summary.max_power.map(peak),
            result.max_power.map(|sample| (sample.power, sample.rpm))
        );
    }
    let curve_of = |result: &MeasurementResult| {
        let samples = result.samples.iter().enumerate();
        let samples = samples.map(|(index, sample)| CurvePoint {
            elapsed: sample.elapsed,
            rpm: sample.rpm,
            torque: sample.torque,
            power: sample.power,
            starts_line: index == 0,
        });
        samples.collect::<Vec<_>>()
    };
    assert_eq!(between.curve, curve_of(&recorded.results[0]));
    assert!(between.earlier_curves.is_empty());
    let earlier: Vec<_> = end
        .earlier_curves
        .iter()
        .map(|curve| curve.to_vec())
        .collect();
    assert_eq!(earlier, [curve_of(&recorded.results[0])]);
    assert_eq!(end.curve, curve_of(&recorded.results[1]));
}

/// The window reads the state only now and then. Here it sees nothing between the
/// last sample of the first measurement and the third one.
#[test]
fn quick_next_start_keeps_the_whole_previous_curve() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 4000.0, -4000.0))
        .chunk(1600, frame(4, "STALE", 4500.0, -4000.0))
        .chunk(1800, ok(5, 5000.0, -4000.0))
        .chunk(2000, ok(6, 6000.0, -4000.0))
        // Received in the same pass as the last requests.
        .chunk(2020, ok(7, 7000.0, -4000.0));
    let shared = SharedState::default();
    let mut seen = SessionState::default();
    let mut after_start = SessionState::default();
    // All of the last requests come in one pass, before any new state.
    let mut requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Start),
        (2000, Stop),
        (2000, Start),
        (2000, Stop),
        (2000, Start),
        (2200, Disconnect),
    ]
    .into_iter()
    .peekable();
    control(
        port,
        Ok(any_storage()),
        &shared,
        || clock.get(),
        || {
            let due = requests.next_if(|(at, _)| ms(*at) <= clock.get());
            if clock.get() == ms(1400) {
                shared.read(&mut seen);
            }
            if clock.get() == ms(2200) && after_start.measurements.is_empty() {
                shared.read(&mut after_start);
                shared.read(&mut seen);
            }
            due.map(|(_, request)| request)
        },
    );
    for state in [&seen, &after_start] {
        assert_eq!(samples(state), [3, 0, 1]);
        let points = |curve: &[CurvePoint]| -> Vec<_> {
            (curve.iter())
                .map(|point| (point.rpm, point.starts_line))
                .collect()
        };
        let earlier: Vec<_> = (state.earlier_curves.iter())
            .map(|curve| points(curve))
            .collect();
        // The break belongs to the first curve, although the next Start forgets it.
        let first = vec![(4000.0, true), (5000.0, true), (6000.0, false)];
        assert_eq!(earlier, [first, vec![]]);
        assert_eq!(points(&state.curve), [(7000.0, true)]);
    }
    // Copies of the state share the ended curves.
    assert!(Arc::ptr_eq(
        &seen.earlier_curves[0],
        &after_start.earlier_curves[0]
    ));
}

#[test]
fn next_start_clears_the_curve_and_keeps_the_previous_result() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 6000.0, -4000.0))
        .chunk(1600, ok(4, 5000.0, -1000.0))
        .chunk(2000, ok(5, 3000.0, -1000.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Start),
        (1600, Stop),
        (1700, Start),
        (2100, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    let first = history.at(1700).measurements[0];
    let started = history.at(1760);
    assert_eq!(started.measurements[0], first);
    let second = started.active_measurement().unwrap();
    assert_eq!((second.number, second.samples), (2, 0));
    assert_eq!((second.max_torque, second.max_power), (None, None));
    assert_eq!(started.curve, []);
    // The indications belong to the device, not to a measurement.
    assert_eq!(started.rpm, now(5000.0));
    assert_eq!(history.end().curve.len(), 1);
    // Disconnecting works like Stop.
    let ended = history.end().measurements[1].status;
    assert_eq!(ended, MeasurementStatus::Stopped);
}

#[test]
fn line_belongs_to_a_measurement_by_its_end() {
    let clock = Cell::new(Duration::ZERO);
    let (before, after) = (ok(3, 3000.0, -1000.0), ok(4, 4000.0, -2000.0));
    let port = TestPort::ready(&clock)
        .chunk(1300, &before[..10])
        .chunk(1400, &before[10..])
        .chunk(1500, &after[..10])
        .chunk(1600, &after[10..]);
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1300, Start),
        (1500, Stop),
        (1700, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    let end = history.end();
    assert_eq!(samples(end), [1]);
    assert_eq!(end.curve[0].rpm, 3000.0);
    // The later line is still shown.
    assert_eq!(history.at(1600).rpm, now(4000.0));
}

#[test]
fn reading_is_current_for_less_than_a_second() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 3000.0, -1000.0))
        // Bytes without the end of a line are not a reading.
        .chunk(2399, "R")
        .chunk(2400, "P")
        .chunk(2600, "M\r\n")
        .chunk(2800, ok(10, 3100.0, -1000.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (2900, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);

    let current = history.at(2399);
    assert_eq!(current.rpm, now(3000.0));
    let torque = (Some("4.90".to_owned()), Some("4.90".to_owned()));
    assert_eq!(rounded(current.torque), torque);
    assert_eq!(current.readiness, Ok(()));

    let old = history.at(2400);
    assert_eq!(old.rpm, past(3000.0));
    assert_eq!(rounded(old.torque), (None, torque.1));
    assert_eq!(rounded(old.power), (None, Some("2.09".to_owned())));
    let too_old = NotReady::Session(Rejection::ReadingTooOld);
    assert_eq!(old.readiness, Err(too_old));
    assert_eq!(history.at(2800).rpm, now(3100.0));
}

#[test]
fn frame_without_a_load_withdraws_the_torque_but_not_the_speed() {
    for state in ["STALE", "TARING"] {
        let clock = Cell::new(Duration::ZERO);
        let port = TestPort::ready(&clock)
            .chunk(1400, ok(3, 3000.0, -1000.0))
            .chunk(1600, frame(4, state, 3100.0, -1000.0))
            // A reused number does not bring the load back.
            .chunk(1700, frame(4, "OK", 9000.0, -9000.0))
            .chunk(1800, ok(5, 3200.0, -2000.0));
        let requests = [
            (0, SetArm(meters(0.5))),
            (0, SetDrivetrain(direct())),
            (1900, Disconnect),
        ];
        let history = run_script(port, any_storage(), &requests);
        for at in [1600, 1700] {
            let withdrawn = history.at(at);
            assert_eq!(withdrawn.rpm, now(3100.0), "{state}");
            let last = (None, Some("4.90".to_owned()));
            assert_eq!(rounded(withdrawn.torque), last, "{state}");
            assert_eq!(withdrawn.power.now, None, "{state}");
        }
        let torque = Some("9.81".to_owned());
        assert_eq!(
            rounded(history.at(1800).torque),
            (torque.clone(), torque),
            "{state}"
        );
    }
}

#[test]
fn arm_changes_between_measurements_only() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 3000.0, -1000.0))
        .chunk(1600, ok(4, 3000.0, -1000.0))
        .chunk(2000, ok(5, 3000.0, -1000.0));
    let requests = [
        (1200, SetArm(meters(0.5))),
        (1200, SetDrivetrain(direct())),
        (1200, Start),
        (1500, SetArm(meters(0.6))),
        (1600, Stop),
        // The same length changes nothing on the screen.
        (1700, SetArm(meters(0.5))),
        (1800, SetArm(meters(0.6))),
        (2100, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    // Before the arm length is known, only the speed is shown.
    let unknown = history.at(1200);
    assert_eq!(unknown.rpm, now(0.0));
    assert_eq!(unknown.torque, Indication::default());
    let active = history.at(1600);
    assert_eq!(active.arm, Some(meters(0.5)));
    assert_eq!(rounded(active.torque).0.unwrap(), "4.90");
    assert_eq!(rounded(history.at(1760).torque).0.unwrap(), "4.90");
    let changed = history.at(1860);
    assert_eq!(changed.arm, Some(meters(0.6)));
    assert_eq!(changed.torque, Indication::default());
    assert_eq!(changed.power, Indication::default());
    assert_eq!(changed.rpm, now(3000.0));
    assert_eq!(changed.measurements[0].arm, meters(0.5));
    assert_eq!(rounded(history.at(2000).torque).0.unwrap(), "5.88");
}

#[test]
fn gear_changes_the_numbers_between_measurements_only() {
    let gear = |number| Drivetrain::from_gear(Gear::new(number).unwrap(), Chain::default());
    let (fifth, sixth) = (gear(5), gear(6));
    let clock = Cell::new(Duration::ZERO);
    let loaded = |sequence| ok(sequence, 9000.0, -5000.0);
    let port = TestPort::ready(&clock)
        .chunk(1400, loaded(3))
        .chunk(1600, loaded(4))
        .chunk(1800, loaded(5))
        .chunk(2200, loaded(6))
        .chunk(2400, loaded(7));
    let requests = [
        (0, SetArm(meters(0.6))),
        // Without a gear there is neither a measurement nor a power.
        (1400, Start),
        (1500, SetDrivetrain(sixth)),
        (1600, Start),
        (1700, SetDrivetrain(fifth)),
        (1800, Stop),
        (1900, SetDrivetrain(fifth)),
        // The same again changes nothing.
        (2220, SetDrivetrain(fifth)),
        // As when the operator changes the gear just before F5.
        (2300, SetDrivetrain(sixth)),
        (2300, Start),
        (2500, Disconnect),
    ];
    let (history, recorded) = run_recorded(port, &requests);
    let unknown = history.at(1460);
    let missing = NotReady::Session(Rejection::DrivetrainNotSet);
    let rejected = FailedRequest::StartRejected(missing);
    assert_eq!(unknown.failed_request, Some(rejected));
    assert_eq!(unknown.rpm, now(9000.0));
    assert_eq!((unknown.torque, unknown.power), Default::default());
    assert_eq!(unknown.drivetrain, None);

    let power = |at| rounded(history.at(at).power).0;
    assert_eq!(power(1790).as_deref(), Some("2.78"));
    assert_eq!(history.at(1790).drivetrain, Some(sixth));
    // Values of the previous gear disappear at once.
    let changed = history.at(1960);
    assert_eq!(changed.drivetrain, Some(fifth));
    assert_eq!((changed.torque, changed.power), Default::default());
    assert_eq!(power(2210).as_deref(), Some("2.46"));

    assert_eq!(power(2280).as_deref(), Some("2.46"));
    let given = recorded.entries.iter().filter(|entry| {
        let Record::Requested { request, .. } = &entry.record else {
            return false;
        };
        matches!(request, Request::SetDrivetrain(_))
    });
    assert_eq!(given.count(), 4);

    let end = history.end();
    let gears = end.measurements.iter().map(|one| one.drivetrain);
    assert_eq!(gears.collect::<Vec<_>>(), [Some(sixth), Some(sixth)]);
    let used = recorded.results.iter();
    let used = used.map(|result| recorded.drivetrain_of(result));
    assert_eq!(used.collect::<Vec<_>>(), [Some(sixth), Some(sixth)]);
    assert_eq!(replay_session(&recorded).mismatches(), []);
}

#[test]
fn start_stopped_by_the_gate_is_explained_and_not_recorded() {
    let clock = Cell::new(Duration::ZERO);
    let writer = TestWriter::default();
    let entries = Arc::clone(&writer.entries);
    // The first frame comes from before the restart. The session would accept it.
    let port = TestPort::new(&clock)
        .chunk(10, ok(300, 0.0, 0.0))
        .chunk(1000, frame(0, "TARING", 0.0, 0.0))
        .chunk(1800, "TARE_OK\r\n")
        .chunk(2000, ok(2, 0.0, 0.0))
        .chunk(2200, ok(3, 0.0, 0.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (10, Start),
        (2000, Start),
        (2200, Start),
        (2300, Disconnect),
    ];
    let history = run_script(port, Storage::start(writer, QUEUE_CAPACITY), &requests);
    for at in [40, 2040] {
        let rejected = history.at(at);
        let reason = FailedRequest::StartRejected(NotReady::Taring);
        assert_eq!(rejected.failed_request, Some(reason));
        assert_eq!(samples(rejected), []);
    }
    let end = history.end();
    assert_eq!(end.failed_request, None);
    assert_eq!(samples(end), [0]);
    assert_eq!(end.measurements[0].max_torque, None);
    let entries = entries.lock().unwrap();
    let starts = entries.iter().filter(|entry| {
        let record = &entry.record;
        matches!(record, Record::Requested { request, .. } if matches!(request, Request::Start(_)))
    });
    let times: Vec<_> = starts.map(|entry| entry.at).collect();
    assert_eq!(times, [ms(2200)]);
}

#[test]
fn start_without_an_arm_is_rejected_by_the_session() {
    let clock = Cell::new(Duration::ZERO);
    let requests = [(1200, Start), (1300, Disconnect)];
    let history = run_script(TestPort::ready(&clock), any_storage(), &requests);
    let end = history.end();
    let reason = NotReady::Session(Rejection::ArmNotSet);
    assert_eq!(
        end.failed_request,
        Some(FailedRequest::StartRejected(reason))
    );
    assert_eq!(samples(end), []);
}

#[test]
fn restart_ends_the_measurement_but_not_the_session() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 3000.0, -1000.0))
        .chunk(1600, ok(0, 3000.0, -1000.0))
        .chunk(1800, ok(1, 3000.0, -1000.0))
        .chunk(2000, ok(2, 4000.0, -1000.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Start),
        (1800, Start),
        (2100, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    let restarted = history.at(1600);
    let first = restarted.measurements[0];
    assert_eq!(first.status, MeasurementStatus::DeviceRestarted);
    assert_eq!(first.samples, 1);
    assert_eq!(restarted.readiness, Err(NotReady::Taring));
    assert_eq!(restarted.phase, Phase::Connected);
    assert_eq!(samples(history.end()), [1, 1]);
}

#[test]
fn lost_connection_ends_the_session_and_keeps_the_result() {
    for vanishes in [false, true] {
        let clock = Cell::new(Duration::ZERO);
        let mut port = TestPort::ready(&clock).chunk(1400, ok(3, 3000.0, -1000.0));
        if vanishes {
            port.present = false;
        } else {
            port.fails_at = Some(ms(1500));
        }
        let requests = [
            (0, SetArm(meters(0.5))),
            (0, SetDrivetrain(direct())),
            (1200, Start),
        ];
        let history = run_script(port, any_storage(), &requests);
        let end = history.end();
        assert_eq!(end.at, ms(if vanishes { 2400 } else { 1500 }));
        assert_eq!(end.phase, Phase::Closed(DisconnectReason::ConnectionLost));
        assert_eq!(
            end.measurements[0].status,
            MeasurementStatus::ConnectionLost
        );
        assert!(end.measurements[0].max_torque.is_some());
        assert_eq!(end.rpm, past(3000.0));
        let not_connected = NotReady::Session(Rejection::NotConnected);
        assert_eq!(end.readiness, Err(not_connected));
        assert!(end.storage.closed);
    }
}

#[test]
fn port_is_released_before_the_wait_for_the_disk() {
    let clock = Cell::new(Duration::ZERO);
    let (permit, permits) = channel();
    let writer = TestWriter {
        permits: Some(permits),
        ..TestWriter::default()
    };
    let mut port = TestPort::ready(&clock);
    port.permit = Some(permit);
    let storage = Storage::start(writer, QUEUE_CAPACITY);
    let started = std::time::Instant::now();
    let history = run_script(port, storage, &[(1300, Disconnect)]);
    assert!(started.elapsed() < HANG_GUARD);
    assert!(history.end().storage.closed);
}

/// A loaded frame with any device time.
fn at_device_time(sequence: u32, device_ms: u32, state: &str, rpm: f64) -> Vec<u8> {
    format!("RPM:{rpm:.1};G:-1000.0;MS:{device_ms};SEQ:{sequence};STATE:{state}\r\n").into_bytes()
}

#[test]
fn curve_is_broken_where_nothing_was_measured() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, at_device_time(3, 5000, "OK", 3000.0))
        .chunk(2399, at_device_time(4, 5999, "OK", 3000.0))
        .chunk(3399, at_device_time(5, 6999, "OK", 3000.0))
        // A frame below the threshold is a reading, so it does not break the line.
        .chunk(3600, at_device_time(6, 7200, "OK", 299.0))
        .chunk(3800, at_device_time(7, 7400, "OK", 3000.0))
        // The state between two samples in one chunk must not be missed.
        .chunk(
            4000,
            [
                at_device_time(8, 7600, "OK", 3000.0),
                at_device_time(9, 7800, "STALE", 3000.0),
                at_device_time(10, 7900, "STALE", 3000.0),
                at_device_time(11, 8000, "OK", 3000.0),
            ]
            .concat(),
        )
        .chunk(4200, at_device_time(12, 8200, "OK", 3000.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Start),
        (4200, Stop),
        (4220, Start),
        (4300, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    let starts: Vec<_> = history
        .at(4200)
        .curve
        .iter()
        .map(|p| p.starts_line)
        .collect();
    assert_eq!(starts, [true, false, true, false, false, true, false]);
    assert_eq!(history.end().curve, []);
}

#[test]
fn silence_is_shown_and_does_not_end_the_measurement() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 3000.0, -1000.0))
        .chunk(2399, "R")
        .chunk(4400, "\r\n")
        .chunk(4600, ok(19, 3000.0, -1000.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Start),
        (4700, Stop),
        (4800, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    let quiet = history.at(3380);
    assert_eq!((quiet.silent, quiet.last_data), (false, Some(ms(2399))));
    let silent = history.at(3420);
    assert!(silent.silent && silent.active_measurement().is_some());
    assert_eq!(silent.last_data, Some(ms(2399)));
    assert!(!history.at(4400).silent);
    assert_eq!(samples(history.end()), [2]);
    assert!(!history.end().silent);
}

#[test]
fn load_is_missing_after_a_second_of_a_measurement_without_it() {
    let clock = Cell::new(Duration::ZERO);
    let stale = |sequence| frame(sequence, "STALE", 3000.0, -1000.0);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 3000.0, -1000.0))
        .chunk(1600, stale(4))
        .chunk(2399, stale(5))
        .chunk(2400, stale(6))
        .chunk(2600, ok(7, 3000.0, -1000.0))
        .chunk(2800, stale(8))
        .chunk(3700, stale(9));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Start),
        (3700, Stop),
        (3800, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    assert!(!history.at(2399).load_missing);
    let missing = history.at(2400);
    assert!(missing.load_missing && !missing.silent);
    assert!(missing.active_measurement().is_some());
    assert!(!history.at(2600).load_missing);
    assert!(history.at(3620).load_missing);
    // Without a measurement the readiness tells about it.
    assert!(!history.end().load_missing);
    assert_eq!(samples(history.end()), [2]);
}

#[test]
fn fresh_load_counts_also_before_the_arm_is_known() {
    let clock = Cell::new(Duration::ZERO);
    let stale = |sequence| frame(sequence, "STALE", 3000.0, -1000.0);
    // The last fresh load comes in 1200 ms.
    let port = TestPort::ready(&clock)
        .chunk(1400, stale(3))
        .chunk(2199, stale(4))
        .chunk(2200, stale(5));
    let requests = [
        (1250, SetArm(meters(0.5))),
        (1250, SetDrivetrain(direct())),
        (1250, Start),
        (2300, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    for at in [1300, 1400, 2199] {
        let state = history.at(at);
        assert!(state.active_measurement().is_some(), "{at}");
        assert!(!state.load_missing, "{at}");
    }
    assert!(history.at(2200).load_missing);
}

/// Loads in kilograms, one frame every 200 ms from 1400 ms. `None` is a frame
/// without a fresh load. Neither the arm nor the gear is set, and RPM is 0.
fn weigh(loads: &[Option<f64>]) -> Vec<(Indication, Option<f64>)> {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::ready(&clock);
    let times = (0..loads.len() as u64).map(|index| 1400 + 200 * index);
    for ((sequence, at), load) in (3..).zip(times.clone()).zip(loads) {
        let line = match load {
            Some(load) => ok(sequence, 0.0, 1000.0 * load),
            None => frame(sequence, "STALE", 0.0, 0.0),
        };
        port = port.chunk(at, line);
    }
    let end = 1400 + 200 * loads.len() as u64;
    let history = run_script(port, any_storage(), &[(end, Disconnect)]);
    // The disconnection removes the warning at once.
    assert_eq!(history.end().load_warning, None);
    assert_eq!(history.end().load.now, None);
    times
        .map(|at| (history.at(at).load, history.at(at).load_warning))
        .collect()
}

#[test]
fn load_is_rounded_before_it_is_compared_with_the_limits() {
    for (load, shown, warns) in [
        (6.94, 6.9, false),
        (6.96, 7.0, true),
        (7.0, 7.0, true),
        (8.94, 8.9, true),
        (8.96, 9.0, true),
        (9.3, 9.3, true),
        (0.04, 0.0, false),
    ] {
        for sign in [1.0, -1.0] {
            let (indication, warning) = weigh(&[Some(sign * load)])[0];
            assert_eq!(indication, now(sign * shown), "{load}");
            assert_eq!(warning, warns.then_some(shown), "{load}");
            // Never "-0,0".
            let value = indication.now.unwrap();
            assert!(value != 0.0 || value.is_sign_positive());
        }
    }
}

#[test]
fn trembling_load_turns_the_warning_on_and_off_once() {
    let loads = [6.9, 7.0, 6.8, 7.1, 6.5, 6.4, 6.9, 7.0].map(Some);
    let warnings: Vec<_> = weigh(&loads).into_iter().map(|(_, warns)| warns).collect();
    let expected = [
        None,
        Some(7.0),
        Some(6.8),
        Some(7.1),
        Some(6.5),
        None,
        None,
        Some(7.0),
    ];
    assert_eq!(warnings, expected);
}

#[test]
fn one_frame_without_a_load_removes_the_number_but_not_the_warning() {
    let seen = weigh(&[Some(7.4), None, Some(7.4)]);
    let expected = [now(7.4), past(7.4), now(7.4)].map(|load| (load, Some(7.4)));
    assert_eq!(seen, expected);
    // The last fresh one came exactly a second before the last frame here.
    let seen = weigh(&[Some(7.4), None, None, None, None, None]);
    let warnings = seen.iter().map(|(_, warning)| warning.is_some());
    let warnings: Vec<_> = warnings.collect();
    assert_eq!(warnings, [true, true, true, true, true, false]);
    // After the break the same warning goes on.
    let mut loads = vec![Some(7.4)];
    loads.extend([None; 6]);
    loads.push(Some(6.8));
    let after = weigh(&loads).pop();
    assert_eq!(after, Some((now(6.8), Some(6.8))));
}

#[test]
fn silence_and_raw_data_alone_remove_the_load_after_a_second() {
    for raw in [false, true] {
        let clock = Cell::new(Duration::ZERO);
        let mut port = TestPort::ready(&clock).chunk(1400, ok(3, 0.0, 7400.0));
        for at in (1450..2600).step_by(50).filter(|_| raw) {
            port = port.chunk(at, "W01C207BFB120 -182344*BE\r\n");
        }
        let history = run_script(port, any_storage(), &[(2600, Disconnect)]);
        let before = history.at(2399);
        assert_eq!((before.load, before.load_warning), (now(7.4), Some(7.4)));
        let after = history.at(2420);
        assert_eq!((after.load, after.load_warning), (past(7.4), None));
        assert!(after.silent);
    }
}

#[test]
fn lost_port_removes_the_warning_at_once() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort {
        fails_at: Some(ms(1500)),
        ..TestPort::ready(&clock).chunk(1400, ok(3, 0.0, 7400.0))
    };
    let history = run_script(port, any_storage(), &[]);
    assert_eq!(history.at(1480).load_warning, Some(7.4));
    for state in history.0.iter().filter(|state| state.at >= ms(1500)) {
        assert_eq!((state.load, state.load_warning), (past(7.4), None));
    }
}

#[test]
fn tare_removes_the_warning_and_its_confirmation_the_load() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 0.0, 7400.0))
        .chunk(1600, ok(4, 0.0, 7400.0))
        .chunk(1800, frame(5, "TARING", 0.0, 0.0))
        .chunk(3800, "TARE_OK\r\n")
        .chunk(4000, ok(16, 0.0, 6800.0));
    let requests = [(1400, Tare), (4100, Disconnect)];
    let history = run_script(port, any_storage(), &requests);
    // The device still weighs before it reads the request.
    assert_eq!(history.at(1600).load_warning, Some(7.4));
    let taring = history.at(1800);
    assert_eq!((taring.load, taring.load_warning), (past(7.4), None));
    let confirmed = history.at(3800);
    assert_eq!(confirmed.load, Indication::default());
    // With a new zero the warning starts from the beginning.
    let next = history.at(4000);
    assert_eq!((next.load, next.load_warning), (now(6.8), None));
}

#[test]
fn settings_do_not_change_the_load() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock).chunk(1400, ok(3, 3000.0, 7400.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1420, SetArm(meters(0.6))),
        (1500, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    let state = history.at(1460);
    assert_eq!(state.torque, Indication::default());
    assert_eq!((state.load, state.load_warning), (now(7.4), Some(7.4)));
}

#[test]
fn readiness_after_a_restart_is_remembered_until_the_next_start() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 3000.0, -1000.0))
        .chunk(1600, frame(0, "TARING", 0.0, 0.0))
        .chunk(1800, ok(1, 0.0, 0.0))
        .chunk(2000, ok(2, 0.0, 0.0))
        .chunk(2200, frame(3, "STALE", 0.0, 0.0))
        .chunk(2400, ok(4, 0.0, 0.0))
        .chunk(2600, frame(0, "TARING", 0.0, 0.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Start),
        (2400, Start),
        (2700, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    for (at, again) in [
        (1400, false),
        (1800, false),
        (2000, true),
        (2200, true),
        (2600, false),
    ] {
        assert_eq!(history.at(at).was_ready_again, again, "{at}");
    }
}

#[test]
fn device_without_any_data_gets_ten_seconds() {
    let clock = Cell::new(Duration::ZERO);
    let requests = [(10_100, Disconnect)];
    let history = run_script(TestPort::new(&clock), any_storage(), &requests);
    assert!(!history.at(9980).silent);
    let silent = history.at(10_000);
    assert_eq!((silent.silent, silent.last_data), (true, None));
}

#[test]
fn ready_device_gets_only_one_second() {
    let clock = Cell::new(Duration::ZERO);
    let history = run_script(
        TestPort::ready(&clock),
        any_storage(),
        &[(3000, Disconnect)],
    );
    assert_eq!(history.at(1200).readiness, Ok(()));
    assert!(!history.at(2199).silent);
    assert!(history.at(2200).silent);
}

#[test]
fn old_firmware_shows_the_speed_only() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::new(&clock);
    for at in (200..=11_000).step_by(200) {
        port = port.chunk(at, "RPM:3000.0;G:-1000.0\r\n");
    }
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (10_900, Start),
        (11_000, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    for at in [200, 10_880] {
        let state = history.at(at);
        assert!(state.old_firmware);
        assert_eq!(state.rpm, now(3000.0));
        assert_eq!(state.torque, Indication::default());
        assert_eq!(state.load, Indication::default());
        assert!(state.readiness.is_err());
    }
    assert_eq!(samples(history.end()), []);
}

/// The value from the previous frame is still young, but no longer certain.
#[test]
fn reading_without_a_state_of_the_load_cell_withdraws_the_torque() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 3000.0, -7400.0))
        .chunk(1600, "RPM:3100.0;G:-7400.0\r\n");
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1700, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    let (before, after) = (history.at(1400), history.at(1600));
    assert!(before.torque.now.is_some() && !before.old_firmware);
    assert!(after.old_firmware);
    assert_eq!(after.rpm, now(3100.0));
    assert_eq!((before.load, before.load_warning), (now(-7.4), Some(7.4)));
    assert_eq!((after.load, after.load_warning), (past(-7.4), None));
    assert_eq!(
        (after.torque.now, after.torque.last),
        (None, before.torque.last)
    );
    assert_eq!(
        (after.power.now, after.power.last),
        (None, before.power.last)
    );
}

#[test]
fn lost_digit_of_the_device_time_interrupts_one_measurement_only() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::new(&clock)
        .chunk(1000, at_device_time(58, 11_600, "OK", 3000.0))
        .chunk(1200, at_device_time(59, 11_800, "OK", 3000.0))
        .chunk(1400, at_device_time(60, 12_000, "OK", 3000.0))
        .chunk(1600, at_device_time(61, 1200, "OK", 3000.0))
        .chunk(1800, at_device_time(62, 12_400, "OK", 3000.0))
        .chunk(2000, at_device_time(63, 12_600, "OK", 3000.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Start),
        (1800, Start),
        (2100, Disconnect),
    ];
    let history = run_script(port, any_storage(), &requests);
    let interrupted = history.at(1600);
    let first = interrupted.measurements[0];
    assert_eq!(first.status, MeasurementStatus::DeviceRestarted);
    assert!(first.max_torque.is_some() && interrupted.readiness.is_err());
    assert_eq!(history.at(1800).readiness, Ok(()));
    assert_eq!(samples(history.end()), [1, 1]);
}

#[test]
fn measurements_are_possible_without_a_file() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 3000.0, -1000.0))
        .chunk(1600, ok(4, 0.0, 0.0))
        .chunk(2000, ok(5, 3000.0, -1000.0));
    let mut requests = VecDeque::from([
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Start),
        (1500, Stop),
        (1600, Start),
        (1700, Stop),
        (1800, Start),
        (2100, Disconnect),
    ]);
    let error = SessionFileError::File(io::Error::other("disk full"));
    let history = run_with(port, Err(error), |state| {
        let due = requests.pop_front_if(|(at, _)| ms(*at) <= state.at);
        due.map(|(_, request)| request)
    });
    for state in &history.0 {
        assert!(state.storage.failed && !state.storage.has_file && !state.storage.closed);
        assert!(state.storage.cause.is_some());
        assert_eq!(state.storage.waiting, None);
    }
    let unsaved = |state: &SessionState| {
        let numbers = state.unsaved_measurements().map(|m| m.number);
        numbers.collect::<Vec<_>>()
    };
    // Neither an active measurement nor an empty one can be lost.
    assert_eq!(unsaved(history.at(1400)), []);
    assert_eq!(unsaved(history.at(2080)), [1]);
    assert_eq!(samples(history.end()), [1, 0, 1]);
    assert_eq!(unsaved(history.end()), [1, 3]);
}

/// Requests made one after another, each when its condition is met. The real
/// time passes slower than the simulated one, because the storage uses it.
fn run_steps(clock: &Cell<Duration>, storage: Storage, mut steps: Vec<Step<'_>>) -> History {
    steps.reverse();
    let started = std::time::Instant::now();
    run(TestPort::endless(clock), storage, |state| {
        assert!(started.elapsed() < HANG_GUARD, "{state:?}");
        thread::sleep(ms(1));
        if (steps.last_mut()).is_some_and(|step| (step.0)(state)) {
            steps.pop().map(|step| step.1)
        } else {
            None
        }
    })
}

struct Step<'a>(Box<dyn FnMut(&SessionState) -> bool + 'a>, OperatorRequest);

fn when<'a>(
    condition: impl FnMut(&SessionState) -> bool + 'a,
    request: OperatorRequest,
) -> Step<'a> {
    Step(Box::new(condition), request)
}

fn is_ready(state: &SessionState) -> bool {
    state.readiness.is_ok()
}

fn last_samples(state: &SessionState) -> usize {
    state.measurements.last().map_or(0, |last| last.samples)
}

/// The failure comes in the first measurement. Each one gets samples after it.
fn check_two_measurements_despite_a_failure(history: &History) {
    let failed = history.0.iter().position(|state| state.storage.failed);
    let (before, after) = history.0.split_at(failed.unwrap());
    assert!(after.iter().all(|state| state.storage.failed));
    assert_eq!(after[0].measurements.len(), 1);
    assert!(after[0].active_measurement().is_some());
    let end = history.end();
    assert!(end.measurements[0].samples >= samples(before.last().unwrap())[0] + 3);
    assert_eq!(end.measurements.len(), 2);
    for measurement in &end.measurements {
        assert_eq!(measurement.status, MeasurementStatus::Stopped);
        assert!(!end.is_saved(measurement));
    }
    assert_eq!(end.curve.len(), end.measurements[1].samples);
    assert!(!end.storage.closed);
}

/// Stop three samples after the failure, then another measurement.
fn steps_after_a_failure<'a>(seen: &'a Cell<usize>) -> Vec<Step<'a>> {
    vec![
        when(is_ready, SetArm(meters(0.5))),
        when(is_ready, SetDrivetrain(direct())),
        when(is_ready, Start),
        when(
            |state| {
                if !state.storage.failed {
                    seen.set(last_samples(state));
                }
                last_samples(state) >= seen.get() + 3
            },
            Stop,
        ),
        when(is_ready, Start),
        when(|state| last_samples(state) >= 2, Stop),
    ]
}

#[test]
fn measurements_go_on_after_a_failed_write() {
    let clock = Cell::new(Duration::ZERO);
    let writer = TestWriter {
        fails: true,
        ..TestWriter::default()
    };
    let seen = Cell::new(0);
    let mut steps = steps_after_a_failure(&seen);
    steps.push(when(|_| true, Disconnect));
    let history = run_steps(&clock, Storage::start(writer, QUEUE_CAPACITY), steps);
    check_two_measurements_despite_a_failure(&history);
    let end = history.end();
    assert_eq!(end.storage.saved_until, Duration::ZERO);
    assert!(matches!(
        end.storage.cause.as_deref(),
        Some(StorageFailure::Write(SessionFileError::Database(text))) if text == "disk full"
    ));
}

#[test]
fn later_saves_do_not_hide_an_overloaded_storage() {
    let clock = Cell::new(Duration::ZERO);
    let (permit, permits) = channel();
    let writer = TestWriter {
        permits: Some(permits),
        ..TestWriter::default()
    };
    let mut permit = Some(permit);
    let seen = Cell::new(0);
    let mut steps = steps_after_a_failure(&seen);
    steps.push(when(
        |state| {
            // The disk answers only now, and the accepted entries are saved.
            permit = None;
            state.storage.saved_until > Duration::ZERO && state.storage.cause.is_some()
        },
        Disconnect,
    ));
    // Enough for everything before the Start, even if the storage thread is late.
    let history = run_steps(&clock, Storage::start(writer, 100), steps);
    check_two_measurements_despite_a_failure(&history);
    assert!(matches!(
        history.end().storage.cause.as_deref(),
        Some(StorageFailure::Overloaded { unfinished: false })
    ));
}

#[test]
fn measurement_is_saved_only_after_the_disk_confirms_it() {
    let clock = Cell::new(Duration::ZERO);
    let (permit, permits) = channel();
    let writer = TestWriter {
        permits: Some(permits),
        ..TestWriter::default()
    };
    let mut permit = Some(permit);
    let steps = vec![
        when(is_ready, SetArm(meters(0.5))),
        when(is_ready, SetDrivetrain(direct())),
        when(is_ready, Start),
        when(|state| last_samples(state) >= 2, Stop),
        when(
            |state| {
                let measurement = &state.measurements[0];
                if permit.is_none() {
                    return state.is_saved(measurement);
                }
                assert!(!state.is_saved(measurement));
                assert_eq!(state.storage.saved_until, Duration::ZERO);
                assert!(!state.storage.failed);
                if state.storage.waiting >= Some(ms(4000)) {
                    assert_eq!(measurement.status, MeasurementStatus::Stopped);
                    permit = None;
                }
                false
            },
            Disconnect,
        ),
    ];
    let history = run_steps(&clock, Storage::start(writer, QUEUE_CAPACITY), steps);
    let end = history.end();
    assert!(end.storage.closed);
    assert_eq!(end.storage.waiting, None);
    assert!(end.storage.cause.is_none());
}

/// Runs the script with a real file, which must agree with its replay.
fn run_recorded(
    port: TestPort<'_>,
    requests: &[(u64, OperatorRequest)],
) -> (History, RecordedSession) {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let history = run_script(port, storage_in(&path), requests);
    let recorded = read_session(&path).unwrap();
    assert_eq!(replay_session(&recorded).mismatches(), []);
    (history, recorded)
}

/// Tares in the file: "asked", "rejected", "sent" or "not sent", with their times.
fn recorded_tares(recorded: &RecordedSession) -> Vec<(u64, &'static str)> {
    let entries = recorded.entries.iter().filter_map(|entry| {
        let text = match entry.record {
            Record::Requested {
                request: Request::Tare,
                rejection,
            } => match rejection {
                None => "asked",
                Some(Rejection::MeasurementActive) => "rejected",
                Some(other) => panic!("{other:?}"),
            },
            Record::CommandSent { command, succeeded } => {
                assert_eq!(command, DeviceCommand::Tare);
                if succeeded { "sent" } else { "not sent" }
            }
            _ => return None,
        };
        Some((entry.at.as_millis() as u64, text))
    });
    entries.collect()
}

/// Whether a Start and a tare are possible, and the tare that is under way.
fn availability(state: &SessionState) -> (bool, bool, Option<RequestedTare>) {
    let start = state.readiness.is_ok();
    (start, state.tare_allowed, state.requested_tare)
}

const READY: (bool, bool, Option<RequestedTare>) = (true, true, None);
const AWAITED: (bool, bool, Option<RequestedTare>) = (false, false, Some(RequestedTare::Awaited));
const UNCONFIRMED: (bool, bool, Option<RequestedTare>) =
    (false, true, Some(RequestedTare::Unconfirmed));

#[test]
fn confirmed_tare_needs_two_readings_after_the_confirmation() {
    let clock = Cell::new(Duration::ZERO);
    // Two frames were on their way before the device read the request.
    let port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 0.0, -35.0))
        .chunk(1600, ok(4, 0.0, -35.0))
        .chunk(1800, ok(5, 0.0, -35.0))
        .chunk(2000, frame(6, "TARING", 900.0, 0.0))
        .chunk(3500, "TARE_OK\r\n")
        .chunk(3600, ok(14, 0.0, 0.0))
        .chunk(3800, frame(15, "STALE", 0.0, 0.0))
        .chunk(4000, ok(16, 0.0, 0.0))
        .chunk(4200, ok(17, 0.0, 0.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1400, Tare),
        (4300, Disconnect),
    ];
    let (history, recorded) = run_recorded(port, &requests);
    let tared = |indication| rounded(indication) == (None, Some("0.17".to_owned()));
    let states = [
        1380, 1400, 1600, 1800, 2000, 3500, 3600, 3800, 4000, 4180, 4200,
    ];
    for at in states {
        let expected = match at {
            // The state of 1400 ms is the one that the operator saw.
            ..=1400 | 4200.. => READY,
            _ => AWAITED,
        };
        assert_eq!(availability(history.at(at)), expected, "{at}");
    }
    let taring = history.at(2000);
    assert_eq!(taring.rpm, now(900.0));
    assert!(tared(taring.torque));
    // The old values had another zero.
    let confirmed = history.at(3500);
    assert_eq!(confirmed.torque, Indication::default());
    assert_eq!(confirmed.power, Indication::default());
    assert_eq!(history.at(3600).torque.now.map(f64::abs), Some(0.0));
    assert_eq!(recorded_tares(&recorded), [(1400, "asked"), (1400, "sent")]);
}

#[test]
fn unconfirmed_tare_blocks_the_start_until_it_is_repeated() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::ready(&clock).chunk(1400, "TAR_OK\r\n");
    for sequence in 7..=32 {
        port = port.chunk(200 * u64::from(sequence), ok(sequence, 0.0, 0.0));
    }
    let port = port
        .chunk(6500, "TARE_OK\r\n")
        .chunk(6600, ok(33, 0.0, 0.0))
        .chunk(6800, ok(34, 0.0, 0.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Tare),
        // Ignored, because the first one may still be confirmed.
        (6100, Tare),
        (6250, Start),
        (6400, Tare),
        (6900, Disconnect),
    ];
    let (history, recorded) = run_recorded(port, &requests);
    assert_eq!(availability(history.at(6199)), AWAITED);
    assert_eq!(history.at(6199).failed_request, None);
    assert_eq!(availability(history.at(6200)), UNCONFIRMED);
    let rejected = Some(FailedRequest::StartRejected(NotReady::Taring));
    assert_eq!(history.at(6300).failed_request, rejected);
    assert_eq!(history.at(6500).failed_request, None);
    assert_eq!(availability(history.at(6500)), AWAITED);
    assert_eq!(availability(history.at(6600)), AWAITED);
    assert_eq!(availability(history.at(6800)), READY);
    assert!(history.end().measurements.is_empty());
    let sent = [
        (1200, "asked"),
        (1200, "sent"),
        (6400, "asked"),
        (6400, "sent"),
    ];
    assert_eq!(recorded_tares(&recorded), sent);
}

#[test]
fn late_confirmation_counts() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::ready(&clock);
    for sequence in 7..=35 {
        let taring = frame(sequence, "TARING", 0.0, 0.0);
        port = port.chunk(200 * u64::from(sequence), taring);
    }
    let port = port
        .chunk(7100, "TARE_OK\r\n")
        .chunk(7200, ok(36, 0.0, 0.0))
        .chunk(7400, ok(37, 0.0, 0.0));
    let requests = [(1200, Tare), (7500, Disconnect)];
    let history = run_script(port, any_storage(), &requests);
    assert_eq!(availability(history.at(7000)), UNCONFIRMED);
    assert_eq!(availability(history.at(7100)), AWAITED);
    assert_eq!(availability(history.at(7200)), AWAITED);
    assert_eq!(availability(history.at(7400)), READY);
}

/// The sketch reads the second request before it can send two more readings.
#[test]
fn late_confirmation_of_the_first_tare_does_not_end_the_second_one() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::ready(&clock);
    for sequence in 7..=32 {
        let taring = frame(sequence, "TARING", 0.0, 0.0);
        port = port.chunk(200 * u64::from(sequence), taring);
    }
    let port = port
        .chunk(6420, "TARE_OK\r\n")
        .chunk(6440, ok(33, 0.0, 0.0))
        .chunk(6600, frame(34, "TARING", 0.0, 0.0))
        .chunk(8400, "TARE_OK\r\n")
        .chunk(8500, ok(43, 0.0, 0.0))
        .chunk(8700, ok(44, 0.0, 0.0));
    let requests = [(1200, Tare), (6400, Tare), (8800, Disconnect)];
    let history = run_script(port, any_storage(), &requests);
    let mut states = history.0.iter();
    states.find(|state| state.requested_tare.is_some()).unwrap();
    let ready = states.find(|state| state.readiness.is_ok()).unwrap();
    assert_eq!(ready.at, ms(8700));
}

#[test]
fn tare_that_was_not_sent_can_be_repeated_after_two_readings() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::ready(&clock)
        .chunk(1400, ok(3, 0.0, 0.0))
        .chunk(1600, ok(4, 0.0, 0.0))
        .chunk(1800, frame(5, "TARING", 0.0, 0.0))
        .chunk(2000, "TARE_OK\r\n")
        .chunk(2020, ok(6, 0.0, 0.0))
        .chunk(2200, ok(7, 0.0, 0.0));
    port.write_results = [false].into();
    let requests = [
        // The second click of a double one keeps the explanation.
        (1200, Tare),
        (1200, Tare),
        (1600, Tare),
        (2300, Disconnect),
    ];
    let (history, recorded) = run_recorded(port, &requests);
    let failed = history.at(1400);
    assert_eq!(availability(failed), (false, false, None));
    assert_eq!(failed.failed_request, Some(FailedRequest::TareNotSent));
    let again = history.at(1600);
    assert_eq!(availability(again), READY);
    assert_eq!(again.failed_request, Some(FailedRequest::TareNotSent));
    assert_eq!(history.at(1800).failed_request, None);
    assert_eq!(availability(history.at(2200)), READY);
    let sent = [
        (1200, "asked"),
        (1200, "not sent"),
        (1600, "asked"),
        (1600, "sent"),
    ];
    assert_eq!(recorded_tares(&recorded), sent);
}

#[test]
fn failed_repetition_still_waits_for_the_first_tare() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::ready(&clock);
    for sequence in 7..=34 {
        port = port.chunk(200 * u64::from(sequence), ok(sequence, 0.0, 0.0));
    }
    let mut port = port
        .chunk(6900, "TARE_OK\r\n")
        .chunk(7000, ok(35, 0.0, 0.0))
        .chunk(7200, ok(36, 0.0, 0.0));
    port.write_results = [true, false].into();
    let requests = [(1200, Tare), (6300, Tare), (7300, Disconnect)];
    let (history, _) = run_recorded(port, &requests);
    let failed = history.at(6800);
    assert_eq!(availability(failed), UNCONFIRMED);
    assert_eq!(failed.failed_request, Some(FailedRequest::TareNotSent));
    assert_eq!(availability(history.at(7000)), AWAITED);
    assert_eq!(availability(history.at(7200)), READY);
}

#[test]
fn requests_of_one_moment_are_decided_in_their_order() {
    use FailedRequest::{StartRejected, TareRejected};
    let active = NotReady::Session(Rejection::MeasurementActive);
    let sent = vec![(1200, "asked"), (1200, "sent")];
    for (requests, failure, measurements, tares) in [
        (
            [Tare, Start],
            Some(StartRejected(NotReady::Taring)),
            0,
            sent.clone(),
        ),
        (
            [Start, Tare],
            Some(TareRejected(active)),
            1,
            vec![(1200, "rejected")],
        ),
        ([Tare, Tare], None, 0, sent),
    ] {
        let clock = Cell::new(Duration::ZERO);
        let port = TestPort::ready(&clock)
            .chunk(1400, "TARE_OK\r\n")
            .chunk(1500, ok(3, 0.0, 0.0))
            .chunk(1700, ok(4, 0.0, 0.0));
        let writes = Rc::clone(&port.writes);
        let script = [
            (0, SetArm(meters(0.5))),
            (0, SetDrivetrain(direct())),
            (1200, requests[0]),
            (1200, requests[1]),
            (1800, Disconnect),
        ];
        let (history, recorded) = run_recorded(port, &script);
        let end = history.at(1780);
        assert_eq!(end.failed_request, failure, "{requests:?}");
        // A rejected Start does not come back after the tare.
        assert_eq!(end.measurements.len(), measurements, "{requests:?}");
        assert_eq!(end.tare_allowed, measurements == 0, "{requests:?}");
        assert_eq!(writes.get(), 1 - measurements, "{requests:?}");
        assert_eq!(recorded_tares(&recorded), tares, "{requests:?}");
    }
}

#[test]
fn tare_in_a_measurement_is_rejected_for_the_measurement_also_without_a_reading() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock).chunk(1400, frame(3, "STALE", 0.0, 0.0));
    let requests = [
        (0, SetArm(meters(0.5))),
        (0, SetDrivetrain(direct())),
        (1200, Start),
        (1500, Tare),
        (1600, Disconnect),
    ];
    let (history, recorded) = run_recorded(port, &requests);
    let reason = NotReady::Session(Rejection::MeasurementActive);
    assert_eq!(
        history.end().failed_request,
        Some(FailedRequest::TareRejected(reason))
    );
    assert_eq!(recorded_tares(&recorded), [(1500, "rejected")]);
}

#[test]
fn tare_needs_a_ready_device_but_no_arm() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, frame(3, "STALE", 0.0, 0.0))
        .chunk(1600, ok(4, 0.0, 0.0))
        .chunk(2700, ok(9, 0.0, 0.0))
        .chunk(2900, ok(10, 0.0, 0.0));
    // Requests sent just after the button went out.
    let requests = [
        (0, Tare),
        (1000, Tare),
        (1400, Tare),
        (2600, Tare),
        (3000, Disconnect),
    ];
    let (history, recorded) = run_recorded(port, &requests);
    let no_reading = NotReady::Session(Rejection::NoFreshReading);
    for (at, allowed) in [
        (0, false),
        (1000, false),
        (1200, true),
        (1400, false),
        (1600, true),
        (2599, true),
        (2600, false),
        (2700, false),
        (2900, true),
    ] {
        assert_eq!(history.at(at).tare_allowed, allowed, "{at}");
    }
    for (at, reason) in [
        (1000, NotReady::Taring),
        (1500, no_reading),
        (2700, NotReady::Taring),
    ] {
        let expected = Some(FailedRequest::TareRejected(reason));
        assert_eq!(history.at(at).failed_request, expected, "{at}");
    }
    assert_eq!(recorded_tares(&recorded), []);
}

#[test]
fn restart_during_a_tare_ends_with_the_tare_of_the_device() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(1400, frame(3, "TARING", 0.0, 0.0))
        .chunk(2900, frame(0, "TARING", 0.0, 0.0))
        .chunk(4900, "TARE_OK\r\n")
        .chunk(5000, ok(10, 0.0, 0.0))
        .chunk(5200, ok(11, 0.0, 0.0));
    let requests = [(1200, Tare), (5300, Disconnect)];
    let (history, recorded) = run_recorded(port, &requests);
    assert_eq!(availability(history.at(5000)), AWAITED);
    assert_eq!(availability(history.at(5200)), READY);
    assert_eq!(recorded_tares(&recorded), [(1200, "asked"), (1200, "sent")]);
}

#[test]
fn silent_device_gets_no_repeated_tare() {
    let clock = Cell::new(Duration::ZERO);
    let port = TestPort::ready(&clock)
        .chunk(12_000, ok(60, 0.0, 0.0))
        .chunk(12_200, ok(61, 0.0, 0.0));
    let requests = [(1200, Tare), (12_300, Disconnect)];
    let history = run_script(port, any_storage(), &requests);
    let silent = history.at(11_900);
    assert!(silent.silent && !silent.tare_allowed);
    // Readings alone do not end a tare that the device has not confirmed.
    for at in [12_000, 12_200] {
        assert_eq!(availability(history.at(at)), UNCONFIRMED, "{at}");
    }
}

#[test]
fn lost_port_ends_the_session_during_a_tare() {
    let clock = Cell::new(Duration::ZERO);
    let mut port = TestPort::ready(&clock).chunk(1400, frame(3, "TARING", 0.0, 0.0));
    port.fails_at = Some(ms(1500));
    let (history, recorded) = run_recorded(port, &[(1200, Tare)]);
    let end = history.end();
    assert_eq!(end.phase, Phase::Closed(DisconnectReason::ConnectionLost));
    assert!(end.storage.closed && !end.tare_allowed);
    assert_eq!(end.at, ms(1500));
    assert_eq!(recorded_tares(&recorded), [(1200, "asked"), (1200, "sent")]);
}
