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
use hamownia_core::{Chain, Drivetrain, Gear, GearRatio, MeasurementStatus, Meters};
use hamownia_desktop::{App, NewFile, Setup, windows_font};
use hamownia_infrastructure::live::OperatorRequest::{
    Disconnect, SetArm, SetDrivetrain, Start, Stop, Tare,
};
use hamownia_infrastructure::live::{
    BatchWriter, FailedRequest, OperatorRequest, QUEUE_CAPACITY, RequestedTare, SessionState,
    SharedState, Storage, control,
};
use hamownia_infrastructure::serial::{DevicePort, Ports};
use hamownia_infrastructure::session_file::{Entry, MeasurementResult, SessionFileError};
use hamownia_infrastructure::settings::SettingsFile;
use port::TrialDevice;
use std::cell::Cell;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

struct Nowhere;

impl BatchWriter for Nowhere {
    fn append(&mut self, _: &[Entry], _: &[MeasurementResult]) -> Result<(), SessionFileError> {
        Ok(())
    }
}

/// Delivers the same lines without waiting for them.
struct FastPort<'a> {
    clock: &'a Cell<Duration>,
    device: TrialDevice,
}

impl Read for FastPort<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some((at, line)) = self.device.next() else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        self.clock.set(at);
        buffer[..line.len()].copy_from_slice(line.as_bytes());
        Ok(line.len())
    }
}

impl Write for FastPort<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.device.receive(self.clock.get(), bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl DevicePort for FastPort<'_> {
    fn is_present(&mut self) -> bool {
        true
    }
}

fn sixth_gear() -> Drivetrain {
    Drivetrain::from_gear(Gear::new(6).unwrap(), Chain::default())
}

/// Two measurements as announced for the trial window. Calls `see` with every
/// state and returns the last one.
fn measure(fault: Fault, see: impl FnMut(&SessionState)) -> SessionState {
    let requests = [
        (4, SetArm(Meters::new(0.5).unwrap())),
        (4, SetDrivetrain(sixth_gear())),
        (4, Start),
        (23, Stop),
        (24, Start),
        (43, Stop),
        (44, Disconnect),
    ];
    run(fault, &requests, see)
}

/// The times of the requests are in seconds.
fn run(
    fault: Fault,
    requests: &[(u64, OperatorRequest)],
    mut see: impl FnMut(&SessionState),
) -> SessionState {
    let clock = Cell::new(Duration::ZERO);
    let port = FastPort {
        clock: &clock,
        device: TrialDevice::new(fault),
    };
    let shared = SharedState::default();
    let mut state = SessionState::default();
    let mut requests = requests.iter().peekable();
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
            due.map(|(_, request)| *request)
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
    // The second one contains 0.17 N·m of the drift on the pump.
    assert_eq!(
        maxima(&state),
        [
            "1.44 N·m, 6000 RPM, 1.80 KM, 10000 RPM",
            "1.60 N·m, 6000 RPM, 2.00 KM, 10000 RPM",
        ]
    );
}

fn maxima(state: &SessionState) -> Vec<String> {
    let maxima = state.measurements.iter().map(|measurement| {
        let torque = measurement.max_torque.unwrap();
        let power = measurement.max_power.unwrap();
        format!(
            "{:.2} N·m, {} RPM, {:.2} KM, {} RPM",
            torque.value, torque.rpm, power.value, power.rpm
        )
    });
    maxima.collect()
}

#[test]
fn large_load_shows_both_warnings_and_goes_back() {
    let mut warnings: Vec<Option<String>> = Vec::new();
    let mut without_engine = false;
    run(Fault::LargeLoad, &[(43, Disconnect)], |state| {
        let warning = state.load_warning.map(|load| format!("{load:.1}"));
        if warnings.last() != Some(&warning) {
            warnings.push(warning);
        }
        without_engine |= state.load_warning == Some(7.4) && state.rpm.now == Some(0.0);
    });
    assert!(without_engine);
    let runs: Vec<_> = (warnings.split(Option::is_none))
        .filter(|run| !run.is_empty())
        .map(|run| run.iter().flatten().max().unwrap().as_str())
        .collect();
    assert_eq!(runs, ["7.4", "9.3"]);
}

#[test]
fn tare_removes_the_drift_from_the_next_measurement() {
    // The ratio 1 keeps the small drift visible.
    let direct = Drivetrain::from_ratio(GearRatio::new(1.0).unwrap());
    let requests = [
        (4, SetArm(Meters::new(0.5).unwrap())),
        (4, SetDrivetrain(direct)),
        (4, Start),
        (19, Stop),
        (20, Tare),
        (23, Start),
        (43, Stop),
        (44, Disconnect),
    ];
    let mut before = None;
    let mut after = None;
    let state = run(Fault::None, &requests, |state| {
        let torque = state.torque.now.map(|value| format!("{value:.2}"));
        match state.at.as_secs() {
            19 => before = torque,
            23 => after = torque,
            _ => {}
        }
    });
    assert_eq!(before.as_deref(), Some("0.17"));
    assert_eq!(after.unwrap().trim_start_matches('-'), "0.00");
    assert_eq!(
        maxima(&state),
        [
            "19.61 N·m, 6000 RPM, 24.43 KM, 10000 RPM",
            "21.57 N·m, 6000 RPM, 26.88 KM, 10000 RPM",
        ]
    );
}

/// The first tare fails in the announced way and the repeated one works.
#[test]
fn failed_tare_can_be_repeated() {
    let requests = [(4, Tare), (11, Tare), (15, Disconnect)];
    for fault in [Fault::UnconfirmedTare, Fault::FailedTare] {
        let mut unconfirmed = false;
        let mut not_sent = false;
        let mut ready_at = Vec::new();
        run(fault, &requests, |state| {
            unconfirmed |= state.requested_tare == Some(RequestedTare::Unconfirmed);
            not_sent |= state.failed_request == Some(FailedRequest::TareNotSent);
            let second = state.at.as_secs();
            if state.readiness.is_ok() && !ready_at.contains(&second) {
                ready_at.push(second);
            }
        });
        assert_eq!(unconfirmed, fault == Fault::UnconfirmedTare, "{fault:?}");
        assert_eq!(not_sent, fault == Fault::FailedTare, "{fault:?}");
        assert_eq!(ready_at.contains(&10), fault == Fault::FailedTare);
        assert!(!ready_at.contains(&12) && ready_at.contains(&14));
    }
}

/// Every failure of the device comes after the full first run, during the second.
#[test]
fn failures_of_the_device_come_in_the_second_measurement() {
    use MeasurementStatus::{ConnectionLost, DeviceRestarted, Stopped};
    for (fault, status) in [
        (Fault::Silence, Stopped),
        (Fault::StaleLoad, Stopped),
        (Fault::Restart, DeviceRestarted),
        (Fault::LostPort, ConnectionLost),
    ] {
        let mut breaks = 0;
        let mut tares_again = false;
        let mut load_missing = false;
        let state = measure(fault, |state| {
            breaks = state.curve.iter().filter(|point| point.starts_line).count();
            load_missing |= state.load_missing;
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
            match fault {
                Fault::Silence | Fault::StaleLoad => 2,
                _ => 1,
            },
            "{fault:?}"
        );
        assert_eq!(load_missing, fault == Fault::StaleLoad, "{fault:?}");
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
        font: windows_font(),
        settings: SettingsFile::default(),
    });
    let draw = |ui: &mut Ui, app: &mut App<port::TrialPorts>| app.draw(ui);
    let builder = Harness::builder().with_size(vec2(1280.0, 720.0));
    let mut window = builder.build_ui_state(draw, app);
    for fault in Fault::ALL {
        window.get_by_role_and_label(Role::ComboBox, "Port").click();
        window.run();
        let name = fault.port_name();
        window.get_by_role_and_label(Role::Button, &name).click();
        window.run();
        let chosen = window.get_by_role_and_label(Role::ComboBox, "Port").value();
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

#[test]
fn old_firmware_is_not_followed_by_an_invitation_to_start() {
    let app = App::new(Setup {
        ports: port::TrialPorts,
        create_file: Box::new(|_| NewFile {
            path: PathBuf::new(),
            writer: Ok(Box::new(Nowhere)),
        }),
        banner: None,
        session_ended: Box::new(|_| {}),
        font: windows_font(),
        settings: SettingsFile::default(),
    });
    let draw = |ui: &mut Ui, app: &mut App<port::TrialPorts>| {
        app.update(ui.ctx());
        app.draw(ui);
    };
    let builder = Harness::builder().with_size(vec2(1280.0, 720.0));
    let mut window = builder.build_ui_state(draw, app);
    let invitation = "Krzywa pojawi się po naciśnięciu Start.";
    assert!(window.query_by_label(invitation).is_some());

    window.get_by_role_and_label(Role::ComboBox, "Port").click();
    window.run_steps(3);
    let name = Fault::OldFirmware.port_name();
    window.get_by_role_and_label(Role::Button, &name).click();
    window.run_steps(3);
    window.get_by_label("Połącz").click();
    let started = Instant::now();
    while (window.query_by_label_contains("Ten program płytki")).is_none() {
        assert!(started.elapsed() < Duration::from_secs(30));
        thread::sleep(Duration::from_millis(5));
        window.step();
    }
    assert!(window.query_by_label(invitation).is_none());
    window.state_mut().close();
}
