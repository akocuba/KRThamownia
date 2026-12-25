//! Mixed device output, from raw bytes to the session history.
#![cfg(test)]

use hamownia_core::{
    ByteRange, Command, DeviceCommand, Drivetrain, FrameDecision, GearRatio, MeasurementStatus,
    Meters, Rejection, Session,
};
use hamownia_infrastructure::arduino_protocol::{DecodedLine, FrameDecoder};
use std::time::Duration;

const READY: &[u8] = b"RPM:0.0;G:0.0;MS:1000;SEQ:4;STATE:OK\r\n";

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

/// A session with its decoder and every byte received so far.
#[derive(Default)]
struct Stream {
    session: Session,
    decoder: FrameDecoder,
    received: Vec<u8>,
}

impl Stream {
    fn with_arm() -> Self {
        let mut stream = Self::default();
        let arm = Meters::new(0.5).unwrap();
        let gear = Drivetrain::from_ratio(GearRatio::new(1.0).unwrap());
        for command in [Command::SetArm(arm), Command::SetDrivetrain(gear)] {
            stream.session.execute(ms(0), command).unwrap();
        }
        stream
    }

    fn receive(&mut self, at: u64, chunk: &[u8]) -> (Vec<DecodedLine>, Vec<Option<FrameDecision>>) {
        self.received.extend_from_slice(chunk);
        let lines = self.decoder.feed(chunk);
        let decisions = lines
            .iter()
            .map(|line| (line.event()).and_then(|event| self.session.apply(ms(at), event)))
            .map(|report| report.map(|report| report.decision))
            .collect();
        (lines, decisions)
    }

    fn start(&mut self, at: u64) -> Result<(), Rejection> {
        self.session.execute(ms(at), Command::Start).map(|_| ())
    }

    fn bytes(&self, range: ByteRange) -> &[u8] {
        &self.received[range.start as usize..range.end as usize]
    }
}

#[test]
fn every_line_points_to_its_exact_bytes_at_every_split() {
    let lines: [&[u8]; 6] = [
        b"RPM:1.0;G:2.0;MS:3;SEQ:4;STATE:OK\r\n",
        b"TARE_OK\r\n",
        b"\xff broken\n",
        b"RPM:1.0;G:2.0\n",
        b"\n",
        &[&[b'x'; 300][..], b"\n"].concat(),
    ];
    let stream = [&lines.concat()[..], b"RPM:9"].concat();
    for split in 0..=stream.len() {
        let mut decoder = FrameDecoder::default();
        let mut decoded = decoder.feed(&stream[..split]);
        decoded.extend(decoder.feed(&stream[split..]));
        let sources: Vec<&[u8]> = decoded
            .iter()
            .map(|line| &stream[line.source.start as usize..line.source.end as usize])
            .collect();
        assert_eq!(sources, lines, "split at {split}");
        let end = stream.len() as u64;
        assert_eq!(
            decoder.unfinished_line(),
            Some(ByteRange {
                start: end - 5,
                end
            })
        );
    }
}

#[test]
fn complete_input_leaves_no_unfinished_line() {
    let mut decoder = FrameDecoder::default();
    assert_eq!(decoder.unfinished_line(), None);
    decoder.feed(READY);
    assert_eq!(decoder.unfinished_line(), None);
}

#[test]
fn samples_and_maxima_point_to_their_frames() {
    const FIRST: &[u8] = b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n";
    const SECOND: &[u8] = b"RPM:3000.0;G:-2000.0;MS:1400;SEQ:6;STATE:OK\r\n";
    let mut stream = Stream::with_arm();
    stream.receive(0, READY);
    stream.start(10).unwrap();
    // The first frame spans two chunks and the second chunk holds two frames.
    stream.receive(200, &FIRST[..20]);
    stream.receive(400, &[&FIRST[20..], SECOND].concat());

    let measurement = &stream.session.measurements()[0];
    let sources: Vec<&[u8]> = measurement
        .samples()
        .iter()
        .map(|sample| stream.bytes(sample.source))
        .collect();
    assert_eq!(sources, [FIRST, SECOND]);
    let maximum = measurement.max_torque().unwrap();
    assert_eq!(stream.bytes(maximum.source), SECOND);
}

#[test]
fn legacy_line_between_frames_changes_only_the_diagnostics() {
    let mut stream = Stream::with_arm();
    stream.receive(0, READY);
    stream.start(10).unwrap();
    stream.receive(200, b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n");
    let (_, legacy) = stream.receive(400, b"RPM:9000.0;G:-9000.0\n");
    assert_eq!(legacy, [None]);
    let (_, next) = stream.receive(600, b"RPM:3000.0;G:-1000.0;MS:1600;SEQ:7;STATE:OK\r\n");
    assert_eq!(next, [Some(FrameDecision::Sampled)]);

    let measurement = &stream.session.measurements()[0];
    assert_eq!(measurement.status(), MeasurementStatus::Active);
    assert_eq!(measurement.samples().len(), 2);
    assert_eq!(measurement.max_power().unwrap().sequence, 5);
    let counts = measurement.counts();
    assert_eq!(
        (counts.frames, counts.legacy_readings, counts.missing),
        (2, 1, 1)
    );
}

#[test]
fn legacy_readings_never_allow_a_start_nor_renew_readiness() {
    let mut stream = Stream::with_arm();
    stream.receive(0, b"RPM:3000.0;G:-1000.0\r\n");
    assert_eq!(stream.start(1), Err(Rejection::NoFreshReading));
    stream.receive(100, READY);
    stream.receive(1000, b"RPM:3000.0;G:-1000.0\n");
    assert_eq!(stream.start(1100), Err(Rejection::ReadingTooOld));
    assert_eq!(stream.session.counts().legacy_readings, 2);
}

#[test]
fn invalid_lines_do_not_renew_readiness() {
    let mut stream = Stream::with_arm();
    stream.receive(0, READY);
    stream.receive(900, b"RPM:0.0;G:x;MS:1900;SEQ:5;STATE:OK\r\n");
    assert_eq!(stream.start(1000), Err(Rejection::ReadingTooOld));
    assert_eq!(stream.session.counts().invalid_lines, 1);
}

#[test]
fn invalid_lines_count_for_the_measurement_that_receives_them() {
    let mut stream = Stream::with_arm();
    stream.receive(0, b"garbage\r\n");
    stream.receive(10, READY);
    stream.start(20).unwrap();
    stream.receive(200, b"RPM:3000.0;G:x;MS:1200;SEQ:5;STATE:OK\r\n");
    let measurement = &stream.session.measurements()[0];
    assert_eq!(measurement.status(), MeasurementStatus::Active);
    assert_eq!(measurement.counts().invalid_lines, 1);
    assert_eq!(stream.session.counts().invalid_lines, 2);
}

#[test]
fn tare_replies_and_load_states_control_readiness() {
    let mut stream = Stream::with_arm();
    stream.receive(0, READY);
    let command = DeviceCommand::Tare;
    stream.session.execute(ms(10), Command::Tare).unwrap();
    let sent = hamownia_core::Event::CommandSent {
        command,
        succeeded: true,
    };
    stream.session.apply(ms(10), sent);
    stream.receive(200, b"RPM:0.0;G:0.0;MS:1200;SEQ:5;STATE:TARING\r\n");
    assert_eq!(stream.start(201), Err(Rejection::AwaitingConfirmation));
    // The reply without CR is damaged and must not count.
    stream.receive(210, b"TARE_OK\n");
    assert_eq!(stream.start(211), Err(Rejection::AwaitingConfirmation));
    stream.receive(220, b"TARE_OK\r\n");
    stream.receive(400, b"RPM:0.0;G:0.0;MS:1400;SEQ:6;STATE:STALE\r\n");
    assert_eq!(stream.start(401), Err(Rejection::NoFreshReading));
    stream.receive(600, b"RPM:0.0;G:0.0;MS:1600;SEQ:7;STATE:OK\r\n");
    assert_eq!(stream.start(601), Ok(()));
}
