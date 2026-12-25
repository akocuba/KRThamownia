use hamownia_core::{DeviceFrame, EvaluatedReading, LoadStatus, Meters, evaluate_reading};
use hamownia_infrastructure::arduino_protocol::{DecodedLine, FrameDecoder, Message};

// Extended example in docs/protocol.md, with the firmware CRLF terminator.
const FRAME: &[u8] = b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n";

#[cfg(test)]
fn frame(line: &DecodedLine) -> DeviceFrame {
    match line.content {
        Ok(Message::Frame(frame)) => frame,
        other => panic!("expected a frame, got {other:?}"),
    }
}

#[cfg(test)]
fn evaluate(frame: &DeviceFrame, arm: Meters) -> EvaluatedReading {
    let LoadStatus::Fresh(load) = frame.load else {
        panic!("expected a fresh load, got {:?}", frame.load);
    };
    evaluate_reading(frame.rpm, load, arm, None).unwrap()
}

#[test]
fn every_split_matches_python() {
    let arm = Meters::new(0.5).unwrap();
    for split in 1..FRAME.len() {
        let mut decoder = FrameDecoder::default();
        let (first, second) = FRAME.split_at(split);
        assert!(
            decoder.feed(first).is_empty(),
            "premature result at {split}"
        );
        let results = decoder.feed(second);
        assert_eq!(results.len(), 1, "split at {split}");
        let reading = frame(&results[0]);
        assert_eq!(reading.rpm.value(), 3000.0);
        assert_eq!((reading.device_ms, reading.sequence), (1200, 5));

        let evaluated = evaluate(&reading, arm);
        let result = evaluated.sample().unwrap().calculation;
        assert_eq!(result.load.value(), -1000.0);
        assert!((result.force.newtons() - 9.80665).abs() <= 1e-9);
        assert!((result.torque.newton_meters() - 4.903325).abs() <= 1e-9);
        assert!((result.power.metric_horsepower() - 2.0943938207446426).abs() <= 1e-9);
    }
}

#[test]
fn bad_frame_then_good_at_every_split() {
    use hamownia_infrastructure::arduino_protocol::{Field, FrameError};

    let long_line = format!("{}\n", "x".repeat(257));
    let cases: &[(&[u8], FrameError)] = &[
        (
            b"RPM:ABC;G:1;MS:1;SEQ:4;STATE:OK\r\n",
            FrameError::InvalidNumber(Field::Rpm),
        ),
        (
            b"RPM:3000;G:ABC;MS:1;SEQ:4;STATE:OK\r\n",
            FrameError::InvalidNumber(Field::Grams),
        ),
        (
            b"RPM:1;G:2;MS:3;SEQ:4\r\n",
            FrameError::MissingField(Field::State),
        ),
        (
            b"G:1;RPM:2;MS:3;SEQ:4;STATE:OK\r\n",
            FrameError::UnexpectedField {
                expected: Field::Rpm,
            },
        ),
        (
            b"RPM:1;G:2;MS:3;SEQ:4;STATE:OK;X:1\r\n",
            FrameError::ExtraField,
        ),
        (
            b"RPM:1;G:2;MS:3;SEQ:4;STATE:OK\n",
            FrameError::MissingCarriageReturn,
        ),
        (b"RPM:\xff\r\n", FrameError::InvalidEncoding { position: 4 }),
        (
            b"RPM:-1;G:2;MS:3;SEQ:4;STATE:OK\r\n",
            FrameError::Measurement(hamownia_core::MeasurementError::InvalidRpm),
        ),
        (
            b"RPM:1;G:2;MS:3;SEQ:4;STATE:NEW\r\n",
            FrameError::UnsupportedState,
        ),
        (long_line.as_bytes(), FrameError::LineTooLong),
    ];
    let arm = Meters::new(0.5).unwrap();
    for &(bad, error) in cases {
        let stream = [bad, FRAME].concat();
        for split in 0..stream.len() {
            let mut decoder = FrameDecoder::default();
            let (first, second) = stream.split_at(split);
            let mut results = decoder.feed(first);
            assert_eq!(
                results.len(),
                usize::from(split >= bad.len()),
                "{error:?} at {split}"
            );
            results.extend(decoder.feed(second));
            assert_eq!(results.len(), 2, "{error:?} at {split}");
            assert_eq!(results[0].content, Err(error), "split at {split}");
            let reading = frame(&results[1]);
            assert_eq!((reading.device_ms, reading.sequence), (1200, 5));
            let evaluated = evaluate(&reading, arm);
            let result = evaluated.sample().unwrap().calculation;
            assert!((result.torque.newton_meters() - 4.903325).abs() <= 1e-9);
            assert!((result.power.metric_horsepower() - 2.0943938207446426).abs() <= 1e-9);
        }
    }
}

#[test]
fn falling_below_threshold_does_not_stop_sampling() {
    check_active_measurement(&[299, 300, 200, 450], &[300.0, 450.0]);
}

#[test]
fn all_readings_below_threshold_remain_visible_without_samples() {
    check_active_measurement(&[299, 200, 0], &[]);
}

#[cfg(test)]
fn check_active_measurement(speeds: &[u32], expected_samples: &[f64]) {
    let arm = Meters::new(0.5).unwrap();
    let mut decoder = FrameDecoder::default();
    let mut samples = Vec::new();
    for (index, rpm) in speeds.iter().enumerate() {
        let ms = 1200 + index * 200;
        let line = format!("RPM:{rpm}.0;G:-1000.0;MS:{ms};SEQ:{index};STATE:OK\r\n");
        let frames = decoder.feed(line.as_bytes());
        assert_eq!(frames.len(), 1);
        let reading = frame(&frames[0]);
        let evaluated = evaluate(&reading, arm);
        let preview = evaluated.preview();
        assert_eq!(preview.rpm.value(), f64::from(*rpm));
        assert_eq!(preview.calculation.load.value(), -1000.0);
        assert!((preview.calculation.torque.newton_meters() - 4.903325).abs() <= 1e-9);
        if let Some(sample) = evaluated.sample() {
            assert_eq!(sample, preview);
            samples.push(sample.rpm.value());
        }
    }
    assert_eq!(samples, expected_samples);
}
