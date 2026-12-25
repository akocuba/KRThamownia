//! Session files written, reopened and read from a temporary directory.
#![cfg(test)]

mod common;

use common::TestDirectory;
use hamownia_core::{
    Chain, Command, DeviceCommand, DisconnectReason, Drivetrain, Gear, GearRatio, MIN_SAMPLE_RPM,
    MeasurementStatus, Meters, Rejection,
};
use hamownia_infrastructure::raw_stream::RawCounts;
use hamownia_infrastructure::recording::{MemoryStore, Recording};
use hamownia_infrastructure::replay::replay_session;
use hamownia_infrastructure::session_file::{
    ApplicationInfo, Entry, EntryProblem, MeasurementResult, PortInfo, Record, RecordedSession,
    RecoveryError, Request, ResultSample, SessionFileError, SessionInfo, SessionWriter,
    StartSettings, UsbId, read_session, recover_session,
};
use rusqlite::Connection;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

fn info() -> SessionInfo {
    let application = ApplicationInfo {
        version: "0.1.0".to_owned(),
        commit: None,
        dirty: None,
        profile: "debug".to_owned(),
    };
    SessionInfo::new(application, SystemTime::now(), None)
}

fn entry(at_ms: u64, record: Record) -> Entry {
    Entry {
        at: Duration::from_millis(at_ms),
        record,
    }
}

fn bytes(at_ms: u64, bytes: &[u8]) -> Entry {
    entry(at_ms, Record::BytesReceived(bytes.to_vec()))
}

fn requested(at_ms: u64, request: Request, rejection: Option<Rejection>) -> Entry {
    entry(at_ms, Record::Requested { request, rejection })
}

fn arm(value: f64) -> Meters {
    Meters::new(value).unwrap()
}

/// A Start with the ratio 1 for every known arm.
fn start(arm: Option<Meters>) -> Request {
    Request::Start(StartSettings {
        arm,
        drivetrain: arm.map(|_| direct()),
        min_sample_rpm: MIN_SAMPLE_RPM,
    })
}

/// The ratio 1, with which the torque on the engine is the one on the pump.
fn direct() -> Drivetrain {
    Drivetrain::from_ratio(GearRatio::new(1.0).unwrap())
}

fn sixth_gear() -> Drivetrain {
    Drivetrain::from_gear(Gear::new(6).unwrap(), Chain::default())
}

fn disconnected(at_ms: u64) -> Entry {
    entry(at_ms, Record::Disconnected(DisconnectReason::Requested))
}

/// Writes the entries in one batch and closes the database connection.
fn write(path: &Path, entries: &[Entry]) -> SessionInfo {
    let info = info();
    let mut writer = SessionWriter::create(path, &info).unwrap();
    writer.append(entries, &[]).unwrap();
    info
}

#[test]
fn closed_file_keeps_bytes_settings_and_results() {
    const READY: &[u8] = b"RPM:0.0;G:0.0;MS:1000;SEQ:4;STATE:OK\r\n";
    const FRAME: &[u8] = b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n";
    let entries = [
        bytes(100, b"RPM:\xff\x00;G\r\n"),
        requested(150, start(None), Some(Rejection::ArmNotSet)),
        requested(200, Request::SetArm(arm(0.5)), None),
        requested(200, Request::SetDrivetrain(direct()), None),
        bytes(300, READY),
        requested(400, start(Some(arm(0.5))), None),
        requested(
            450,
            Request::SetArm(arm(0.6)),
            Some(Rejection::MeasurementActive),
        ),
        bytes(500, &FRAME[..20]),
        bytes(510, &FRAME[20..]),
        requested(600, Request::Stop, None),
        bytes(700, b"RPM:12"),
        disconnected(800),
    ];
    let directory = TestDirectory::new();
    let original = directory.file("session.krt");
    let info = write(&original, &entries);

    // A closed session is a single file that keeps its identity under any name.
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    let moved = directory.file("inna nazwa ąę %20#.krt");
    fs::rename(&original, &moved).unwrap();
    let before = fs::read(&moved).unwrap();

    let recorded = read_session(&moved).unwrap();
    assert_eq!(recorded.info, info);
    assert_eq!(recorded.entries[0], entry(0, Record::Connected));
    assert_eq!(recorded.entries[1..], entries);
    assert!(recorded.is_closed());

    let replay = replay_session(&recorded);
    assert_eq!(replay.mismatches(), []);
    let session = replay.session();
    let [measurement] = session.measurements() else {
        panic!("the rejected Start must not create a measurement");
    };
    assert_eq!(measurement.status(), MeasurementStatus::Stopped);
    assert_eq!(measurement.arm(), arm(0.5));
    let [sample] = measurement.samples() else {
        panic!("expected one sample");
    };
    assert_eq!(sample.elapsed, Duration::from_millis(110));
    let torque = sample.reading.calculation.torque.newton_meters();
    assert!((torque - 4.903325).abs() <= 1e-9);
    assert_eq!(session.counts().invalid_lines, 1);

    assert_eq!(read_session(&moved).unwrap(), recorded);
    assert_eq!(fs::read(&moved).unwrap(), before);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn every_kind_of_entry_survives_reopening() {
    let mut entries = vec![
        bytes(0, &(0..=255).collect::<Vec<u8>>()),
        // A value without an exact decimal form and a time with single microseconds.
        requested(1, Request::SetArm(arm(0.1 + 0.2)), None),
        Entry {
            at: Duration::from_micros(1_234_567),
            record: Record::BytesReceived(b"\n".to_vec()),
        },
    ];
    for rejection in [
        None,
        Some(Rejection::NotConnected),
        Some(Rejection::MeasurementActive),
        Some(Rejection::NoActiveMeasurement),
        Some(Rejection::ArmNotSet),
        Some(Rejection::DrivetrainNotSet),
        Some(Rejection::AwaitingConfirmation),
        Some(Rejection::NoFreshReading),
        Some(Rejection::ReadingTooOld),
    ] {
        // Without a gear only a rejected Start can be written.
        if rejection.is_some() {
            entries.push(requested(2000, start(None), rejection));
        }
        for request in [
            start(Some(arm(0.5))),
            Request::SetDrivetrain(sixth_gear()),
            Request::Stop,
            Request::Tare,
            Request::ResetRpm,
        ] {
            entries.push(requested(2000, request, rejection));
        }
    }
    for command in [DeviceCommand::Tare, DeviceCommand::ResetRpm] {
        for succeeded in [true, false] {
            entries.push(entry(3000, Record::CommandSent { command, succeeded }));
        }
    }
    for reason in [
        DisconnectReason::Requested,
        DisconnectReason::ConnectionLost,
    ] {
        let directory = TestDirectory::new();
        let path = directory.file("session.krt");
        entries.push(entry(4000, Record::Disconnected(reason)));
        write(&path, &entries);
        assert_eq!(read_session(&path).unwrap().entries[1..], entries);
        entries.pop();
    }
}

#[test]
fn file_without_disconnection_is_readable_but_not_closed() {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let entries = [requested(10, Request::SetArm(arm(0.5)), None)];
    write(&path, &entries);
    let before = fs::read(&path).unwrap();
    let recorded = read_session(&path).unwrap();
    assert!(!recorded.is_closed());
    assert_eq!(recorded.entries[1..], entries);
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn build_and_port_in_the_metadata_are_optional_and_preserved() {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    assert_eq!((info().application.commit, info().port), (None, None));
    let mut info = info();
    info.application.commit = Some("740a12b".to_owned());
    info.application.dirty = Some(true);
    info.port = Some(PortInfo {
        name: "COM3".to_owned(),
        baud_rate: 115_200,
        dtr: true,
        usb_id: Some(UsbId {
            vendor: 0x2341,
            product: 0x0043,
        }),
    });
    SessionWriter::create(&path, &info).unwrap();
    assert_eq!(read_session(&path).unwrap().info, info);
    let usb_id: String = Connection::open(&path)
        .unwrap()
        .query_row("SELECT usb_id FROM session", [], |row| row.get(0))
        .unwrap();
    assert_eq!(usb_id, "2341:0043");
}

#[test]
fn interrupted_write_changes_neither_the_file_nor_its_journal() {
    let directory = TestDirectory::new();
    let source = directory.file("source.krt");
    let chunk = bytes(1, &[b'x'; 4000]);
    write(&source, &vec![chunk; 50]);

    // A small cache forces uncommitted pages into the file, as in a crash.
    let connection = Connection::open(&source).unwrap();
    connection
        .execute_batch("PRAGMA cache_size = 2; BEGIN; UPDATE events SET at_us = 7;")
        .unwrap();
    let journal = directory.file("source.krt-journal");

    let read_copy = |name: &str, content: Vec<u8>| {
        let copy = directory.file(name);
        let copy_journal = directory.file(&format!("{name}-journal"));
        fs::write(&copy, &content).unwrap();
        fs::copy(&journal, &copy_journal).unwrap();
        let journal_before = fs::read(&copy_journal).unwrap();
        let result = read_session(&copy);
        assert!(fs::read(&copy).unwrap() == content, "{name} changed");
        assert!(
            fs::read(&copy_journal).unwrap() == journal_before,
            "journal of {name} changed"
        );
        result
    };
    let result = read_copy("copy.krt", fs::read(&source).unwrap());
    assert!(
        matches!(result, Err(SessionFileError::NeedsRecovery)),
        "{result:?}"
    );
    // Interrupted before the first page reached the file.
    let result = read_copy("empty.krt", Vec::new());
    assert!(
        matches!(result, Err(SessionFileError::NotASession)),
        "{result:?}"
    );
}

/// The file was recorded once by the commit 2373c90, before the gear ratio was
/// known. Never create it again.
#[test]
fn measurement_from_schema_2_keeps_its_exact_result() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/schema-2.krt");
    let before = fs::read(&path).unwrap();
    let session = read_session(&path).unwrap();
    assert_eq!(session.info.algorithm_version, 1);
    let replay = replay_session(&session);
    assert_eq!(replay.mismatches(), []);
    let replayed: Vec<_> = replay.results().map(|(_, result)| result).collect();
    // Equal without the tolerance of `matches`.
    assert_eq!(session.results, replayed);
    let samples = session.results[0].samples.iter();
    let samples: Vec<_> = samples
        .map(|sample| (sample.rpm, sample.load, sample.torque, sample.power))
        .collect();
    assert_eq!(
        samples,
        [
            (3000.0, -7500.0, 44.129925, 18.849544386701787),
            (9000.0, -5000.0, 29.41995, 37.699088773403574),
            (12000.0, 2500.5, 14.712916994999999, 25.1377523941055),
        ]
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

/// As if the program had been killed in the measurement, before its result.
#[test]
fn interrupted_measurement_from_schema_2_keeps_its_numbers() {
    let directory = TestDirectory::new();
    let recorded = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/schema-2.krt");
    let [cut, copy, restored] =
        ["cut.krt", "copy.krt", "restored.krt"].map(|name| directory.file(name));
    fs::copy(&recorded, &cut).unwrap();
    change(
        &cut,
        "DELETE FROM events WHERE number > 8; DELETE FROM measurements; DELETE FROM samples;",
    );
    // Real output of the sketch without 12 edges and one conversion, then a
    // damaged line and an unfinished one.
    let raw = [
        "P0048-002735CC+452-52+32-3336+452-52+32-3336+448-52+32*02",
        "W00190027AC44 -308333*BF",
        "P0060-00279088+448-52+32-3336+452-52+32-3336+452-52+32*EF",
        "W001B002ABB0C -308333*DD",
        "P0138-002AC110+452-52+32-3336+452-52+32-3336+448-52+32*D0",
        "W001C",
    ]
    .join("\r\n");
    let connection = Connection::open(&cut).unwrap();
    let sql = "UPDATE events SET bytes = ?1 WHERE number = 8";
    assert_eq!(connection.execute(sql, [raw.as_bytes()]).unwrap(), 1);
    drop(connection);
    let before = fs::read(&cut).unwrap();

    assert!(!recover_session(&cut, &copy).unwrap().rolled_back);
    for path in [&cut, &copy] {
        check_interrupted(&read_session(path).unwrap());
    }
    // The beginning of a journal left by a transaction that never ended.
    let mut journal = vec![0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];
    journal.resize(512, 0);
    fs::write(directory.file("cut.krt-journal"), journal).unwrap();
    let result = read_session(&cut);
    assert!(
        matches!(result, Err(SessionFileError::NeedsRecovery)),
        "{result:?}"
    );
    let recovered = recover_session(&cut, &restored).unwrap();
    assert!(recovered.rolled_back);
    check_interrupted(&recovered.session);
    assert_eq!(fs::read(&cut).unwrap(), before);
}

/// The program of the commit 2373c90 gives the same numbers.
fn check_interrupted(session: &RecordedSession) {
    assert!(!session.is_closed());
    assert_eq!(
        (session.entries.len(), session.info.algorithm_version),
        (8, 1)
    );
    assert_eq!(session.results, []);
    let replay = replay_session(session);
    assert_eq!(replay.mismatches(), []);
    let [measurement] = replay.session().measurements() else {
        panic!("{:?}", replay.session().measurements());
    };
    assert_eq!(measurement.status(), MeasurementStatus::Active);
    assert_eq!(measurement.drivetrain(), None);
    let (_, result) = replay.results().next().unwrap();
    let numbers = |sample: &ResultSample| (sample.rpm, sample.load, sample.torque, sample.power);
    let samples: Vec<_> = result.samples.iter().map(numbers).collect();
    let expected = [
        (3000.0, -7500.0, 44.129925, 18.849544386701787),
        (9000.0, -5000.0, 29.41995, 37.699088773403574),
    ];
    assert_eq!(samples, expected);
    assert_eq!(result.max_torque.as_ref().map(numbers), Some(expected[0]));
    assert_eq!(result.max_power.as_ref().map(numbers), Some(expected[1]));
    let expected = RawCounts {
        edges: 24,
        lost_edges: 12,
        loads: 2,
        lost_loads: 1,
        zeros: 0,
        damaged_lines: 1,
    };
    assert_eq!(replay.raw_counts(), expected);
    assert!(replay.unfinished_line().is_some());
}

/// The file was recorded once by the released form of schema 1. Never create it
/// again: recordings from the stand cannot be repeated either.
#[test]
fn recording_from_schema_1_stays_readable() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/schema-1.krt");
    let before = fs::read(&path).unwrap();
    let session = read_session(&path).unwrap();

    let info = &session.info;
    assert_eq!(info.id.to_string(), "83e701db-3807-46ee-95ed-0992c1cb7c47");
    assert_eq!(info.started_at_unix_ms, 1_797_966_930_071);
    assert_eq!(info.algorithm_version, 1);
    let application = ApplicationInfo {
        version: "0.1.0".to_owned(),
        commit: Some("f9f9fb038f2250f0a52d166fe4ea81931ab4c947".to_owned()),
        dirty: Some(false),
        profile: "release".to_owned(),
    };
    assert_eq!(info.application, application);
    let port = PortInfo {
        name: "COM-TEST".to_owned(),
        baud_rate: 115_200,
        dtr: true,
        usb_id: Some(UsbId {
            vendor: 0x1A86,
            product: 0x7523,
        }),
    };
    assert_eq!(info.port, Some(port));

    let at = |number: usize| {
        let entry = &session.entries[number - 1];
        (entry.at.as_micros(), entry.record.clone())
    };
    let received = |bytes: &[u8]| Record::BytesReceived(bytes.to_vec());
    assert_eq!(session.entries.len(), 35);
    assert_eq!(at(1), (0, Record::Connected));
    assert_eq!(at(2), (15_183, received(b"0.3;SEQ:300;STATE:OK\r\n")));
    let tare = requested(0, Request::Tare, None).record;
    assert_eq!(at(16), (3_900_184, tare));
    let sent = Record::CommandSent {
        command: DeviceCommand::Tare,
        succeeded: true,
    };
    assert_eq!(at(17), (3_900_285, sent));
    let broken = received(b"RPM:15\xFF0;G:750.0;MS:1\r\n");
    assert_eq!(at(32), (6_500_408, broken));
    assert_eq!(at(34), (6_700_414, received(b"RPM:1500.0;G:75")));
    let end = Record::Disconnected(DisconnectReason::Requested);
    assert_eq!(at(35), (8_008_064, end));

    assert_eq!(session.results, []);
    let replay = replay_session(&session);
    assert_eq!(replay.mismatches(), []);
    let counts = replay.session().counts();
    assert_eq!((counts.frames, counts.invalid_lines), (26, 2));
    assert_eq!(replay.unfinished_line().map(|line| line.end), Some(1168));
    assert!(fs::read(&path).unwrap() == before, "the file changed");
}

#[test]
fn recovery_rolls_back_only_the_copy() {
    let directory = TestDirectory::new();
    let recorded = directory.file("recorded.krt");
    write(&recorded, &vec![bytes(1, &[b'x'; 4000]); 50]);
    let expected = read_session(&recorded).unwrap();
    // A small cache forces uncommitted pages into the file, as in a crash.
    let connection = Connection::open(&recorded).unwrap();
    connection
        .execute_batch("PRAGMA cache_size = 2; BEGIN; UPDATE events SET at_us = 7;")
        .unwrap();
    let [source, journal] = ["a.krt", "a.krt-journal"].map(|name| directory.file(name));
    fs::write(&source, fs::read(&recorded).unwrap()).unwrap();
    fs::copy(directory.file("recorded.krt-journal"), &journal).unwrap();
    let before = [&source, &journal].map(|path| fs::read(path).unwrap());

    let target = directory.file("b.krt");
    let recovered = recover_session(&source, &target).unwrap();
    assert!(recovered.rolled_back);
    assert_eq!(recovered.session, expected);
    assert_eq!(read_session(&target).unwrap(), expected);
    assert!([&source, &journal].map(|path| fs::read(path).unwrap()) == before);
    drop(connection);
    let mut files: Vec<_> = fs::read_dir(&directory.0)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(files, ["a.krt", "a.krt-journal", "b.krt", "recorded.krt"]);
}

#[test]
fn recovery_copies_a_file_that_is_still_being_recorded() {
    let directory = TestDirectory::new();
    let [source, target] = ["a.krt", "b.krt"].map(|name| directory.file(name));
    let mut writer = SessionWriter::create(&source, &info()).unwrap();
    writer.append(&[bytes(1, b"first")], &[]).unwrap();
    let recovered = recover_session(&source, &target).unwrap();
    assert!(!recovered.rolled_back);
    assert_eq!(recovered.session.entries.len(), 2);
    writer.append(&[bytes(2, b"second")], &[]).unwrap();
    assert_eq!(read_session(&source).unwrap().entries.len(), 3);
    assert_eq!(read_session(&target).unwrap().entries.len(), 2);
}

#[test]
fn failed_recovery_replaces_and_leaves_nothing() {
    let directory = TestDirectory::new();
    let [source, target] = ["a.krt", "b.krt"].map(|name| directory.file(name));
    write(&source, &[bytes(1, b"data")]);
    for name in ["b.krt", "b.krt-journal", "b.krt.partial"] {
        let existing = directory.file(name);
        fs::write(&existing, "other").unwrap();
        let result = recover_session(&source, &target);
        assert!(
            matches!(&result, Err(RecoveryError::Exists(path)) if *path == existing),
            "{result:?}"
        );
        assert_eq!(fs::read(&existing).unwrap(), b"other");
        fs::remove_file(&existing).unwrap();
    }
    change(&source, "UPDATE events SET number = 5 WHERE number = 2");
    let result = recover_session(&source, &target);
    assert!(
        matches!(
            result,
            Err(RecoveryError::Source(SessionFileError::InvalidEntry { .. }))
        ),
        "{result:?}"
    );
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn unreadable_files_are_told_apart() {
    let directory = TestDirectory::new();
    let missing = directory.file("missing.krt");
    assert!(
        matches!(read_session(&missing), Err(SessionFileError::File(error))
            if error.kind() == std::io::ErrorKind::NotFound)
    );
    assert!(!missing.exists());

    for (name, content) in [("empty.krt", &b""[..]), ("text.krt", &[b'x'; 200])] {
        let path = directory.file(name);
        fs::write(&path, content).unwrap();
        let result = read_session(&path);
        assert!(
            matches!(result, Err(SessionFileError::NotASession)),
            "{name}: {result:?}"
        );
    }

    for version in [0, 1, 7] {
        let path = directory.file(&format!("foreign{version}.krt"));
        change(
            &path,
            &format!("CREATE TABLE notes (text); PRAGMA user_version = {version}"),
        );
        let result = read_session(&path);
        assert!(
            matches!(result, Err(SessionFileError::NotASession)),
            "user_version {version}: {result:?}"
        );
    }

    let newer = directory.file("newer.krt");
    write(&newer, &[]);
    change(&newer, "PRAGMA user_version = 4");
    let before = fs::read(&newer).unwrap();
    assert!(matches!(
        read_session(&newer),
        Err(SessionFileError::UnsupportedSchema { found: 4 })
    ));
    assert_eq!(fs::read(&newer).unwrap(), before);
}

#[test]
fn existing_file_is_never_replaced() {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    fs::write(&path, b"precious").unwrap();
    assert!(matches!(
        SessionWriter::create(&path, &info()),
        Err(SessionFileError::File(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"precious");
}

#[test]
fn rejected_batch_leaves_no_trace_and_writing_continues() {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let mut writer = SessionWriter::create(&path, &info()).unwrap();
    let result = writer.append(&[bytes(20, b"abc"), bytes(10, b"earlier")], &[]);
    assert!(matches!(
        result,
        Err(SessionFileError::InvalidEntry {
            number: 3,
            problem: EntryProblem::TimeDecreased
        })
    ));
    let valid = [bytes(5, b"de"), bytes(5, b"f"), disconnected(5)];
    writer.append(&valid, &[]).unwrap();
    drop(writer);
    assert_eq!(read_session(&path).unwrap().entries[1..], valid);
}

/// Two measurements with one sample each.
fn two_results() -> [MeasurementResult; 2] {
    let mut recording = Recording::new(MemoryStore::default());
    let at = Duration::from_millis;
    let set_arm = Request::SetArm(arm(0.5));
    recording.request(at(0), set_arm).unwrap().unwrap();
    let set_gear = Request::SetDrivetrain(direct());
    recording.request(at(0), set_gear).unwrap().unwrap();
    for (time, sequence) in [(100, 1), (400, 2)] {
        let frame = format!("RPM:3000.0;G:-1000.0;MS:{time};SEQ:{sequence};STATE:OK\r\n");
        recording.receive(at(time), frame.as_bytes()).unwrap();
        recording.start(at(time + 50)).unwrap().unwrap();
        let next = format!(
            "RPM:3000.0;G:-1000.0;MS:{};SEQ:{};STATE:OK\r\n",
            time + 100,
            sequence + 1
        );
        recording.receive(at(time + 100), next.as_bytes()).unwrap();
        let stop = Request::Stop;
        recording.request(at(time + 150), stop).unwrap().unwrap();
    }
    recording.into_store().results.try_into().unwrap()
}

#[test]
fn unsaved_result_takes_its_whole_batch_along() {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let mut writer = SessionWriter::create(&path, &info()).unwrap();
    let [first, second] = two_results();
    writer
        .append(&[bytes(1, b"a")], std::slice::from_ref(&first))
        .unwrap();
    let mut active = second.clone();
    active.ended_at = None;
    // The first result is repeated and the other one belongs to no ended measurement.
    for rejected in [&first, &active] {
        let result = writer.append(&[bytes(2, b"b")], &[second.clone(), rejected.clone()]);
        assert!(result.is_err());
    }
    let recorded = read_session(&path).unwrap();
    assert_eq!(recorded.entries[1..], [bytes(1, b"a")]);
    assert_eq!(recorded.results, [first]);
}

#[test]
fn damaged_result_is_reported_with_its_start() {
    let directory = TestDirectory::new();
    let results = two_results();
    let start = results[0].start_event;
    for (index, sql) in [
        "UPDATE measurements SET status = 'active'",
        "UPDATE measurements SET frames = -1",
        "UPDATE measurements SET max_torque_sample = 3",
        "UPDATE measurements SET max_power_sample = 0",
        "UPDATE measurements SET max_power_sample = NULL",
        "UPDATE samples SET stream_start = -1",
        "DELETE FROM samples",
    ]
    .into_iter()
    .enumerate()
    {
        let path = directory.file(&format!("{index}.krt"));
        let mut writer = SessionWriter::create(&path, &info()).unwrap();
        writer.append(&[], &results).unwrap();
        drop(writer);
        change(&path, sql);
        let result = read_session(&path);
        assert!(
            matches!(result, Err(SessionFileError::InvalidResult { start_event }) if start_event == start),
            "{sql}: {result:?}"
        );
    }
}

#[test]
fn writer_rejects_entries_that_break_the_session_order() {
    let directory = TestDirectory::new();
    let nanosecond = Entry {
        at: Duration::from_nanos(1),
        record: Record::BytesReceived(Vec::new()),
    };
    for (index, (entries, problem)) in [
        (
            vec![entry(1, Record::Connected)],
            EntryProblem::RepeatedConnection,
        ),
        (
            vec![disconnected(1), bytes(2, b"x")],
            EntryProblem::AfterDisconnection,
        ),
        (vec![nanosecond], EntryProblem::UnsupportedTime),
        (
            vec![Entry {
                at: Duration::MAX - Duration::from_nanos(999_999_999),
                record: Record::BytesReceived(Vec::new()),
            }],
            EntryProblem::UnsupportedTime,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let path = directory.file(&format!("{index}.krt"));
        let mut writer = SessionWriter::create(&path, &info()).unwrap();
        let result = writer.append(&entries, &[]);
        assert!(
            matches!(result, Err(SessionFileError::InvalidEntry { problem: found, .. })
                if found == problem),
            "expected {problem:?}, got {result:?}"
        );
    }
}

#[test]
fn damaged_entries_are_reported_with_their_number() {
    use EntryProblem::{
        InvalidValues, MissingConnection, NumberGap, TimeDecreased, UnsupportedTime,
    };
    let directory = TestDirectory::new();
    // Entry 1 is the connection added by the writer.
    let entries = [
        requested(1, Request::SetArm(arm(0.5)), None),
        bytes(2, b"abc"),
        bytes(3, b"def"),
        disconnected(4),
    ];
    for (index, (sql, number, problem)) in [
        ("DELETE FROM events WHERE number = 3", 3, NumberGap),
        ("DELETE FROM events", 1, MissingConnection),
        (
            "UPDATE events SET kind = 'stop' WHERE number = 1",
            1,
            MissingConnection,
        ),
        (
            "UPDATE events SET at_us = 0 WHERE number = 4",
            4,
            TimeDecreased,
        ),
        (
            "UPDATE events SET at_us = -1 WHERE number = 2",
            2,
            UnsupportedTime,
        ),
        (
            "UPDATE events SET arm_m = 0 WHERE number = 2",
            2,
            InvalidValues,
        ),
        (
            "UPDATE events SET arm_m = NULL WHERE number = 2",
            2,
            InvalidValues,
        ),
        (
            "UPDATE events SET rejection = 'x' WHERE number = 2",
            2,
            InvalidValues,
        ),
        (
            "UPDATE events SET bytes = x'61' WHERE number = 3",
            4,
            InvalidValues,
        ),
        (
            "UPDATE events SET rejection = 'arm_not_set' WHERE number = 3",
            3,
            InvalidValues,
        ),
        (
            "UPDATE events SET kind = 'x' WHERE number = 4",
            4,
            InvalidValues,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let path = directory.file(&format!("{index}.krt"));
        write(&path, &entries);
        change(&path, sql);
        let result = read_session(&path);
        assert!(
            matches!(result, Err(SessionFileError::InvalidEntry { number: n, problem: p })
                if (n, p) == (number, problem)),
            "{sql}: {result:?}"
        );
    }
}

/// A session in which every accepted Start has the given gear.
fn with_gears(gears: &[Drivetrain]) -> MemoryStore {
    let mut recording = Recording::new(MemoryStore::default());
    let at = Duration::from_millis;
    let set_arm = Request::SetArm(arm(0.6));
    recording.request(at(0), set_arm).unwrap().unwrap();
    for (gear, sequence) in gears.iter().zip([1, 3, 5]) {
        let frame = |sequence: u64| {
            let ms = 200 * sequence;
            format!("RPM:9000.0;G:-5000.0;MS:{ms};SEQ:{sequence};STATE:OK\r\n")
        };
        let time = 200 * sequence;
        let request = Request::SetDrivetrain(*gear);
        recording.request(at(time), request).unwrap().unwrap();
        recording
            .receive(at(time), frame(sequence).as_bytes())
            .unwrap();
        recording.start(at(time + 10)).unwrap().unwrap();
        recording
            .receive(at(time + 200), frame(sequence + 1).as_bytes())
            .unwrap();
        let stop = Request::Stop;
        recording.request(at(time + 210), stop).unwrap().unwrap();
    }
    recording.into_store()
}

/// The recorded ratio decides also when it is not the one of the recorded teeth,
/// as after a correction of the teeth known to the program.
#[test]
fn every_measurement_keeps_its_gear_chain_and_ratio() {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let gear = Gear::new(5).unwrap();
    let chain = Chain::new(15, 50).unwrap();
    let old_ratio = GearRatio::new(11.5).unwrap();
    let gears = [
        sixth_gear(),
        Drivetrain::recorded(gear, chain, old_ratio),
        Drivetrain::from_ratio(GearRatio::new(13.2).unwrap()),
    ];
    let store = with_gears(&gears);
    let mut writer = SessionWriter::create(&path, &info()).unwrap();
    writer.append(&store.entries, &store.results).unwrap();
    drop(writer);

    let recorded = read_session(&path).unwrap();
    assert_eq!(recorded.info.algorithm_version, 2);
    assert_eq!(recorded.entries[1..], store.entries);
    let replay = replay_session(&recorded);
    assert_eq!((replay.algorithm(), replay.mismatches()), (2, &[][..]));
    let replayed: Vec<_> = replay.results().map(|(_, result)| result).collect();
    assert_eq!(replayed, recorded.results);
    let kept = replay.session().measurements().iter();
    let kept: Vec<_> = kept.map(|one| one.drivetrain().unwrap()).collect();
    assert_eq!(kept, gears);
    for (result, gear) in recorded.results.iter().zip(gears) {
        assert_eq!(recorded.drivetrain_of(result), Some(gear));
        let torque = 0.6 * 5.0 * 9.80665 / gear.ratio().value();
        let power = torque * 9000.0 / 7023.5;
        let sample = result.samples[0];
        assert!((sample.torque - torque).abs() <= 1e-9, "{sample:?}");
        assert!((sample.power - power).abs() <= 1e-3, "{sample:?}");
    }

    let columns: (i64, i64, i64, f64) = Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT gear, chain_engine_teeth, chain_pump_teeth, gear_ratio FROM events
             WHERE kind = 'start' ORDER BY number LIMIT 1 OFFSET 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(columns, (5, 15, 50, 11.5));
}

/// Such a file must never give the power without the gear, 37.70 KM.
#[test]
fn accepted_start_without_a_ratio_is_an_error() {
    let missing = |error| match error {
        SessionFileError::InvalidEntry {
            number,
            problem: EntryProblem::MissingRatio,
        } => number,
        other => panic!("{other:?}"),
    };
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let store = with_gears(&[sixth_gear()]);
    let mut writer = SessionWriter::create(&path, &info()).unwrap();
    writer.append(&store.entries, &store.results).unwrap();
    drop(writer);
    let start = "WHERE kind = 'start'";
    let nothing = "gear = NULL, chain_engine_teeth = NULL, chain_pump_teeth = NULL";
    change(
        &path,
        &format!("UPDATE events SET {nothing}, gear_ratio = NULL {start}"),
    );
    assert_eq!(missing(read_session(&path).unwrap_err()), 5);
    // Not even when the file claims to follow the rules without a gear.
    change(&path, "UPDATE session SET algorithm_version = 1");
    let result = read_session(&path);
    assert!(matches!(result, Err(SessionFileError::InvalidMetadata)));

    let path = directory.file("written.krt");
    let mut writer = SessionWriter::create(&path, &info()).unwrap();
    let entries = [
        bytes(1, b"a"),
        requested(
            2,
            Request::Start(StartSettings {
                arm: Some(arm(0.5)),
                drivetrain: None,
                min_sample_rpm: MIN_SAMPLE_RPM,
            }),
            None,
        ),
    ];
    assert_eq!(missing(writer.append(&entries, &[]).unwrap_err()), 3);
}

#[test]
fn damaged_gear_is_reported() {
    let directory = TestDirectory::new();
    let entries = [requested(1, Request::SetDrivetrain(sixth_gear()), None)];
    for (index, change_to) in [
        "gear = 0",
        "gear = 7",
        "gear = 262",
        "gear = NULL",
        "chain_engine_teeth = 4",
        "chain_pump_teeth = NULL",
        "gear_ratio = 0",
        "gear_ratio = -13.6",
        "gear_ratio = NULL",
        "arm_m = 0.5",
    ]
    .into_iter()
    .enumerate()
    {
        let path = directory.file(&format!("{index}.krt"));
        write(&path, &entries);
        change(
            &path,
            &format!("UPDATE events SET {change_to} WHERE number = 2"),
        );
        let result = read_session(&path);
        assert!(
            matches!(
                result,
                Err(SessionFileError::InvalidEntry {
                    number: 2,
                    problem: EntryProblem::InvalidValues
                })
            ),
            "{change_to}: {result:?}"
        );
    }
}

#[test]
fn damaged_metadata_is_reported() {
    let directory = TestDirectory::new();
    for (index, sql) in [
        "DELETE FROM session",
        "UPDATE session SET session_id = 'x'",
        "UPDATE session SET algorithm_version = -1",
        "UPDATE session SET started_at_unix_ms = -1",
        "UPDATE session SET application_dirty = 2",
        "UPDATE session SET port_name = 'COM3'",
        "UPDATE session SET usb_id = '2341:0043'",
        "UPDATE session SET port_name = 'COM3', baud_rate = 115200, dtr = 1, usb_id = '2341:43'",
    ]
    .into_iter()
    .enumerate()
    {
        let path = directory.file(&format!("{index}.krt"));
        write(&path, &[]);
        change(&path, sql);
        let result = read_session(&path);
        assert!(
            matches!(result, Err(SessionFileError::InvalidMetadata)),
            "{sql}: {result:?}"
        );
    }
}

#[test]
fn replayed_command_matches_the_recorded_request() {
    assert_eq!(start(None).command(), Command::Start);
    assert_eq!(
        Request::SetArm(arm(0.5)).command(),
        Command::SetArm(arm(0.5))
    );
    assert_eq!(
        Request::SetDrivetrain(sixth_gear()).command(),
        Command::SetDrivetrain(sixth_gear())
    );
    assert_eq!(Request::Stop.command(), Command::Stop);
    assert_eq!(Request::Tare.command(), Command::Tare);
    assert_eq!(Request::ResetRpm.command(), Command::ResetRpm);
}

fn change(path: &Path, sql: &str) {
    Connection::open(path).unwrap().execute_batch(sql).unwrap();
}

/// The offset depends on the computer, so only its form and rounding are certain.
#[test]
fn local_start_can_be_a_part_of_a_file_name() {
    let start = |unix_ms| {
        let started_at = std::time::UNIX_EPOCH + Duration::from_millis(unix_ms);
        let application = ApplicationInfo {
            version: "1".to_owned(),
            commit: None,
            dirty: None,
            profile: "test".to_owned(),
        };
        let info = SessionInfo::new(application, started_at, None);
        info.local_start().unwrap()
    };
    // 2026-12-23 13:44:12.999 UTC. No time zone changes the seconds.
    let text = start(1_798_033_452_999);
    assert_eq!(text.len(), 19, "{text}");
    assert!(
        text.starts_with("2026-12-2") && text.ends_with("-12"),
        "{text}"
    );
    assert!(text.chars().all(|c| c.is_ascii_digit() || " -".contains(c)));
}
