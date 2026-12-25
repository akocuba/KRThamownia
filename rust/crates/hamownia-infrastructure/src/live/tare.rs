use crate::arduino_protocol::{DecodedLine, Message};
use hamownia_core::{DeviceCommand, DeviceFrame, Grams, LoadStatus, RESTART_STEP};
use std::time::Duration;

/// The RPM/G format does not tell when a tare ends, so these times must cover it.
const RPM_G_STARTUP: Duration = Duration::from_secs(10);
const RPM_G_REQUESTED: Duration = Duration::from_secs(5);
const CONFIRMATION_LIMIT: Duration = Duration::from_secs(5);
/// A longer gap may hide a restart, and with it another tare.
const MAX_GAP: Duration = Duration::from_secs(1);

/// Tells when the load cell may be loaded. A load put on during a tare becomes
/// part of the zero, and all later readings are wrong by it.
///
/// Extended frames must show two OK states in a row. RPM/G lines carry no state,
/// so the time of a tare must pass. Times count from the connection.
#[derive(Debug, Default)]
pub struct TareMonitor {
    stage: Stage,
    finished: bool,
    /// The connection, or the return of data after a possible restart.
    counting_from: Duration,
    returns_after_silence: bool,
    last_data: Duration,
    format: Option<LineFormat>,
    last_sequence: Option<u32>,
    /// Sequence number of the previous line, if it was a frame in the OK state.
    previous_ok: Option<u32>,
    /// Time of the previous line, if it was a reading in the RPM/G format.
    previous_rpm_g: Option<Duration>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum Stage {
    /// Waiting for the tare made by the sketch on its own at startup.
    #[default]
    Startup,
    Requested {
        sent_at: Duration,
        confirmed: bool,
        warned: bool,
    },
    /// The requested tare could not be sent, so its end will never be known.
    NotSent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineFormat {
    RpmG,
    Extended,
}

/// A tare sent on request, until the load is allowed after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestedTare {
    Awaited,
    /// The device did not confirm it in time, but still may.
    Unconfirmed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TareChange {
    Finished {
        load: Grams,
        format: LineFormat,
    },
    /// The device may have restarted after [`TareChange::Finished`].
    Invalidated,
    /// The device sends extended frames, but did not confirm the request in time.
    Unconfirmed,
}

impl TareMonitor {
    /// Call after every read, also one without data.
    pub fn check(&mut self, at: Duration) -> Option<TareChange> {
        if self.finished && self.is_silent(at) {
            self.returns_after_silence = true;
            return self.invalidate(at);
        }
        if let Stage::Requested {
            sent_at,
            confirmed: false,
            warned: warned @ false,
        } = &mut self.stage
            && self.format == Some(LineFormat::Extended)
            && at >= *sent_at + CONFIRMATION_LIMIT
        {
            *warned = true;
            return Some(TareChange::Unconfirmed);
        }
        None
    }

    /// Call after [`TareMonitor::check`] with the same time for all received
    /// bytes, unless they hold only raw sensor data.
    pub fn receive(
        &mut self,
        at: Duration,
        lines: impl IntoIterator<Item = DecodedLine>,
    ) -> Vec<TareChange> {
        self.last_data = at;
        if std::mem::take(&mut self.returns_after_silence) {
            self.counting_from = at;
        }
        lines
            .into_iter()
            .filter(|line| !line.is_raw())
            .filter_map(|line| match line.content {
                Ok(Message::Frame(frame)) => self.receive_frame(at, frame),
                Ok(Message::LegacyReading { load, .. }) => self.receive_rpm_g(at, load),
                Ok(Message::Confirmation(DeviceCommand::Tare)) => {
                    self.previous_ok = None;
                    if let Stage::Requested { confirmed, .. } = &mut self.stage {
                        *confirmed = true;
                    }
                    None
                }
                Ok(Message::Confirmation(DeviceCommand::ResetRpm) | Message::Raw(_)) => None,
                Err(_) => {
                    self.previous_ok = None;
                    self.previous_rpm_g = None;
                    None
                }
            })
            .collect()
    }

    /// The program sent a tare after [`TareChange::Finished`]. Its end is now
    /// awaited instead.
    pub fn tare_sent(&mut self, at: Duration) {
        self.stage = Stage::Requested {
            sent_at: at,
            confirmed: false,
            warned: false,
        };
        self.restart_counting();
    }

    pub fn sending_failed(&mut self) {
        self.stage = Stage::NotSent;
        self.restart_counting();
    }

    /// For a program whose operator may repeat the request. Unlike after
    /// [`TareMonitor::sending_failed`], the next readings allow the load again,
    /// unless an earlier request still waits for its confirmation.
    pub fn sending_failed_but_repeatable(&mut self) {
        if self.requested().is_none() {
            self.stage = Stage::Startup;
        }
        self.restart_counting();
    }

    pub fn requested(&self) -> Option<RequestedTare> {
        match self.stage {
            Stage::Requested {
                confirmed: false,
                warned: true,
                ..
            } => Some(RequestedTare::Unconfirmed),
            Stage::Requested { .. } if !self.finished => Some(RequestedTare::Awaited),
            _ => None,
        }
    }

    pub fn is_silent(&self, at: Duration) -> bool {
        at - self.last_data >= MAX_GAP
    }

    /// Of the last reading.
    pub fn format(&self) -> Option<LineFormat> {
        self.format
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Whether the load is allowed and the last line was a frame in the OK state.
    pub fn is_ready(&self) -> bool {
        self.finished && self.previous_ok.is_some()
    }

    fn receive_frame(&mut self, at: Duration, frame: DeviceFrame) -> Option<TareChange> {
        self.format = Some(LineFormat::Extended);
        self.previous_rpm_g = None;
        let restarted = (self.last_sequence.replace(frame.sequence))
            .is_some_and(|last| frame.sequence.wrapping_sub(last) >= RESTART_STEP);
        if self.finished && (restarted || frame.load == LoadStatus::Taring) {
            let change = self.invalidate(at);
            self.note_ok_state(&frame);
            return change;
        }
        let previous_ok = self.previous_ok;
        self.note_ok_state(&frame);
        let consecutive = previous_ok == Some(frame.sequence.wrapping_sub(1));
        let awaited = match self.stage {
            Stage::Startup => true,
            Stage::Requested { confirmed, .. } => confirmed,
            Stage::NotSent => false,
        };
        match frame.load {
            LoadStatus::Fresh(load) if consecutive && awaited => {
                self.finish(load, LineFormat::Extended)
            }
            _ => None,
        }
    }

    fn note_ok_state(&mut self, frame: &DeviceFrame) {
        let ok = matches!(frame.load, LoadStatus::Fresh(_));
        self.previous_ok = ok.then_some(frame.sequence);
    }

    fn receive_rpm_g(&mut self, at: Duration, load: Grams) -> Option<TareChange> {
        self.format = Some(LineFormat::RpmG);
        self.previous_ok = None;
        let consecutive = (self.previous_rpm_g.replace(at)).is_some_and(|last| at - last < MAX_GAP);
        let tare_time_passed = match self.stage {
            Stage::Startup => at >= self.counting_from + RPM_G_STARTUP,
            Stage::Requested { sent_at, .. } => at >= sent_at + RPM_G_REQUESTED,
            Stage::NotSent => false,
        };
        if consecutive && tare_time_passed {
            self.finish(load, LineFormat::RpmG)
        } else {
            None
        }
    }

    fn finish(&mut self, load: Grams, format: LineFormat) -> Option<TareChange> {
        let first = !std::mem::replace(&mut self.finished, true);
        first.then_some(TareChange::Finished { load, format })
    }

    /// A restarted sketch tares on its own again, whatever was requested before.
    fn invalidate(&mut self, at: Duration) -> Option<TareChange> {
        self.stage = Stage::Startup;
        self.counting_from = at;
        self.restart_counting();
        Some(TareChange::Invalidated)
    }

    fn restart_counting(&mut self) {
        self.finished = false;
        self.previous_ok = None;
        self.previous_rpm_g = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arduino_protocol::FrameDecoder;

    const RPM_G: &str = "RPM:0.0;G:0.3";

    /// Feeds lines at the given milliseconds and returns the changes with their
    /// times. "7 OK" is a frame with SEQ 7, and an empty text only passes time.
    fn run(monitor: &mut TareMonitor, steps: &[(u64, &str)]) -> Vec<(u64, &'static str)> {
        let mut results = Vec::new();
        for &(ms, text) in steps {
            let at = Duration::from_millis(ms);
            let mut changes = Vec::from_iter(monitor.check(at));
            if !text.is_empty() {
                let line = match text.split_once(' ') {
                    Some((sequence, state)) => {
                        format!("RPM:0.0;G:0.3;MS:1;SEQ:{sequence};STATE:{state}\r\n")
                    }
                    None => format!("{text}\r\n"),
                };
                let lines = FrameDecoder::default().feed(line.as_bytes());
                changes.extend(monitor.receive(at, lines));
            }
            results.extend(changes.into_iter().map(|change| {
                let name = match change {
                    TareChange::Finished { load, .. } => {
                        assert_eq!(load.value(), 0.3);
                        "finished"
                    }
                    TareChange::Invalidated => "invalidated",
                    TareChange::Unconfirmed => "unconfirmed",
                };
                (ms, name)
            }));
        }
        results
    }

    #[test]
    fn frame_from_before_the_restart_does_not_end_the_tare() {
        let steps = [
            (10, "300 OK"),
            (1500, "0 TARING"),
            (1700, "1 TARING"),
            (1800, "TARE_OK"),
            (1900, "2 OK"),
            (2100, "3 OK"),
            (2300, "4 OK"),
        ];
        assert_eq!(
            run(&mut TareMonitor::default(), &steps),
            [(2100, "finished")]
        );
    }

    #[test]
    fn only_two_consecutive_ok_frames_end_the_tare() {
        for interruption in ["11 STALE", "damaged", "11 TARING", "RPM:0.0;G:0.3"] {
            let steps = [
                (2000, "10 OK"),
                (2200, interruption),
                (2400, "12 OK"),
                (2600, "13 OK"),
            ];
            let changes = run(&mut TareMonitor::default(), &steps);
            assert_eq!(changes, [(2600, "finished")], "{interruption}");
        }
        // A missing frame may have had another state.
        let steps = [(2000, "10 OK"), (2400, "12 OK"), (2600, "13 OK")];
        assert_eq!(
            run(&mut TareMonitor::default(), &steps),
            [(2600, "finished")]
        );
    }

    #[test]
    fn restart_after_the_message_requires_another_tare() {
        let finished = [(2000, "10 OK"), (2200, "11 OK")];
        for (restart, from) in [
            (vec![(2400, "0 TARING")], 2400),
            // A tare requested by another program, without a restart.
            (vec![(2400, "12 TARING")], 2400),
            (vec![(2400, "0 OK")], 2400),
            (vec![(3199, ""), (3200, "")], 3200),
        ] {
            let mut monitor = TareMonitor::default();
            assert_eq!(run(&mut monitor, &finished), [(2200, "finished")]);
            assert_eq!(run(&mut monitor, &restart), [(from, "invalidated")]);
            assert!(!monitor.is_finished());
            let again = [(6000, "20 TARING"), (6200, "21 OK"), (6400, "22 OK")];
            assert_eq!(run(&mut monitor, &again), [(6400, "finished")]);
        }
    }

    #[test]
    fn rpm_g_waits_ten_seconds_from_the_connection() {
        let steps = [
            (10, RPM_G),
            (4600, RPM_G),
            (4800, RPM_G),
            (9800, RPM_G),
            (9999, RPM_G),
            (10_000, RPM_G),
            (10_200, RPM_G),
        ];
        let changes = run(&mut TareMonitor::default(), &steps);
        assert_eq!(changes, [(10_000, "finished")]);
        // A gap between the lines may hide a restart.
        let steps = [(9000, RPM_G), (10_500, RPM_G), (10_700, RPM_G)];
        let changes = run(&mut TareMonitor::default(), &steps);
        assert_eq!(changes, [(10_700, "finished")]);
        let steps = [(9001, RPM_G), (10_000, RPM_G)];
        let changes = run(&mut TareMonitor::default(), &steps);
        assert_eq!(changes, [(10_000, "finished")]);
    }

    #[test]
    fn rpm_g_silence_counts_ten_seconds_again_from_the_return() {
        let mut monitor = TareMonitor::default();
        let steps = [(9900, RPM_G), (10_000, RPM_G), (10_999, "")];
        assert_eq!(run(&mut monitor, &steps), [(10_000, "finished")]);
        let steps = [
            (11_000, ""),
            (14_000, RPM_G),
            (14_200, RPM_G),
            (23_900, RPM_G),
            (23_999, RPM_G),
            (24_000, RPM_G),
        ];
        assert_eq!(
            run(&mut monitor, &steps),
            [(11_000, "invalidated"), (24_000, "finished")]
        );
    }

    #[test]
    fn requested_tare_needs_a_confirmation_and_two_frames() {
        let mut monitor = TareMonitor::default();
        run(&mut monitor, &[(2000, "10 OK"), (2200, "11 OK")]);
        monitor.tare_sent(Duration::from_millis(2200));
        assert!(!monitor.is_finished());
        let steps = [
            (2210, "12 OK"),
            (2400, "13 OK"),
            (2600, "14 TARING"),
            (4400, "TARE_OK"),
            (4600, "15 OK"),
            (4800, "16 OK"),
        ];
        assert_eq!(run(&mut monitor, &steps), [(4800, "finished")]);
    }

    #[test]
    fn missing_confirmation_is_reported_once_and_forbids_the_load() {
        let mut monitor = TareMonitor::default();
        run(&mut monitor, &[(2000, "10 OK"), (2200, "11 OK")]);
        monitor.tare_sent(Duration::from_millis(2200));
        let steps = [
            (7100, "12 OK"),
            (7199, "13 OK"),
            (7200, "14 OK"),
            (7400, "15 OK"),
        ];
        assert_eq!(run(&mut monitor, &steps), [(7200, "unconfirmed")]);
    }

    #[test]
    fn rpm_g_waits_five_seconds_after_the_request() {
        let mut monitor = TareMonitor::default();
        run(&mut monitor, &[(9900, RPM_G), (10_000, RPM_G)]);
        monitor.tare_sent(Duration::from_millis(10_000));
        let steps = [
            (10_010, RPM_G),
            (12_100, RPM_G),
            (14_900, RPM_G),
            (14_999, RPM_G),
            (15_000, RPM_G),
        ];
        assert_eq!(run(&mut monitor, &steps), [(15_000, "finished")]);
    }

    #[test]
    fn request_that_was_not_sent_never_allows_the_load() {
        let mut monitor = TareMonitor::default();
        run(&mut monitor, &[(2000, "10 OK"), (2200, "11 OK")]);
        monitor.sending_failed();
        let steps = [
            (2400, "12 OK"),
            (2600, "13 OK"),
            (20_000, RPM_G),
            (20_200, RPM_G),
        ];
        assert_eq!(run(&mut monitor, &steps), []);
    }
}
