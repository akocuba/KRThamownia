//! Live inputs compared with the replay of the file they were saved to.
#![cfg(test)]

mod common;

use common::TestDirectory;
use hamownia_core::{ByteRange, DisconnectReason, Drivetrain, GearRatio, Meters, Rejection};
use hamownia_infrastructure::arduino_protocol::{FrameError, Message};
use hamownia_infrastructure::recording::{EntryStore, MemoryStore, Recording};
use hamownia_infrastructure::replay::{Replay, replay_session};
use hamownia_infrastructure::session_file::{
    ApplicationInfo, Entry, MeasurementResult, Record, Request, SessionInfo, SessionWriter,
    read_session,
};
use std::time::{Duration, SystemTime};

const READY: &[u8] = b"RPM:0.0;G:0.0;MS:1000;SEQ:4;STATE:OK\r\n";

fn nanos(value: u64) -> Duration {
    Duration::from_nanos(value)
}

fn save_and_replay(store: &MemoryStore) -> Replay {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    let application = ApplicationInfo {
        version: "0.1.0".to_owned(),
        commit: None,
        dirty: None,
        profile: "debug".to_owned(),
    };
    let info = SessionInfo::new(application, SystemTime::now(), None);
    let mut writer = SessionWriter::create(&path, &info).unwrap();
    writer.append(&store.entries, &store.results).unwrap();
    drop(writer);
    replay_session(&read_session(&path).unwrap())
}

#[test]
fn live_decision_uses_the_time_kept_in_the_file() {
    // The exact age is 999.9992 ms, but the file can only tell 1000 ms.
    let mut recording = Recording::new(MemoryStore::default());
    let arm = Request::SetArm(Meters::new(0.5).unwrap());
    recording.request(nanos(0), arm).unwrap().unwrap();
    let gear = Drivetrain::from_ratio(GearRatio::new(13.576).unwrap());
    let gear = Request::SetDrivetrain(gear);
    recording.request(nanos(0), gear).unwrap().unwrap();
    recording.receive(nanos(100_000_900), READY).unwrap();
    let decision = recording.start(nanos(1_100_000_100)).unwrap();
    assert_eq!(decision, Err(Rejection::ReadingTooOld));

    let replay = save_and_replay(recording.store());
    assert_eq!(replay.mismatches(), []);
    assert_eq!(replay.session(), recording.session());
}

#[test]
fn any_division_and_time_gives_the_same_session_after_saving() {
    let extended = [
        b"0.0;G:12.0\r\n".as_slice(),
        READY,
        b"RPM:\xff\x00;G\r\nTARE_OK\r\n",
        b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n",
        b"RPM:3100.0;G:-1000.0;MS:1600;SEQ:7;STATE:OK\r\nRPM:31",
    ]
    .concat();
    let rpm_g = b"3.0;G:0.3\r\nRPM:0.0;G:-0.0\r\nRPM:\xff;G:1.0\r\nRPM:1500.0;G:750.0\r\nRPM:15";
    for stream in [extended.as_slice(), rpm_g] {
        check_random_divisions(stream);
    }
}

fn check_random_divisions(stream: &[u8]) {
    // A fixed linear congruential sequence keeps every run identical.
    let mut state = 20_261_222_u64;
    let mut random = |limit: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % limit
    };
    for _ in 0..200 {
        let mut recording = Recording::new(MemoryStore::default());
        let arm = Request::SetArm(Meters::new(0.5).unwrap());
        recording.request(nanos(0), arm).unwrap().unwrap();
        let gear = Drivetrain::from_ratio(GearRatio::new(13.576).unwrap());
        let gear = Request::SetDrivetrain(gear);
        recording.request(nanos(0), gear).unwrap().unwrap();
        let (mut at, mut rest) = (nanos(0), stream);
        while !rest.is_empty() {
            at += nanos(random(700_000_000));
            let (chunk, next) = rest.split_at((1 + random(40) as usize).min(rest.len()));
            recording.receive(at, chunk).unwrap();
            rest = next;
            let _decision = recording.start(at + nanos(random(1000))).unwrap();
        }
        recording
            .disconnect(at + nanos(1000), DisconnectReason::Requested)
            .unwrap();

        let saved: Vec<u8> = (recording.store().entries.iter())
            .filter_map(|entry| match &entry.record {
                Record::BytesReceived(bytes) => Some(bytes.as_slice()),
                _ => None,
            })
            .flatten()
            .copied()
            .collect();
        assert_eq!(saved, stream);
        let replay = save_and_replay(recording.store());
        assert_eq!(replay.mismatches(), []);
        assert_eq!(replay.session(), recording.session());
    }
}

#[test]
fn received_lines_come_with_their_assessment() {
    let mut recording = Recording::new(MemoryStore::default());
    let lines = recording
        .receive(nanos(5), &[b"boot v1\r\n", READY, b"RPM:1"].concat())
        .unwrap();
    let [unknown, frame] = lines.as_slice() else {
        panic!("{lines:?}");
    };
    assert!(matches!(
        unknown.line.content,
        Err(FrameError::UnexpectedField { .. })
    ));
    assert_eq!(unknown.report, None);
    assert!(matches!(frame.line.content, Ok(Message::Frame(_))));
    assert_eq!(frame.line.source, ByteRange { start: 9, end: 47 });
    assert!(frame.report.is_some());
}

/// Bytes that could not be stored must not influence the session.
#[test]
fn bytes_are_stored_before_they_are_interpreted() {
    struct Full;
    impl EntryStore for Full {
        type Error = &'static str;
        fn store(&mut self, _: Entry) -> Result<(), &'static str> {
            Err("full")
        }
        fn store_result(&mut self, _: MeasurementResult) -> Result<(), &'static str> {
            Err("full")
        }
    }
    let mut recording = Recording::new(Full);
    assert_eq!(recording.receive(nanos(5), READY), Err("full"));
    assert_eq!(recording.session().counts().frames, 0);
}
