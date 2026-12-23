//! The simulated device of the trial window gives the promised results.
#![cfg(test)]

#[path = "../examples/test_window/port.rs"]
mod port;

use hamownia_core::Meters;
use hamownia_infrastructure::live::{
    BatchWriter, OperatorRequest, QUEUE_CAPACITY, SessionState, SharedState, Storage, control,
};
use hamownia_infrastructure::serial::{DevicePort, Ports};
use hamownia_infrastructure::session_file::{Entry, MeasurementResult, SessionFileError};
use std::cell::Cell;
use std::io::{self, Read, Write};
use std::time::Duration;

struct Nowhere;

impl BatchWriter for Nowhere {
    fn append(&mut self, _: &[Entry], _: &[MeasurementResult]) -> Result<(), SessionFileError> {
        Ok(())
    }
}

/// Delivers the same lines without waiting for them.
struct FastPort<'a, L> {
    clock: &'a Cell<Duration>,
    lines: L,
}

impl<L: Iterator<Item = (Duration, String)>> Read for FastPort<'_, L> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let (at, line) = self.lines.next().unwrap();
        self.clock.set(at);
        buffer[..line.len()].copy_from_slice(line.as_bytes());
        Ok(line.len())
    }
}

impl<L> Write for FastPort<'_, L> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<L: Iterator<Item = (Duration, String)>> DevicePort for FastPort<'_, L> {
    fn is_present(&mut self) -> bool {
        true
    }
}

#[test]
fn weaker_and_stronger_run_have_the_announced_maxima() {
    let clock = Cell::new(Duration::ZERO);
    let port = FastPort {
        clock: &clock,
        lines: port::lines(),
    };
    let shared = SharedState::default();
    let mut state = SessionState::default();
    let ready_at = Cell::new(None);
    let mut requests = [
        (4, OperatorRequest::SetArm(Meters::new(0.5).unwrap())),
        (4, OperatorRequest::Start),
        (23, OperatorRequest::Stop),
        (24, OperatorRequest::Start),
        (43, OperatorRequest::Stop),
        (44, OperatorRequest::Disconnect),
    ]
    .into_iter()
    .peekable();
    let storage = Storage::start(Nowhere, QUEUE_CAPACITY);
    control(
        port,
        Ok(storage),
        &shared,
        || clock.get(),
        || {
            shared.read(&mut state);
            if state.readiness.is_ok() && ready_at.get().is_none() {
                ready_at.set(Some(state.at));
            }
            let due = requests.next_if(|(at, _)| Duration::from_secs(*at) <= state.at);
            due.map(|(_, request)| request)
        },
    );
    shared.read(&mut state);
    let ready_at = ready_at.get().unwrap();
    assert!((3..=4).contains(&ready_at.as_secs()), "{ready_at:?}");
    let maxima = state.measurements.iter().map(|measurement| {
        let torque = measurement.max_torque.unwrap();
        let power = measurement.max_power.unwrap();
        format!(
            "{:.2} N·m, {} RPM, {:.2} KM, {} RPM",
            torque.value, torque.rpm, power.value, power.rpm
        )
    });
    assert_eq!(
        maxima.collect::<Vec<_>>(),
        [
            "19.61 N·m, 6000 RPM, 24.43 KM, 10000 RPM",
            "21.57 N·m, 6000 RPM, 26.88 KM, 10000 RPM",
        ]
    );
}

/// The real clock, but only until the first line.
#[test]
fn port_waits_like_a_serial_one() {
    let ports = port::TrialPorts;
    let listed = ports.list().unwrap();
    assert_eq!(listed[0].name, port::PORT_NAME);
    let (mut port, info) = ports.open(&listed[0].name).unwrap();
    assert_eq!(info.name, "PRÓBNY");
    let mut buffer = [0; 4096];
    let count = port.read(&mut buffer).unwrap();
    assert!(buffer[..count].starts_with(b"RPM:0.0;G:0.0;MS:60000;SEQ:300;STATE:OK"));
    let waited = port.read(&mut buffer).unwrap_err();
    assert_eq!(waited.kind(), io::ErrorKind::TimedOut);
}
