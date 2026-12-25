use std::time::Duration;

/// The board restarts and tares at the beginning of a connection.
const FIRST_WARNING: Duration = Duration::from_secs(10);
const LIMIT: Duration = Duration::from_secs(1);
/// The old firmware sends nothing during a tare. To be removed with the support
/// for the RPM/G format in live recordings.
const RPM_G_TARE: Duration = Duration::from_secs(5);

/// Reports each silence of the device once. Times count from the connection.
#[derive(Debug)]
pub struct SilenceMonitor {
    last_data: Duration,
    /// No silence is reported before this time.
    tolerated_until: Duration,
    warned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SilenceChange {
    Began,
    /// Contains the whole time without data.
    Ended(Duration),
}

impl Default for SilenceMonitor {
    fn default() -> Self {
        Self {
            last_data: Duration::ZERO,
            tolerated_until: FIRST_WARNING,
            warned: false,
        }
    }
}

impl SilenceMonitor {
    /// Call after every read, also one without data.
    pub fn check(&mut self, at: Duration) -> Option<SilenceChange> {
        let limit = (self.last_data + LIMIT).max(self.tolerated_until);
        let begins = !self.warned && at >= limit;
        self.warned |= begins;
        begins.then_some(SilenceChange::Began)
    }

    /// Call after [`SilenceMonitor::check`] with the same time, unless only raw
    /// sensor data came.
    pub fn receive(&mut self, at: Duration) -> Option<SilenceChange> {
        let silence = at - self.last_data;
        self.last_data = at;
        std::mem::take(&mut self.warned).then_some(SilenceChange::Ended(silence))
    }

    pub fn rpm_g_tare_sent(&mut self, at: Duration) {
        self.tolerated_until = self.tolerated_until.max(at + RPM_G_TARE);
    }

    /// The device already sends readings, so every silence matters.
    pub fn startup_finished(&mut self) {
        self.tolerated_until = Duration::ZERO;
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
                assert_eq!(monitor.receive(at), None);
            }
            assert_eq!(monitor.check(ms(9_999)), None);
            assert_eq!(monitor.check(ms(10_000)), BEGAN);
            assert_eq!(monitor.check(ms(60_000)), None);
        }
    }

    #[test]
    fn later_silence_is_reported_once_after_a_second() {
        let mut monitor = SilenceMonitor::default();
        assert_eq!(monitor.receive(ms(20_000)), None);
        assert_eq!(monitor.check(ms(20_999)), None);
        assert_eq!(monitor.check(ms(21_000)), BEGAN);
        assert_eq!(monitor.check(ms(21_020)), None);
        let ended = SilenceChange::Ended(ms(3_200));
        assert_eq!(monitor.receive(ms(23_200)), Some(ended));
        assert_eq!(monitor.check(ms(24_199)), None);
        assert_eq!(monitor.check(ms(24_200)), BEGAN);
    }

    #[test]
    fn finished_startup_ends_its_tolerance() {
        let mut monitor = SilenceMonitor::default();
        monitor.receive(ms(1_400));
        monitor.startup_finished();
        assert_eq!(monitor.check(ms(2_399)), None);
        assert_eq!(monitor.check(ms(2_400)), BEGAN);
    }

    #[test]
    fn rpm_g_tare_allows_five_seconds_even_after_a_line_already_on_its_way() {
        let mut monitor = SilenceMonitor::default();
        monitor.receive(ms(20_000));
        monitor.rpm_g_tare_sent(ms(20_000));
        assert_eq!(monitor.receive(ms(20_010)), None);
        assert_eq!(monitor.check(ms(24_999)), None);
        assert_eq!(monitor.check(ms(25_000)), BEGAN);

        // Later the usual limit applies again.
        let mut monitor = SilenceMonitor::default();
        monitor.rpm_g_tare_sent(ms(20_000));
        assert_eq!(monitor.receive(ms(24_900)), None);
        assert_eq!(monitor.check(ms(25_899)), None);
        assert_eq!(monitor.check(ms(25_900)), BEGAN);
    }
}
