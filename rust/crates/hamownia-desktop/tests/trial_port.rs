//! The simulated device of the trial window gives the promised results.
#![cfg(test)]

#[path = "../examples/test_window/faults.rs"]
mod faults;
#[path = "../examples/test_window/port.rs"]
mod port;

use eframe::egui::accesskit::Role;
use eframe::egui::{Ui, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use faults::Fault;
use hamownia_core::{MeasurementStatus, Meters};
use hamownia_desktop::{App, NewFile, Setup};
use hamownia_infrastructure::live::{
    BatchWriter, OperatorRequest, QUEUE_CAPACITY, SessionState, SharedState, Storage, control,
};
use hamownia_infrastructure::serial::{DevicePort, Ports};
use hamownia_infrastructure::session_file::{Entry, MeasurementResult, SessionFileError};
use std::cell::Cell;
use std::io::{self, Read, Write};
use std::path::PathBuf;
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
        let Some((at, line)) = self.lines.next() else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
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

/// Two measurements as announced for the trial window. Calls `see` with every
/// state and returns the last one.
fn measure(fault: Fault, mut see: impl FnMut(&SessionState)) -> SessionState {
    let clock = Cell::new(Duration::ZERO);
    let port = FastPort {
        clock: &clock,
        lines: fault.lines(),
    };
    let shared = SharedState::default();
    let mut state = SessionState::default();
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
            see(&state);
            let due = requests.next_if(|(at, _)| Duration::from_secs(*at) <= state.at);
            due.map(|(_, request)| request)
        },
    );
    shared.read(&mut state);
    state
}

#[test]
fn weaker_and_stronger_run_have_the_announced_maxima() {
    let mut ready_at = None;
    let state = measure(Fault::None, |state| {
        if state.readiness.is_ok() && ready_at.is_none() {
            ready_at = Some(state.at);
        }
    });
    let ready_at = ready_at.unwrap();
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

/// Every failure of the device comes after the full first run, during the second.
#[test]
fn failures_of_the_device_come_in_the_second_measurement() {
    use MeasurementStatus::{ConnectionLost, DeviceRestarted, Stopped};
    for (fault, status) in [
        (Fault::Silence, Stopped),
        (Fault::Restart, DeviceRestarted),
        (Fault::LostPort, ConnectionLost),
    ] {
        let mut breaks = 0;
        let mut tares_again = false;
        let state = measure(fault, |state| {
            breaks = state.curve.iter().filter(|point| point.starts_line).count();
            tares_again |= state.at > Duration::from_secs(31) && state.readiness.is_err();
        });
        let [first, second] = state.measurements[..] else {
            panic!("{fault:?}: {:?}", state.measurements);
        };
        assert_eq!(
            (first.status, second.status),
            (Stopped, status),
            "{fault:?}"
        );
        assert_eq!(first.max_torque.map(|peak| peak.rpm), Some(6000.0));
        assert!(second.samples > 20 && second.samples < first.samples);
        assert_eq!(
            breaks,
            if fault == Fault::Silence { 2 } else { 1 },
            "{fault:?}"
        );
        assert_eq!(tares_again, fault != Fault::LostPort, "{fault:?}");
    }
}

#[test]
fn old_firmware_allows_no_measurement() {
    let state = measure(Fault::OldFirmware, |state| {
        assert!(state.readiness.is_err());
    });
    assert!(state.old_firmware && state.measurements.is_empty());
}

#[test]
fn every_trial_port_can_be_chosen_without_scrolling() {
    let app = App::new(Setup {
        ports: port::TrialPorts,
        create_file: Box::new(|_| NewFile {
            path: PathBuf::new(),
            writer: Ok(Box::new(Nowhere)),
        }),
        banner: None,
        session_ended: Box::new(|_| {}),
    });
    let draw = |ui: &mut Ui, app: &mut App<port::TrialPorts>| app.draw(ui);
    let builder = Harness::builder().with_size(vec2(1280.0, 720.0));
    let mut window = builder.build_ui_state(draw, app);
    for fault in Fault::ALL {
        window.get_by_role(Role::ComboBox).click();
        window.run();
        let name = fault.port_name();
        window.get_by_role_and_label(Role::Button, &name).click();
        window.run();
        let chosen = window.get_by_role(Role::ComboBox).value();
        assert_eq!(chosen.as_deref(), Some(name.as_str()));
    }
}

/// The real clock, but only until the first line.
#[test]
fn port_waits_like_a_serial_one() {
    let ports = port::TrialPorts;
    let listed = ports.list().unwrap();
    for (port, fault) in listed.iter().zip(Fault::ALL) {
        assert_eq!(Fault::of_port(&port.name), fault);
    }
    let (mut port, info) = ports.open(&listed[0].name).unwrap();
    assert_eq!(info.name, "PRÓBNY");
    let mut buffer = [0; 4096];
    let count = port.read(&mut buffer).unwrap();
    assert!(buffer[..count].starts_with(b"RPM:0.0;G:0.0;MS:60000;SEQ:300;STATE:OK"));
    let waited = port.read(&mut buffer).unwrap_err();
    assert_eq!(waited.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn failure_of_the_disk_is_added_to_its_own_port_only() {
    let writer = |fault: Fault| {
        let file = NewFile {
            path: PathBuf::new(),
            writer: Ok(Box::new(Nowhere)),
        };
        fault.apply_to(file).writer
    };
    for fault in Fault::ALL {
        assert_eq!(writer(fault).is_err(), fault == Fault::NoFile, "{fault:?}");
    }
    // The storage fails later, in the first measurement.
    assert!(
        writer(Fault::FailedStorage)
            .unwrap()
            .append(&[], &[])
            .is_ok()
    );
}
