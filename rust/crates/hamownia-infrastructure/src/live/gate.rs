use super::tare::{LineFormat, TareMonitor};
use crate::arduino_protocol::DecodedLine;
use hamownia_core::{Rejection, Session};
use std::time::Duration;

/// Decides whether an operator may start a measurement.
///
/// The session alone would accept a frame sent before the restart that follows
/// the connection. The end of the tare alone does not tell whether the last
/// reading is still fresh. Every program with a Start button must therefore ask
/// this gate, and show its answer. Times count from the connection.
#[derive(Debug, Default)]
pub struct StartGate {
    tare: TareMonitor,
}

/// Why a measurement cannot start now. The arm length is not checked here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReady {
    /// The device may still tare, so the load must stay off.
    Taring,
    /// The session would reject the Start.
    Session(Rejection),
}

impl StartGate {
    /// Call after every read, also one without data.
    pub fn pass_time(&mut self, at: Duration) {
        self.tare.check(at);
    }

    /// Call after [`StartGate::pass_time`] with the same time for all received bytes.
    pub fn receive(&mut self, at: Duration, lines: impl IntoIterator<Item = DecodedLine>) {
        self.tare.receive(at, lines);
    }

    /// Of the last reading. The RPM/G format never allows a Start.
    pub fn format(&self) -> Option<LineFormat> {
        self.tare.format()
    }

    /// The session must have received the same lines.
    pub fn check(&self, session: &Session, at: Duration) -> Result<(), NotReady> {
        if !self.tare.is_finished() {
            return Err(NotReady::Taring);
        }
        session.readiness(at).map_err(NotReady::Session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arduino_protocol::FrameDecoder;
    use hamownia_core::{Command, Meters};

    const READY: Result<(), NotReady> = Ok(());
    const TARING: Result<(), NotReady> = Err(NotReady::Taring);
    const NO_READING: Result<(), NotReady> = Err(NotReady::Session(Rejection::NoFreshReading));

    struct Device {
        gate: StartGate,
        session: Session,
        decoder: FrameDecoder,
    }

    impl Device {
        fn new() -> Self {
            let mut session = Session::new();
            let arm = Command::SetArm(Meters::new(0.5).unwrap());
            session.execute(Duration::ZERO, arm).unwrap();
            Self {
                gate: StartGate::default(),
                session,
                decoder: FrameDecoder::default(),
            }
        }

        /// Two frames in the OK state, with SEQ 9 and 10. The second comes at 2000 ms.
        fn ready() -> Self {
            let mut device = Self::new();
            assert_eq!(device.receive(1800, "1800 9 OK"), TARING);
            assert_eq!(device.receive(2000, "2000 10 OK"), READY);
            device
        }

        /// "2000 10 OK" is a frame with MS 2000 and SEQ 10. An empty text only
        /// passes time.
        fn receive(&mut self, at_ms: u64, text: &str) -> Result<(), NotReady> {
            let at = Duration::from_millis(at_ms);
            self.gate.pass_time(at);
            if !text.is_empty() {
                let line = match text.split(' ').collect::<Vec<_>>()[..] {
                    [ms, sequence, state] => {
                        format!("RPM:0.0;G:0.3;MS:{ms};SEQ:{sequence};STATE:{state}\r\n")
                    }
                    _ => format!("{text}\r\n"),
                };
                let lines = self.decoder.feed(line.as_bytes());
                for line in &lines {
                    self.session.apply(at, line.event());
                }
                self.gate.receive(at, lines);
            }
            self.gate.check(&self.session, at)
        }
    }

    #[test]
    fn frame_from_before_the_restart_does_not_allow_a_start() {
        let mut device = Device::new();
        for (at, text, expected) in [
            (10, "60000 300 OK", TARING),
            (500, "", TARING),
            (1500, "0 0 TARING", TARING),
            (1700, "200 1 TARING", TARING),
            (1800, "TARE_OK", TARING),
            (1900, "400 2 OK", TARING),
            (2100, "600 3 OK", READY),
        ] {
            assert_eq!(device.receive(at, text), expected, "{at} {text}");
        }
        let start = device
            .session
            .execute(Duration::from_millis(2100), Command::Start);
        assert_eq!(start, Ok(None));
    }

    #[test]
    fn damaged_device_time_blocks_the_start_for_one_frame() {
        let mut device = Device::ready();
        assert_eq!(device.receive(2200, "220 11 OK"), NO_READING);
        assert_eq!(device.receive(2400, "2400 12 OK"), READY);
    }

    #[test]
    fn reading_allows_a_start_for_less_than_a_second() {
        let mut device = Device::ready();
        assert_eq!(device.receive(2999, ""), READY);
        // A longer break may hide a restart with another tare.
        assert_eq!(device.receive(3000, ""), TARING);
        assert_eq!(device.receive(3200, "3200 16 OK"), TARING);
        assert_eq!(device.receive(3400, "3400 17 OK"), READY);
    }

    #[test]
    fn old_reading_does_not_allow_a_start_although_other_lines_arrive() {
        let mut device = Device::ready();
        assert_eq!(device.receive(2500, "damaged"), READY);
        assert_eq!(device.receive(2999, "damaged"), READY);
        let too_old = Err(NotReady::Session(Rejection::ReadingTooOld));
        assert_eq!(device.receive(3000, "damaged"), too_old);
        assert_eq!(device.receive(3200, "3200 16 OK"), READY);
    }

    #[test]
    fn stale_load_blocks_the_start_until_the_next_reading() {
        let mut device = Device::ready();
        assert_eq!(device.receive(2200, "2200 11 STALE"), NO_READING);
        assert_eq!(device.receive(2400, "2400 12 OK"), READY);
    }

    #[test]
    fn another_tare_needs_two_readings_after_it() {
        let mut device = Device::ready();
        assert_eq!(device.receive(2200, "2200 11 TARING"), TARING);
        assert_eq!(device.receive(2400, "2400 12 OK"), TARING);
        assert_eq!(device.receive(2600, "2600 13 OK"), READY);
    }
}
