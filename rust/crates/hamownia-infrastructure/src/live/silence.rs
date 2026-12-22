use std::time::Duration;

/// The board restarts and tares at the beginning of a connection.
const FIRST_WARNING: Duration = Duration::from_secs(10);
const LIMIT: Duration = Duration::from_secs(1);
/// A tare may stop the transmission, so the next line gets more time.
const LIMIT_AFTER_TARE: Duration = Duration::from_secs(5);

/// Reports each silence of the device once. Times count from the connection.
#[derive(Debug, Default)]
pub struct SilenceMonitor {
    last_data: Duration,
    tare_sent_at: Option<Duration>,
    warned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SilenceChange {
    Began,
    /// Contains the whole time without data.
    Ended(Duration),
}

impl SilenceMonitor {
    /// Call after every read, also one without data.
    pub fn check(&mut self, at: Duration) -> Option<SilenceChange> {
        let limit = match self.tare_sent_at {
            Some(sent_at) => sent_at + LIMIT_AFTER_TARE,
            None => self.last_data + LIMIT,
        };
        let begins = !self.warned && at >= limit.max(FIRST_WARNING);
        self.warned |= begins;
        begins.then_some(SilenceChange::Began)
    }

    /// Call after [`SilenceMonitor::check`] with the same time.
    pub fn receive(&mut self, at: Duration, completes_line: bool) -> Option<SilenceChange> {
        let silence = at - self.last_data;
        self.last_data = at;
        if completes_line {
            self.tare_sent_at = None;
        }
        std::mem::take(&mut self.warned).then_some(SilenceChange::Ended(silence))
    }

    pub fn tare_sent(&mut self, at: Duration) {
        self.tare_sent_at = Some(at);
    }

    pub fn is_silent(&self) -> bool {
        self.warned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    const BEGAN: Option<SilenceChange> = Some(SilenceChange::Began);

    #[test]
    fn startup_gets_ten_seconds_even_after_a_piece_of_an_old_line() {
        for received in [None, Some(ms(10))] {
            let mut monitor = SilenceMonitor::default();
            if let Some(at) = received {
                assert_eq!(monitor.receive(at, false), None);
            }
            assert_eq!(monitor.check(ms(9_999)), None);
            assert_eq!(monitor.check(ms(10_000)), BEGAN);
            assert_eq!(monitor.check(ms(60_000)), None);
        }
    }

    #[test]
    fn later_silence_is_reported_once_after_a_second() {
        let mut monitor = SilenceMonitor::default();
        assert_eq!(monitor.receive(ms(20_000), true), None);
        assert_eq!(monitor.check(ms(20_999)), None);
        assert_eq!(monitor.check(ms(21_000)), BEGAN);
        assert_eq!(monitor.check(ms(21_020)), None);
        let ended = SilenceChange::Ended(ms(3_200));
        assert_eq!(monitor.receive(ms(23_200), false), Some(ended));
        assert_eq!(monitor.check(ms(24_199)), None);
        assert_eq!(monitor.check(ms(24_200)), BEGAN);
    }

    #[test]
    fn requested_tare_allows_five_seconds_until_the_next_line() {
        let mut monitor = SilenceMonitor::default();
        monitor.receive(ms(20_000), true);
        monitor.tare_sent(ms(20_010));
        // A piece of a line does not end the longer limit.
        monitor.receive(ms(20_020), false);
        assert_eq!(monitor.check(ms(25_009)), None);
        assert_eq!(monitor.check(ms(25_010)), BEGAN);

        let mut monitor = SilenceMonitor::default();
        monitor.tare_sent(ms(20_000));
        assert_eq!(monitor.receive(ms(22_000), true), None);
        assert_eq!(monitor.check(ms(22_999)), None);
        assert_eq!(monitor.check(ms(23_000)), BEGAN);
    }
}
