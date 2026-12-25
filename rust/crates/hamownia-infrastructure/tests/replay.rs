//! Recorded sessions repeated without a device.
#![cfg(test)]

mod common;
mod scenarios;

use common::TestDirectory;
use hamownia_core::{
    ALGORITHM_VERSION, ByteRange, Chain, DeviceCommand, DisconnectReason, Drivetrain,
    FrameDecision, Gear, MIN_SAMPLE_RPM, MeasurementStatus, Meters, Rejection, Rpm, SkippedCounts,
    StreamCounts,
};
use hamownia_infrastructure::arduino_protocol::{FrameDecoder, Message};
use hamownia_infrastructure::replay::{Mismatch, Replay, replay_session};
use hamownia_infrastructure::session_file::{
    MeasurementResult, Record, RecordedSession, Request, StartSettings, read_session,
};
use scenarios::Scenario;
use std::collections::BTreeSet;
use std::fs;
use std::thread;
use std::time::Duration;

const READY: &[u8] = b"RPM:0.0;G:0.0;MS:1000;SEQ:4;STATE:OK\r\n";

/// Saves the scenario and reads it back.
fn reopen(scenario: &Scenario) -> RecordedSession {
    let directory = TestDirectory::new();
    let path = directory.file("session.krt");
    scenario.write(&path).unwrap();
    read_session(&path).unwrap()
}

fn meters(value: f64) -> Meters {
    Meters::new(value).unwrap()
}

fn decisions(replay: &Replay) -> Vec<FrameDecision> {
    let reports = replay.lines().iter().filter_map(|line| line.report);
    reports.map(|report| report.decision).collect()
}

/// Changes the recorded settings of the first Start.
fn change_start(recorded: &mut RecordedSession, change: impl FnOnce(&mut StartSettings)) {
    let settings = recorded.entries.iter_mut().find_map(|entry| {
        if let Record::Requested {
            request: Request::Start(settings),
            ..
        } = &mut entry.record
        {
            Some(settings)
        } else {
            None
        }
    });
    change(settings.unwrap());
}

#[test]
fn every_scenario_gives_the_live_results_at_any_pace_and_keeps_the_file() {
    let directory = TestDirectory::new();
    for scenario in scenarios::all().unwrap() {
        let name = scenario.name;
        let path = directory.file(name);
        scenario.write(&path).unwrap();
        let before = fs::read(&path).unwrap();

        let fast = replay_session(&read_session(&path).unwrap());
        let recorded = read_session(&path).unwrap();
        let mut slow = Replay::new(recorded.info.algorithm_version);
        for entry in &recorded.entries {
            thread::sleep(Duration::from_millis(2));
            slow.apply(entry);
        }

        assert_eq!(fast, slow, "{name}");
        assert_eq!(*fast.session(), *scenario.live(), "{name}");
        assert_eq!(fast.mismatches(), [], "{name}");
        assert_eq!(recorded.results, scenario.results(), "{name}");
        let ended = (scenario.live().measurements().iter())
            .filter(|measurement| measurement.status() != MeasurementStatus::Active);
        assert_eq!(recorded.results.len(), ended.count(), "{name}");
        for (measurement, replayed) in fast.results() {
            let original = recorded.result_of(&replayed);
            assert_eq!(
                original.is_none(),
                measurement.status() == MeasurementStatus::Active
            );
            assert!(
                original.is_none_or(|original| original.matches(&replayed)),
                "{name}"
            );
        }
        assert_eq!(fs::read(&path).unwrap(), before, "{name}");
    }
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 4);
}

#[test]
fn typical_session_takes_maxima_from_different_samples() {
    let replay = replay_session(&reopen(&scenarios::typical().unwrap()));
    assert_eq!(
        decisions(&replay),
        [
            FrameDecision::OutsideMeasurement,
            FrameDecision::BelowThreshold,
            FrameDecision::Sampled,
            FrameDecision::Sampled,
            FrameDecision::OutsideMeasurement,
        ]
    );
    let [measurement] = replay.session().measurements() else {
        panic!("expected one measurement");
    };
    assert_eq!(measurement.status(), MeasurementStatus::Stopped);
    let torque = measurement.max_torque().unwrap();
    assert_eq!((torque.sequence, torque.reading.rpm.value()), (6, 300.0));
    let power = measurement.max_power().unwrap();
    assert_eq!((power.sequence, power.reading.rpm.value()), (7, 3000.0));
    let newton_meters = torque.reading.calculation.torque.newton_meters();
    assert!((newton_meters - 24.516625).abs() <= 1e-9);
    assert_eq!(
        [torque.elapsed, power.elapsed].map(|elapsed| elapsed.as_millis()),
        [300, 500]
    );
}

#[test]
fn legacy_session_has_readings_and_a_rejected_start_only() {
    let recorded = reopen(&scenarios::legacy().unwrap());
    let replay = replay_session(&recorded);
    assert_eq!(replay.session().counts().legacy_readings, 3);
    assert_eq!(replay.session().measurements(), []);
    assert!(recorded.entries.iter().any(|entry| matches!(
        entry.record,
        Record::Requested {
            request: Request::Start(_),
            rejection: Some(Rejection::NoFreshReading),
        }
    )));
}

#[test]
fn disturbed_session_keeps_every_disturbance_visible() {
    let recorded = reopen(&scenarios::disturbed().unwrap());
    let replay = replay_session(&recorded);
    let rejections: Vec<Rejection> = recorded
        .entries
        .iter()
        .filter_map(|entry| match entry.record {
            Record::Requested { rejection, .. } => rejection,
            _ => None,
        })
        .collect();
    assert_eq!(
        rejections,
        [
            Rejection::AwaitingConfirmation,
            Rejection::NoFreshReading,
            Rejection::MeasurementActive,
        ]
    );

    let [restarted, lost] = replay.session().measurements() else {
        panic!("expected two measurements");
    };
    assert_eq!(restarted.status(), MeasurementStatus::DeviceRestarted);
    assert_eq!(
        restarted
            .samples()
            .iter()
            .map(|s| s.sequence)
            .collect::<Vec<_>>(),
        [3, 6]
    );
    // SEQ 4 was damaged and SEQ 5 never arrived.
    assert_eq!(
        *restarted.counts(),
        StreamCounts {
            frames: 6,
            legacy_readings: 1,
            invalid_lines: 1,
            repeated: 1,
            conflicting: 1,
            missing: 2,
        }
    );
    assert_eq!(
        *restarted.skipped(),
        SkippedCounts {
            load_unavailable: 1,
            ..SkippedCounts::default()
        }
    );
    assert_eq!(lost.status(), MeasurementStatus::ConnectionLost);
    assert_eq!(lost.samples().len(), 1);
    let unfinished = replay.unfinished_line().unwrap();
    assert_eq!(unfinished.end - unfinished.start, 16);
}

#[test]
fn requested_disconnection_stops_the_active_measurement() {
    let mut scenario = Scenario::with_arm("requested", 0.5).unwrap();
    scenario.receive(100, READY);
    scenario.start(200);
    scenario.receive(300, b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n");
    scenario.disconnect(400, DisconnectReason::Requested);

    let recorded = reopen(&scenario);
    assert!(recorded.is_closed());
    let replay = replay_session(&recorded);
    assert_eq!(replay.mismatches(), []);
    let session = replay.session();
    assert_eq!(
        session.disconnect_reason(),
        Some(DisconnectReason::Requested)
    );
    let [measurement] = session.measurements() else {
        panic!("expected one measurement");
    };
    assert_eq!(measurement.status(), MeasurementStatus::Stopped);
    assert_eq!(measurement.ended_at(), Some(Duration::from_millis(400)));
    assert_eq!(measurement.samples().len(), 1);
}

#[test]
fn unclosed_session_keeps_earlier_status_and_available_samples() {
    let recorded = reopen(&scenarios::unclosed().unwrap());
    assert!(!recorded.is_closed());
    let replay = replay_session(&recorded);
    assert_eq!(replay.session().disconnect_reason(), None);
    let [finished, interrupted] = replay.session().measurements() else {
        panic!("expected two measurements");
    };
    assert_eq!(finished.status(), MeasurementStatus::Stopped);
    assert_eq!(finished.samples().len(), 1);
    assert_eq!(interrupted.status(), MeasurementStatus::Active);
    assert_eq!(interrupted.ended_at(), None);
    assert_eq!(interrupted.samples().len(), 2);
    assert!(replay.unfinished_line().is_some());
}

#[test]
fn reading_age_limit_uses_recorded_time() {
    for (start_ms, rejection) in [(1099, None), (1100, Some(Rejection::ReadingTooOld))] {
        let mut scenario = Scenario::with_arm("age", 0.5).unwrap();
        scenario.receive(100, READY);
        scenario.start(start_ms);
        let recorded = reopen(&scenario);
        let Record::Requested {
            rejection: saved, ..
        } = recorded.entries[4].record
        else {
            panic!("expected the Start request");
        };
        assert_eq!(saved, rejection);
        let replay = replay_session(&recorded);
        assert_eq!(replay.mismatches(), []);
        let started = replay.session().measurements().len();
        assert_eq!(started, usize::from(rejection.is_none()));
    }
}

#[test]
fn recorded_settings_and_versions_are_compared_with_current_ones() {
    let recorded = reopen(&scenarios::typical().unwrap());
    let expected = replay_session(&recorded);
    // The connection, both settings and the ready frame come before Start.
    let entry = 5;

    let mut changed = recorded.clone();
    changed.info.algorithm_version = 9;
    let low = Rpm::new(250.0).unwrap();
    let wrong_gear = Drivetrain::from_gear(Gear::new(5).unwrap(), Chain::default());
    change_start(&mut changed, |settings| {
        *settings = StartSettings {
            arm: Some(meters(0.7)),
            drivetrain: Some(wrong_gear),
            min_sample_rpm: low,
        };
    });
    let replay = replay_session(&changed);
    assert_eq!(
        replay.mismatches(),
        [
            Mismatch::AlgorithmVersion {
                recorded: 9,
                current: ALGORITHM_VERSION,
            },
            Mismatch::StartArm {
                entry,
                recorded: Some(meters(0.7)),
                replayed: Some(meters(0.5)),
            },
            Mismatch::StartDrivetrain {
                entry,
                recorded: Some(wrong_gear),
                replayed: scenarios::direct().ok(),
            },
            Mismatch::StartThreshold {
                entry,
                recorded: low,
                current: MIN_SAMPLE_RPM,
            },
        ]
    );
    // The results still follow the current rules and the arm set earlier.
    assert_eq!(replay.session(), expected.session());

    change_start(&mut changed, |settings| settings.arm = None);
    assert!(
        replay_session(&changed)
            .mismatches()
            .contains(&Mismatch::StartArm {
                entry,
                recorded: None,
                replayed: Some(meters(0.5)),
            })
    );
}

#[test]
fn result_keeps_the_values_and_the_place_of_every_sample() {
    let recorded = reopen(&scenarios::typical().unwrap());
    let [result] = recorded.results.as_slice() else {
        panic!("expected one result");
    };
    assert_eq!((result.start_event, result.samples.len()), (5, 2));
    assert_eq!(result.status, MeasurementStatus::Stopped);
    assert_eq!(result.ended_at, Some(Duration::from_millis(900)));
    assert_eq!(
        (result.counts.frames, result.skipped.below_threshold),
        (3, 1)
    );
    let [first, second] = [result.samples[0], result.samples[1]];
    assert_eq!((first.rpm, first.load), (300.0, -5000.0));
    assert_eq!(
        first.source,
        ByteRange {
            start: 82,
            end: 126
        }
    );
    assert_eq!(first.elapsed, Duration::from_millis(300));
    assert!((first.torque - 24.516625).abs() <= 1e-9);
    assert!((second.power - 2.0943938207446426).abs() <= 1e-9);
    assert_eq!(
        (result.max_torque, result.max_power),
        (Some(first), Some(second))
    );
}

#[test]
fn measurement_without_samples_has_a_result() {
    let mut scenario = Scenario::with_arm("empty", 0.5).unwrap();
    scenario.receive(100, READY);
    scenario.start(200);
    scenario.receive(300, b"RPM:299.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n");
    // Rejected during a measurement, so the result belongs to the first Start.
    scenario.start(350);
    scenario.request(400, Request::Stop);
    let recorded = reopen(&scenario);
    let [result] = recorded.results.as_slice() else {
        panic!("expected one result");
    };
    assert_eq!((result.start_event, result.samples.len()), (5, 0));
    assert_eq!((result.max_torque, result.max_power), (None, None));
    let replay = replay_session(&recorded);
    assert!(result.matches(&replay.results().next().unwrap().1));
}

/// The position of the second measurement changes, its Start does not.
#[test]
fn results_are_paired_by_start_when_the_first_one_is_now_rejected() {
    let mut scenario = Scenario::with_arm("two", 0.5).unwrap();
    scenario.receive(100, READY);
    scenario.start(200);
    scenario.receive(300, b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n");
    scenario.request(400, Request::Stop);
    scenario.start(450);
    scenario.receive(500, b"RPM:3100.0;G:-1100.0;MS:1400;SEQ:6;STATE:OK\r\n");
    scenario.request(600, Request::Stop);
    let mut recorded = reopen(&scenario);
    let both = replay_session(&recorded);
    assert_eq!(both.unmatched_results(&recorded).count(), 0);

    // Without the ready frame the current rules reject the first Start.
    recorded.entries[3].record = Record::BytesReceived(vec![b'\n'; READY.len()]);
    let replay = replay_session(&recorded);
    let results: Vec<_> = replay.results().collect();
    let [(measurement, replayed)] = results.as_slice() else {
        panic!("expected one measurement");
    };
    assert_eq!((measurement.number(), replayed.start_event), (1, 8));
    assert!(recorded.result_of(replayed).unwrap().matches(replayed));
    let unmatched: Vec<_> = replay.unmatched_results(&recorded).collect();
    assert_eq!(unmatched, [&recorded.results[0]]);
}

#[test]
fn every_part_of_a_result_is_compared() {
    let recorded = reopen(&scenarios::typical().unwrap());
    let original = &recorded.results[0];
    let changes: [fn(&mut MeasurementResult); 12] = [
        |result| result.status = MeasurementStatus::ConnectionLost,
        |result| result.ended_at = Some(Duration::from_millis(901)),
        |result| result.counts.missing += 1,
        |result| result.skipped.below_threshold += 1,
        |result| result.max_torque = result.max_power,
        |result| result.max_power = None,
        |result| result.samples[0].elapsed += Duration::from_micros(2),
        |result| result.samples[0].rpm += 1e-6,
        |result| result.samples[0].load = -result.samples[0].load,
        |result| result.samples[1].torque += 1e-6,
        |result| result.samples[1].power += 1e-6,
        |result| result.samples.truncate(1),
    ];
    for (index, change) in changes.iter().enumerate() {
        let mut changed = original.clone();
        change(&mut changed);
        assert!(!original.matches(&changed), "{index}");
        let differing = original.differing_samples(&changed).len();
        assert_eq!(differing, usize::from(index >= 6), "{index}");
        assert_eq!(changed.differing_samples(original).len(), differing);
    }
    // A different order of floating-point operations is not a difference.
    let mut rounded = original.clone();
    rounded.samples[0].torque += 1e-12;
    assert!(original.matches(&rounded));
}

#[test]
fn different_decisions_are_reported_in_both_directions() {
    let mut recorded = reopen(&scenarios::typical().unwrap());
    let set_decision = |recorded: &mut RecordedSession, value| {
        let Record::Requested { rejection, .. } = &mut recorded.entries[4].record else {
            panic!("expected the Start request");
        };
        *rejection = value;
    };
    set_decision(&mut recorded, Some(Rejection::ReadingTooOld));
    let accepted_now = replay_session(&recorded);
    assert_eq!(
        accepted_now.mismatches(),
        [Mismatch::Decision {
            entry: 5,
            recorded: Some(Rejection::ReadingTooOld),
            replayed: None,
        }]
    );
    assert_eq!(accepted_now.session().measurements().len(), 1);

    set_decision(&mut recorded, None);
    // Without the ready frame the current rules reject the same Start.
    recorded.entries[3].record = Record::BytesReceived(b"\n".to_vec());
    let rejected_now = replay_session(&recorded);
    assert_eq!(
        rejected_now.mismatches()[0],
        Mismatch::Decision {
            entry: 5,
            recorded: None,
            replayed: Some(Rejection::NoFreshReading),
        }
    );
    assert_eq!(rejected_now.session().measurements(), []);
}

#[test]
fn send_results_must_match_ordered_commands() {
    let mut scenario = Scenario::with_arm("sends", 0.5).unwrap();
    scenario.request(20, Request::Tare);
    scenario.sent(30, DeviceCommand::ResetRpm, true);
    let unclosed = reopen(&scenario);
    let unexpected = Mismatch::UnexpectedSend {
        entry: 5,
        command: DeviceCommand::ResetRpm,
    };
    // An unclosed record may end before the result of the last send.
    assert_eq!(replay_session(&unclosed).mismatches(), [unexpected]);

    scenario.disconnect(40, DisconnectReason::Requested);
    assert_eq!(
        replay_session(&reopen(&scenario)).mismatches(),
        [
            unexpected,
            Mismatch::MissingSendResult {
                entry: 4,
                command: DeviceCommand::Tare,
            },
        ]
    );
}

#[test]
fn replayed_lines_point_to_their_entry_and_bytes() {
    let recorded = reopen(&scenarios::typical().unwrap());
    let replay = replay_session(&recorded);
    // The third frame came in two chunks and belongs to the second one.
    let line = replay.lines()[2];
    assert_eq!((line.entry, line.at), (8, Duration::from_millis(500)));
    let stream: Vec<u8> = recorded
        .entries
        .iter()
        .filter_map(|entry| match &entry.record {
            Record::BytesReceived(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .concat();
    let source = line.line.source;
    assert_eq!(
        &stream[source.start as usize..source.end as usize],
        b"RPM:300.0;G:-5000.0;MS:1400;SEQ:6;STATE:OK\r\n"
    );
}

/// Replaces values and keeps the layout, including the number of decimal places.
fn layout(line: &str) -> String {
    let mut layout = String::new();
    let mut fraction = false;
    for character in line.chars() {
        let digit = character.is_ascii_digit();
        if character == '-' || (digit && !fraction && layout.ends_with('0')) {
            continue;
        }
        fraction = character == '.' || (digit && fraction);
        layout.push(if digit { '0' } else { character });
    }
    layout
}

/// tests/test_firmware.py keeps both files equal to the output of the sketches.
#[test]
fn handwritten_frames_have_the_layout_sent_by_the_sketches() {
    let sketches = [
        include_str!("../../../../tests/firmware/stand_output.txt"),
        include_str!("../../../../tests/firmware/mock_output.txt"),
    ];
    let mut known = BTreeSet::new();
    for line in sketches.iter().flat_map(|output| output.lines()) {
        // Git may change line endings, so the ones sent by the sketch are restored.
        let decoded = FrameDecoder::default().feed(format!("{line}\r\n").as_bytes());
        assert!(
            matches!(
                decoded[0].content,
                Ok(Message::Frame(_) | Message::Confirmation(_))
            ),
            "{line}"
        );
        known.insert(layout(line));
    }
    assert_eq!(known.len(), 4, "{known:?}");

    let mut checked = 0;
    for scenario in scenarios::all().unwrap() {
        let mut stream = Vec::new();
        let mut decoder = FrameDecoder::default();
        for entry in scenario.entries() {
            let Record::BytesReceived(bytes) = &entry.record else {
                continue;
            };
            stream.extend_from_slice(bytes);
            for line in decoder.feed(bytes) {
                if matches!(
                    line.content,
                    Ok(Message::Frame(_) | Message::Confirmation(_))
                ) {
                    let source = line.source.start as usize..line.source.end as usize;
                    let text = std::str::from_utf8(&stream[source]).unwrap();
                    let text = text.strip_suffix("\r\n").unwrap();
                    assert!(known.contains(&layout(text)), "{text}");
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 22);
}
