use crate::{DeviceCommand, Rejection};
use std::time::Duration;

/// From this age a reading no longer allows a Start and is not a current one.
// Provisional limit to be verified on the test stand. It is unrelated to the
// 200 ms reading age enforced by the firmware.
pub const MAX_READING_AGE: Duration = Duration::from_millis(1000);

/// Decides whether the latest device data allows a measurement to start.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Readiness {
    fresh_reading_at: Option<Duration>,
    tare: Confirmation,
    rpm_reset: Confirmation,
}

/// Tracks one kind of device command from its request to the device reply.
#[derive(Debug, Default, PartialEq)]
struct Confirmation {
    being_sent: bool,
    awaited: bool,
}

impl Readiness {
    pub(crate) fn check(&self, at: Duration) -> Result<(), Rejection> {
        if self.awaits_confirmation() {
            return Err(Rejection::AwaitingConfirmation);
        }
        let received_at = self.fresh_reading_at.ok_or(Rejection::NoFreshReading)?;
        if at.saturating_sub(received_at) >= MAX_READING_AGE {
            return Err(Rejection::ReadingTooOld);
        }
        Ok(())
    }

    pub(crate) fn accept_reading(&mut self, at: Duration) {
        self.fresh_reading_at = Some(at);
    }

    /// Also follows every send result and confirmation. The device may have sent
    /// an earlier reading before it processed the command.
    pub(crate) fn revoke(&mut self) {
        self.fresh_reading_at = None;
    }

    /// Blocks readiness until the send result is known.
    pub(crate) fn begin(&mut self, command: DeviceCommand) {
        self.confirmation(command).being_sent = true;
    }

    /// A failed attempt expects no reply, but an earlier successful one still does.
    pub(crate) fn finish_sending(&mut self, command: DeviceCommand, succeeded: bool) {
        self.revoke();
        let confirmation = self.confirmation(command);
        confirmation.being_sent = false;
        confirmation.awaited |= succeeded;
    }

    /// Also handles the unsolicited reply after the automatic tare at power-up.
    pub(crate) fn confirm(&mut self, command: DeviceCommand) {
        self.revoke();
        self.confirmation(command).awaited = false;
    }

    fn awaits_confirmation(&self) -> bool {
        [&self.tare, &self.rpm_reset]
            .iter()
            .any(|confirmation| confirmation.being_sent || confirmation.awaited)
    }

    fn confirmation(&mut self, command: DeviceCommand) -> &mut Confirmation {
        match command {
            DeviceCommand::Tare => &mut self.tare,
            DeviceCommand::ResetRpm => &mut self.rpm_reset,
        }
    }
}
