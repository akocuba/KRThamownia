//! Start and Stop placed around the LF of one frame, from raw bytes to samples.

use hamownia_core::{
    Command, DeviceFrame, Event, LoadStatus, MeasurementStatus, Meters, Rejection, Session,
};
use hamownia_infrastructure::arduino_protocol::FrameDecoder;
use std::time::Duration;

const READY: &[u8] = b"RPM:0.0;G:0.0;MS:1000;SEQ:4;STATE:OK\r\n";
const BEFORE_LF: &[u8] = b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r";
const LF: &[u8] = b"\n";

enum Input {
    Bytes(&'static [u8]),
    Command(Command),
}

use Input::{Bytes, Command as Order};

/// Feeds ordered inputs, 10 ms apart, to a new session.
#[cfg(test)]
fn replay(inputs: &[Input]) -> Session {
    let mut session = Session::new();
    let mut decoder = FrameDecoder::default();
    for (index, input) in inputs.iter().enumerate() {
        let at = Duration::from_millis(10 * index as u64);
        match input {
            Bytes(chunk) => {
                // Invalid lines never reach the core, so they cannot renew readiness.
                for reading in decoder.feed(chunk).into_iter().flatten() {
                    let frame = DeviceFrame {
                        rpm: reading.rpm,
                        load: LoadStatus::Fresh(reading.load),
                        device_ms: reading.device_ms,
                        sequence: reading.sequence,
                    };
                    session.apply(at, Event::FrameReceived(frame));
                }
            }
            Order(command) => {
                session.execute(at, *command).unwrap();
            }
        }
    }
    session
}

#[cfg(test)]
fn arm() -> Input {
    Order(Command::SetArm(Meters::new(0.5).unwrap()))
}

#[cfg(test)]
fn sample_count(session: &Session) -> usize {
    session.measurements()[0].samples().len()
}

#[test]
fn start_before_lf_includes_the_frame() {
    let session = replay(&[
        arm(),
        Bytes(READY),
        Bytes(BEFORE_LF),
        Order(Command::Start),
        Bytes(LF),
    ]);
    let measurement = &session.measurements()[0];
    let [sample] = measurement.samples() else {
        panic!("expected one sample, got {:?}", measurement.samples());
    };
    let result = sample.reading.calculation;
    assert_eq!(sample.sequence, 5);
    assert_eq!(sample.elapsed, Duration::from_millis(10));
    assert_eq!(result.load.value(), -1000.0);
    assert!((result.torque.newton_meters() - 4.903325).abs() <= 1e-9);
    assert!((result.power.metric_horsepower() - 2.0943938207446426).abs() <= 1e-9);
}

#[test]
fn start_after_lf_excludes_the_frame() {
    let session = replay(&[
        arm(),
        Bytes(READY),
        Bytes(BEFORE_LF),
        Bytes(LF),
        Order(Command::Start),
    ]);
    assert_eq!(sample_count(&session), 0);
}

#[test]
fn stop_before_lf_excludes_the_frame() {
    let session = replay(&[
        arm(),
        Bytes(READY),
        Order(Command::Start),
        Bytes(BEFORE_LF),
        Order(Command::Stop),
        Bytes(LF),
    ]);
    assert_eq!(sample_count(&session), 0);
    assert_eq!(
        session.measurements()[0].status(),
        MeasurementStatus::Stopped
    );
    // The frame still completes and stays in the session history.
    assert_eq!(session.counts().frames, 2);
}

#[test]
fn stop_after_lf_keeps_the_sample() {
    let session = replay(&[
        arm(),
        Bytes(READY),
        Order(Command::Start),
        Bytes(BEFORE_LF),
        Bytes(LF),
        Order(Command::Stop),
    ]);
    assert_eq!(sample_count(&session), 1);
}

#[test]
fn invalid_line_does_not_make_the_device_ready() {
    let mut decoder = FrameDecoder::default();
    let results = decoder.feed(b"RPM:3000.0;G:x;MS:1200;SEQ:5;STATE:OK\r\n");
    assert!(results.iter().all(Result::is_err));

    let mut session = replay(&[arm(), Bytes(b"RPM:3000.0;G:x;MS:1200;SEQ:5;STATE:OK\r\n")]);
    assert_eq!(
        session.execute(Duration::from_millis(20), Command::Start),
        Err(Rejection::NoFreshReading)
    );
}
