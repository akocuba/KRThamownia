//! Session and measurement rules driven by explicit times, without a device.
#![cfg(test)]

use hamownia_core::{
    ByteRange, Chain, Command, DeviceCommand, DeviceFrame, DisconnectReason, Drivetrain, Effect,
    Event, FrameDecision, FrameReport, Gear, GearRatio, Grams, LoadStatus, MeasurementError,
    MeasurementStatus, Meters, Rejection, Rpm, Session,
};
use std::time::Duration;

const LOAD: f64 = -1000.0;

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn meters(value: f64) -> Meters {
    Meters::new(value).unwrap()
}

fn frame(rpm: f64, load: LoadStatus, device_ms: u32, sequence: u32) -> DeviceFrame {
    DeviceFrame {
        rpm: Rpm::new(rpm).unwrap(),
        load,
        device_ms,
        sequence,
    }
}

fn fresh(grams: f64) -> LoadStatus {
    LoadStatus::Fresh(Grams::new(grams).unwrap())
}

/// The byte position is irrelevant to the rules tested here.
fn frame_event(frame: DeviceFrame) -> Event {
    let source = ByteRange { start: 0, end: 1 };
    Event::FrameReceived { frame, source }
}

fn receive(session: &mut Session, at: u64, frame: DeviceFrame) -> FrameReport {
    session.apply(ms(at), frame_event(frame)).unwrap()
}

/// Receives a fresh reading and returns only the decision.
fn receive_ok(session: &mut Session, at: u64, rpm: f64, device_ms: u32, seq: u32) -> FrameDecision {
    receive(session, at, frame(rpm, fresh(LOAD), device_ms, seq)).decision
}

/// The ratio 1, with which the torque on the engine is the one on the pump.
fn direct() -> Drivetrain {
    Drivetrain::from_ratio(GearRatio::new(1.0).unwrap())
}

/// Connected session with an arm of 0.5 m and a fresh reading: MS 1000, SEQ 4, at 0 ms.
fn ready_session() -> Session {
    let mut session = Session::new();
    session
        .execute(ms(0), Command::SetArm(meters(0.5)))
        .unwrap();
    session
        .execute(ms(0), Command::SetDrivetrain(direct()))
        .unwrap();
    receive_ok(&mut session, 0, 0.0, 1000, 4);
    session
}

/// Measurement started at 100 ms in a [`ready_session`].
fn active_session() -> Session {
    let mut session = ready_session();
    session.execute(ms(100), Command::Start).unwrap();
    session
}

fn start(session: &mut Session, at: u64) -> Result<Option<Effect>, Rejection> {
    session.execute(ms(at), Command::Start)
}

fn report_sent(session: &mut Session, at: u64, command: DeviceCommand, succeeded: bool) {
    session.apply(ms(at), Event::CommandSent { command, succeeded });
}

fn confirm(session: &mut Session, at: u64, command: DeviceCommand) {
    session.apply(ms(at), Event::CommandConfirmed(command));
}

fn sample_times(session: &Session, index: usize) -> Vec<Duration> {
    let samples = session.measurements()[index].samples();
    samples.iter().map(|sample| sample.elapsed).collect()
}

fn sample_speeds(session: &Session, index: usize) -> Vec<f64> {
    let samples = session.measurements()[index].samples();
    samples.iter().map(|s| s.reading.rpm.value()).collect()
}

// Readiness

#[test]
fn start_needs_a_reading_younger_than_one_second() {
    assert_eq!(start(&mut ready_session(), 999), Ok(None));
    assert_eq!(
        start(&mut ready_session(), 1000),
        Err(Rejection::ReadingTooOld)
    );
}

#[test]
fn start_needs_an_arm_a_gear_and_a_reading() {
    let mut session = Session::new();
    assert_eq!(start(&mut session, 0), Err(Rejection::ArmNotSet));
    session
        .execute(ms(0), Command::SetArm(meters(0.5)))
        .unwrap();
    assert_eq!(start(&mut session, 0), Err(Rejection::DrivetrainNotSet));
    session
        .execute(ms(0), Command::SetDrivetrain(direct()))
        .unwrap();
    assert_eq!(start(&mut session, 0), Err(Rejection::NoFreshReading));
}

#[test]
fn unavailable_load_revokes_readiness_until_the_next_reading() {
    for load in [LoadStatus::Stale, LoadStatus::Taring] {
        let mut session = ready_session();
        receive(&mut session, 200, frame(0.0, load, 1200, 5));
        assert_eq!(start(&mut session, 201), Err(Rejection::NoFreshReading));
        receive_ok(&mut session, 400, 0.0, 1400, 6);
        assert_eq!(start(&mut session, 401), Ok(None), "after {load:?}");
    }
}

#[test]
fn reused_sequence_number_does_not_renew_readiness() {
    for load in [LOAD, 5.0] {
        let mut session = ready_session();
        receive(&mut session, 900, frame(0.0, fresh(load), 1000, 4));
        assert_eq!(start(&mut session, 1000), Err(Rejection::ReadingTooOld));
    }
}

#[test]
fn restart_needs_a_reading_after_the_frame_that_reveals_it() {
    let mut session = ready_session();
    let decision = receive_ok(&mut session, 200, 0.0, 50, 0);
    assert_eq!(decision, FrameDecision::DeviceRestarted);
    assert_eq!(start(&mut session, 201), Err(Rejection::NoFreshReading));
    receive_ok(&mut session, 400, 0.0, 250, 1);
    assert_eq!(start(&mut session, 401), Ok(None));
}

// Device commands

#[test]
fn tare_goes_from_command_through_effect_to_confirmation() {
    let tare = DeviceCommand::Tare;
    let mut session = ready_session();
    assert_eq!(
        session.execute(ms(10), Command::Tare),
        Ok(Some(Effect::Send(tare)))
    );
    assert_eq!(
        start(&mut session, 11),
        Err(Rejection::AwaitingConfirmation)
    );
    report_sent(&mut session, 12, tare, true);
    // Sent by the device before it processed the request.
    receive_ok(&mut session, 50, 0.0, 1200, 5);
    assert_eq!(
        start(&mut session, 51),
        Err(Rejection::AwaitingConfirmation)
    );
    confirm(&mut session, 100, tare);
    assert_eq!(start(&mut session, 101), Err(Rejection::NoFreshReading));
    receive_ok(&mut session, 250, 0.0, 1400, 6);
    assert_eq!(start(&mut session, 251), Ok(None));
}

#[test]
fn both_requested_operations_must_be_confirmed() {
    let commands = [DeviceCommand::Tare, DeviceCommand::ResetRpm];
    for [first, second] in [commands, [commands[1], commands[0]]] {
        let mut session = ready_session();
        session.execute(ms(10), Command::Tare).unwrap();
        session.execute(ms(10), Command::ResetRpm).unwrap();
        report_sent(&mut session, 11, DeviceCommand::Tare, true);
        report_sent(&mut session, 11, DeviceCommand::ResetRpm, true);
        confirm(&mut session, 20, first);
        receive_ok(&mut session, 30, 0.0, 1200, 5);
        assert_eq!(
            start(&mut session, 31),
            Err(Rejection::AwaitingConfirmation),
            "{second:?} still awaited"
        );
        confirm(&mut session, 40, second);
        assert_eq!(start(&mut session, 41), Err(Rejection::NoFreshReading));
        receive_ok(&mut session, 50, 0.0, 1400, 6);
        assert_eq!(start(&mut session, 51), Ok(None));
    }
}

#[test]
fn failed_send_needs_only_a_reading_after_the_failure() {
    let reset = DeviceCommand::ResetRpm;
    let mut session = ready_session();
    session.execute(ms(10), Command::ResetRpm).unwrap();
    receive_ok(&mut session, 15, 0.0, 1200, 5);
    report_sent(&mut session, 20, reset, false);
    assert_eq!(start(&mut session, 21), Err(Rejection::NoFreshReading));
    receive_ok(&mut session, 30, 0.0, 1400, 6);
    assert_eq!(start(&mut session, 31), Ok(None));
}

#[test]
fn repeated_request_recovers_from_a_lost_confirmation() {
    let tare = DeviceCommand::Tare;
    let mut session = ready_session();
    session.execute(ms(10), Command::Tare).unwrap();
    report_sent(&mut session, 10, tare, true);

    // A failed second attempt does not cancel the first one.
    session.execute(ms(20), Command::Tare).unwrap();
    report_sent(&mut session, 20, tare, false);
    receive_ok(&mut session, 30, 0.0, 1200, 5);
    assert_eq!(
        start(&mut session, 31),
        Err(Rejection::AwaitingConfirmation)
    );

    session.execute(ms(40), Command::Tare).unwrap();
    report_sent(&mut session, 40, tare, true);
    confirm(&mut session, 50, tare);
    receive_ok(&mut session, 60, 0.0, 1400, 6);
    assert_eq!(start(&mut session, 61), Ok(None));
}

#[test]
fn confirmation_before_the_send_result_does_not_count() {
    let tare = DeviceCommand::Tare;
    let mut session = ready_session();
    session.execute(ms(1), Command::Tare).unwrap();
    // May come from the automatic tare at power-up.
    confirm(&mut session, 2, tare);
    report_sent(&mut session, 3, tare, true);
    receive_ok(&mut session, 4, 0.0, 1200, 5);
    assert_eq!(start(&mut session, 5), Err(Rejection::AwaitingConfirmation));
}

#[test]
fn restart_does_not_cancel_an_awaited_confirmation() {
    for (command, device_command) in [
        (Command::Tare, DeviceCommand::Tare),
        (Command::ResetRpm, DeviceCommand::ResetRpm),
    ] {
        let mut session = ready_session();
        session.execute(ms(10), command).unwrap();
        report_sent(&mut session, 11, device_command, true);
        let decision = receive_ok(&mut session, 200, 0.0, 50, 0);
        assert_eq!(decision, FrameDecision::DeviceRestarted);
        receive_ok(&mut session, 400, 0.0, 250, 1);
        assert_eq!(
            start(&mut session, 401),
            Err(Rejection::AwaitingConfirmation),
            "{device_command:?}"
        );
        confirm(&mut session, 500, device_command);
        receive_ok(&mut session, 600, 0.0, 450, 2);
        assert_eq!(start(&mut session, 601), Ok(None));
    }
}

#[test]
fn unsolicited_confirmation_requires_a_new_reading() {
    for command in [DeviceCommand::Tare, DeviceCommand::ResetRpm] {
        let mut session = ready_session();
        confirm(&mut session, 10, command);
        assert_eq!(
            start(&mut session, 11),
            Err(Rejection::NoFreshReading),
            "{command:?}"
        );
        receive_ok(&mut session, 200, 0.0, 1200, 5);
        assert_eq!(start(&mut session, 201), Ok(None));
    }
}

#[test]
fn active_measurement_rejects_changes_and_keeps_its_settings() {
    let mut session = active_session();
    let fifth_gear = Drivetrain::from_gear(Gear::new(5).unwrap(), Chain::default());
    for command in [
        Command::SetArm(meters(0.6)),
        Command::SetDrivetrain(fifth_gear),
        Command::Tare,
        Command::ResetRpm,
        Command::Start,
    ] {
        assert_eq!(
            session.execute(ms(150), command),
            Err(Rejection::MeasurementActive)
        );
    }
    assert_eq!(
        receive_ok(&mut session, 200, 3000.0, 1200, 5),
        FrameDecision::Sampled
    );
    let measurement = &session.measurements()[0];
    assert_eq!(measurement.arm(), meters(0.5));
    let torque = measurement.samples()[0].reading.calculation.torque;
    assert!((torque.newton_meters() - 4.903325).abs() <= 1e-9);

    // The rejected request has no delayed effect either.
    session.execute(ms(210), Command::Stop).unwrap();
    start(&mut session, 220).unwrap();
    assert_eq!(session.measurements()[1].arm(), meters(0.5));
    assert_eq!(session.measurements()[1].drivetrain(), Some(direct()));
}

// Sampling

#[test]
fn threshold_skips_readings_without_ending_the_measurement() {
    let mut session = active_session();
    let decisions = [299.0, 300.0, 200.0, 450.0].map(|rpm| {
        let step = session.counts().frames as u32;
        receive_ok(
            &mut session,
            100 + 200 * u64::from(step),
            rpm,
            1000 + 200 * step,
            4 + step,
        )
    });
    use FrameDecision::{BelowThreshold, Sampled};
    assert_eq!(
        decisions,
        [BelowThreshold, Sampled, BelowThreshold, Sampled]
    );
    let measurement = &session.measurements()[0];
    assert_eq!(sample_speeds(&session, 0), [300.0, 450.0]);
    assert_eq!(measurement.counts().frames, 4);
    assert_eq!(measurement.skipped().below_threshold, 2);
}

#[test]
fn after_stop_a_reading_gives_only_a_preview() {
    let mut session = active_session();
    session.execute(ms(150), Command::Stop).unwrap();
    let report = receive(&mut session, 200, frame(3000.0, fresh(LOAD), 1200, 5));
    assert_eq!(report.decision, FrameDecision::OutsideMeasurement);
    assert_eq!(report.preview.unwrap().rpm.value(), 3000.0);
    let measurement = &session.measurements()[0];
    assert!(measurement.samples().is_empty());
    assert_eq!(measurement.counts().frames, 0);
}

#[test]
fn stale_load_skips_the_frame_and_keeps_the_measurement_active() {
    let mut session = active_session();
    let report = receive(&mut session, 200, frame(3000.0, LoadStatus::Stale, 1200, 5));
    assert_eq!(report.decision, FrameDecision::LoadUnavailable);
    assert_eq!(report.preview, None);
    receive_ok(&mut session, 400, 3000.0, 1400, 6);
    let measurement = &session.measurements()[0];
    assert_eq!(measurement.status(), MeasurementStatus::Active);
    assert_eq!(measurement.skipped().load_unavailable, 1);
    assert_eq!(measurement.samples().len(), 1);
}

#[test]
fn failed_calculation_is_counted_without_a_sample() {
    let mut session = active_session();
    let report = receive(&mut session, 200, frame(3000.0, fresh(f64::MAX), 1200, 5));
    assert_eq!(
        report.decision,
        FrameDecision::CalculationFailed(MeasurementError::Overflow)
    );
    assert_eq!(report.preview, None);
    let measurement = &session.measurements()[0];
    assert_eq!(measurement.skipped().calculation_failed, 1);
    assert!(measurement.max_torque().is_none());
}

#[test]
fn maxima_are_independent_and_keep_the_first_of_equal_samples() {
    let mut session = active_session();
    for (step, rpm, grams) in [
        (1, 1000.0, 2000.0),
        (2, 6000.0, 1000.0),
        (3, 1000.0, -2000.0),
        (4, 6000.0, 1000.0),
    ] {
        let next = frame(rpm, fresh(grams), 1000 + 200 * step, 4 + step);
        receive(&mut session, 100 + 200 * u64::from(step), next);
    }
    let measurement = &session.measurements()[0];
    assert_eq!(measurement.samples().len(), 4);
    assert_eq!(measurement.max_torque().unwrap().sequence, 5);
    assert_eq!(measurement.max_power().unwrap().sequence, 6);
}

// Measurement time

#[test]
fn first_frame_sets_the_clock_and_device_time_continues_it() {
    let mut session = ready_session();
    start(&mut session, 0).unwrap();
    // One chunk received 0.6 s after Start.
    for (device_ms, sequence) in [(1000, 5), (1200, 6), (1400, 7)] {
        receive_ok(&mut session, 600, 3000.0, device_ms, sequence);
    }
    assert_eq!(sample_times(&session, 0), [ms(600), ms(800), ms(1000)]);
}

#[test]
fn frames_without_samples_also_set_the_clock() {
    for first in [
        frame(3000.0, LoadStatus::Stale, 1200, 5),
        frame(299.0, fresh(LOAD), 1200, 5),
    ] {
        let mut session = active_session();
        receive(&mut session, 300, first);
        // Received late, but the device clock advanced by only 0.2 s.
        receive_ok(&mut session, 900, 3000.0, 1400, 6);
        assert_eq!(sample_times(&session, 0), [ms(400)]);
    }
}

#[test]
fn device_counters_wrap_without_a_restart() {
    let mut session = Session::new();
    session
        .execute(ms(0), Command::SetArm(meters(0.5)))
        .unwrap();
    session
        .execute(ms(0), Command::SetDrivetrain(direct()))
        .unwrap();
    receive_ok(&mut session, 0, 0.0, 4_294_967_096, u32::MAX - 1);
    start(&mut session, 0).unwrap();
    receive_ok(&mut session, 200, 3000.0, 4_294_967_200, u32::MAX);
    receive_ok(&mut session, 400, 3000.0, 104, 0);
    assert_eq!(sample_times(&session, 0), [ms(200), ms(400)]);
    assert_eq!(session.counts().missing, 0);
}

#[test]
fn backward_counter_interrupts_only_the_current_measurement() {
    const HALF: u32 = 1 << 31;
    // Steps from MS 1200, SEQ 5: the largest accepted one, then each counter at the limit.
    for (device_ms, sequence, expected) in [
        (1200 + HALF - 1, 6, FrameDecision::Sampled),
        (1200 + HALF, 6, FrameDecision::DeviceRestarted),
        (1400, 5 + HALF - 1, FrameDecision::Sampled),
        (1400, 5 + HALF, FrameDecision::DeviceRestarted),
        (50, 0, FrameDecision::DeviceRestarted),
    ] {
        let mut session = active_session();
        receive_ok(&mut session, 200, 3000.0, 1200, 5);
        let decision = receive_ok(&mut session, 400, 3000.0, device_ms, sequence);
        assert_eq!(decision, expected, "MS {device_ms}, SEQ {sequence}");
        if expected == FrameDecision::Sampled {
            continue;
        }
        let measurement = &session.measurements()[0];
        assert_eq!(measurement.status(), MeasurementStatus::DeviceRestarted);
        assert_eq!(measurement.ended_at(), Some(ms(400)));
        assert_eq!(measurement.samples().len(), 1);
        assert_eq!(session.disconnect_reason(), None);

        let (next_ms, next_seq) = (device_ms.wrapping_add(200), sequence.wrapping_add(1));
        receive_ok(&mut session, 600, 0.0, next_ms, next_seq);
        assert_eq!(start(&mut session, 601), Ok(None));
        assert_eq!(session.measurements()[1].number(), 2);
        assert_eq!(session.measurements()[0].samples().len(), 1);
    }
}

// Sequence numbers

#[test]
fn gap_between_measurement_frames_counts_as_missing() {
    let mut session = active_session();
    receive_ok(&mut session, 200, 3000.0, 1200, 5);
    receive_ok(&mut session, 800, 3000.0, 1800, 8);
    assert_eq!(session.measurements()[0].counts().missing, 2);
    assert_eq!(session.counts().missing, 2);
    assert_eq!(sample_times(&session, 0), [ms(100), ms(700)]);
}

#[test]
fn gap_spanning_stop_and_start_belongs_only_to_the_session() {
    let mut session = active_session();
    receive_ok(&mut session, 200, 3000.0, 1200, 5);
    session.execute(ms(300), Command::Stop).unwrap();
    start(&mut session, 700).unwrap();
    receive_ok(&mut session, 800, 3000.0, 1800, 8);
    assert_eq!(session.counts().missing, 2);
    for measurement in session.measurements() {
        assert_eq!(measurement.counts().missing, 0);
    }
}

#[test]
fn conflicting_frame_leaves_the_first_sample_and_the_maxima() {
    let mut session = active_session();
    receive_ok(&mut session, 200, 3000.0, 1200, 5);
    let conflict = frame(3000.0, fresh(-9000.0), 1200, 5);
    let report = receive(&mut session, 210, conflict);
    assert_eq!(report.decision, FrameDecision::Conflicting);
    let measurement = &session.measurements()[0];
    assert_eq!(measurement.samples().len(), 1);
    let load = |sample: &hamownia_core::Sample| sample.reading.calculation.load.value();
    assert_eq!(load(measurement.max_torque().unwrap()), LOAD);
    assert_eq!(load(measurement.max_power().unwrap()), LOAD);
    assert_eq!(measurement.counts().conflicting, 1);
    assert_eq!(measurement.counts().frames, 2);
}

#[test]
fn repetition_after_the_next_start_stays_in_the_session() {
    let mut session = active_session();
    receive_ok(&mut session, 3000, 3000.0, 1200, 5);
    session.execute(ms(3100), Command::Stop).unwrap();
    start(&mut session, 3150).unwrap();
    let decision = receive_ok(&mut session, 3200, 3000.0, 1200, 5);
    assert_eq!(decision, FrameDecision::Repeated);
    receive_ok(&mut session, 3300, 3000.0, 1400, 6);

    assert_eq!(sample_times(&session, 1), [ms(150)]);
    assert_eq!(session.counts().repeated, 1);
    let counts = session.measurements()[1].counts();
    assert_eq!((counts.frames, counts.repeated), (1, 0));
}

// Session history

#[test]
fn empty_measurement_has_no_maxima_and_later_ones_keep_it() {
    let mut session = active_session();
    session.execute(ms(150), Command::Stop).unwrap();
    assert_eq!(start(&mut session, 5000), Err(Rejection::ReadingTooOld));
    receive_ok(&mut session, 5100, 0.0, 1200, 5);
    start(&mut session, 5150).unwrap();
    receive_ok(&mut session, 5300, 3000.0, 1400, 6);

    let [empty, second] = session.measurements() else {
        panic!("the rejected Start must not create a measurement");
    };
    assert_eq!((empty.number(), second.number()), (1, 2));
    assert_eq!(empty.status(), MeasurementStatus::Stopped);
    assert_eq!(
        (empty.started_at(), empty.ended_at()),
        (ms(100), Some(ms(150)))
    );
    assert!(empty.max_torque().is_none() && empty.max_power().is_none());
    assert_eq!(second.samples().len(), 1);
}

#[test]
fn equal_times_follow_the_input_order() {
    let mut frame_first = ready_session();
    receive_ok(&mut frame_first, 200, 3000.0, 1200, 5);
    start(&mut frame_first, 200).unwrap();
    assert!(frame_first.measurements()[0].samples().is_empty());

    let mut start_first = ready_session();
    start(&mut start_first, 200).unwrap();
    receive_ok(&mut start_first, 200, 3000.0, 1200, 5);
    assert_eq!(sample_times(&start_first, 0), [ms(0)]);
}

#[test]
fn disconnection_ends_the_measurement_and_the_session() {
    for (reason, status) in [
        (DisconnectReason::Requested, MeasurementStatus::Stopped),
        (
            DisconnectReason::ConnectionLost,
            MeasurementStatus::ConnectionLost,
        ),
    ] {
        let mut session = active_session();
        receive_ok(&mut session, 200, 3000.0, 1200, 5);
        session.apply(ms(300), Event::Disconnected(reason));
        let measurement = &session.measurements()[0];
        assert_eq!(measurement.status(), status);
        assert_eq!(measurement.ended_at(), Some(ms(300)));
        assert_eq!(measurement.samples().len(), 1);
        assert_eq!(session.disconnect_reason(), Some(reason));

        let late = frame_event(frame(3000.0, fresh(LOAD), 1400, 6));
        assert_eq!(session.apply(ms(310), late), None);
        for command in [Command::Start, Command::Stop, Command::Tare] {
            assert_eq!(
                session.execute(ms(310), command),
                Err(Rejection::NotConnected)
            );
        }
    }
}

#[test]
fn stop_needs_an_active_measurement() {
    assert_eq!(
        ready_session().execute(ms(10), Command::Stop),
        Err(Rejection::NoActiveMeasurement)
    );
}

#[test]
fn recalculation_changes_only_the_torque_and_power() {
    let mut session = active_session();
    // Equal torques, so the first of them stays the maximum. The sign is ignored.
    for (number, rpm, load) in [
        (5, 3000.0, -1000.0),
        (6, 9000.0, 1000.0),
        (7, 9000.0, -900.0),
    ] {
        let device_ms = 200 * number;
        let reading = frame(rpm, fresh(load), device_ms, number);
        receive(&mut session, u64::from(device_ms) - 800, reading);
    }
    receive_ok(&mut session, 800, 299.0, 1600, 8);
    session.execute(ms(900), Command::Stop).unwrap();

    let live = &session.measurements()[0];
    let ratio = Drivetrain::from_ratio(GearRatio::new(10.0).unwrap());
    let engine = live.recalculate(ratio).unwrap();
    assert_eq!(engine.drivetrain(), Some(ratio));
    assert_eq!(engine.samples().len(), 3);
    for (engine, live) in engine.samples().iter().zip(live.samples()) {
        let (new, old) = (engine.reading.calculation, live.reading.calculation);
        assert_eq!((new.load, new.force), (old.load, old.force));
        assert_eq!(new.pump_torque, old.torque);
        let torque = old.torque.newton_meters() / 10.0;
        assert_eq!(new.torque.newton_meters(), torque);
        assert_eq!(engine.reading.rpm, live.reading.rpm);
        assert_eq!((engine.elapsed, engine.source), (live.elapsed, live.source));
    }
    assert_eq!(engine.max_torque(), Some(&engine.samples()[0]));
    assert_eq!(engine.max_power(), Some(&engine.samples()[1]));
    assert_eq!(engine.status(), live.status());
    assert_eq!(engine.ended_at(), live.ended_at());
    assert_eq!(
        (engine.counts(), engine.skipped()),
        (live.counts(), live.skipped())
    );
}

/// 5 kg, 0.6 m and 9000 RPM, with values calculated independently.
#[test]
fn every_measurement_gives_the_power_of_its_own_gear() {
    let mut session = ready_session();
    let settings = [
        Command::SetArm(meters(0.6)),
        Command::SetDrivetrain(Drivetrain::from_gear(
            Gear::new(6).unwrap(),
            Chain::default(),
        )),
    ];
    for command in settings {
        session.execute(ms(0), command).unwrap();
    }
    let load = || fresh(-5000.0);
    start(&mut session, 10).unwrap();
    receive(&mut session, 200, frame(9000.0, load(), 1200, 5));
    session.execute(ms(210), Command::Stop).unwrap();
    let fifth_gear = Drivetrain::from_gear(Gear::new(5).unwrap(), Chain::default());
    session
        .execute(ms(220), Command::SetDrivetrain(fifth_gear))
        .unwrap();
    // The finished measurement keeps its gear, and the current numbers do not.
    let preview = receive(&mut session, 400, frame(9000.0, load(), 1400, 6));
    start(&mut session, 410).unwrap();
    receive(&mut session, 600, frame(9000.0, load(), 1600, 7));
    let power = |index: usize| {
        let sample = &session.measurements()[index].samples()[0];
        sample.reading.calculation.power.metric_horsepower()
    };
    assert!((power(0) - 2.776973).abs() <= 1e-6, "{}", power(0));
    assert!((power(1) - 2.459477).abs() <= 1e-6, "{}", power(1));
    let preview = preview.preview.unwrap().calculation.power;
    assert_eq!(preview.metric_horsepower(), power(1));
}

/// Otherwise a missing gear would silently give a power about 13 times too high.
#[test]
fn reading_without_a_gear_has_no_torque_and_power() {
    for (mut session, is_calculated) in [
        (Session::new(), false),
        (Session::under_algorithm_1(), true),
    ] {
        session
            .execute(ms(0), Command::SetArm(meters(0.5)))
            .unwrap();
        let report = receive(&mut session, 0, frame(3000.0, fresh(LOAD), 1000, 4));
        assert_eq!(report.preview.is_some(), is_calculated);
        assert_eq!(start(&mut session, 10).is_ok(), is_calculated);
    }
}
