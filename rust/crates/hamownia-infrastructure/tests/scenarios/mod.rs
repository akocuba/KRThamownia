//! Synthetic sessions. Frames are written by hand from docs/protocol.md, the
//! division into chunks and the disturbances belong to each scenario.

use hamownia_core::{
    Chain, DeviceCommand, DisconnectReason, Drivetrain, Gear, GearRatio, MeasurementError, Meters,
    Session,
};
use hamownia_infrastructure::recording::{MemoryStore, Recording};
use hamownia_infrastructure::session_file::{
    ApplicationInfo, Entry, MeasurementResult, Request, SessionFileError, SessionInfo,
    SessionWriter,
};
use std::convert::Infallible;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Inputs passed through the same recording as those from a device.
pub struct Scenario {
    pub name: &'static str,
    recording: Recording<MemoryStore>,
}

pub fn all() -> Result<[Scenario; 5], MeasurementError> {
    Ok([typical()?, geared()?, legacy()?, disturbed()?, unclosed()?])
}

/// Correct data only. The common set for the comparison with Python.
pub fn typical() -> Result<Scenario, MeasurementError> {
    let mut run = Scenario::with_arm("typical", 0.5)?;
    run.receive(100, b"RPM:0.0;G:0.0;MS:1000;SEQ:4;STATE:OK\r\n");
    run.start(200);
    run.receive(300, b"RPM:299.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n");
    // The highest torque and the highest power come from different frames.
    run.receive(490, b"RPM:300.0;G:-50");
    run.receive(500, b"00.0;MS:1400;SEQ:6;STATE:OK\r\n");
    run.receive(700, b"RPM:3000.0;G:-1000.0;MS:1600;SEQ:7;STATE:OK\r\n");
    run.request(900, Request::Stop);
    run.receive(950, b"RPM:2950.0;G:-900.0;MS:1800;SEQ:8;STATE:OK\r\n");
    run.disconnect(1000, DisconnectReason::Requested);
    Ok(run)
}

/// Correct data of two measurements with different settings. Also for the
/// comparison with Python.
pub fn geared() -> Result<Scenario, MeasurementError> {
    let mut run = Scenario::with_arm("geared", 0.5)?;
    let gear = |number, chain| Ok(Drivetrain::from_gear(Gear::new(number)?, chain));
    run.request(20, Request::SetDrivetrain(gear(6, Chain::default())?));
    run.receive(100, b"RPM:0.0;G:0.0;MS:1000;SEQ:4;STATE:OK\r\n");
    run.start(200);
    run.receive(300, b"RPM:6000.0;G:-6000.0;MS:1200;SEQ:5;STATE:OK\r\n");
    run.receive(500, b"RPM:9000.0;G:-5000.0;MS:1400;SEQ:6;STATE:OK\r\n");
    run.request(600, Request::Stop);
    run.request(610, Request::SetArm(Meters::new(0.6)?));
    run.request(620, Request::SetDrivetrain(gear(5, Chain::new(15, 52)?)?));
    run.receive(700, b"RPM:0.0;G:0.0;MS:1600;SEQ:7;STATE:OK\r\n");
    run.start(800);
    run.receive(900, b"RPM:7000.0;G:-5500.0;MS:1800;SEQ:8;STATE:OK\r\n");
    run.request(1000, Request::Stop);
    run.disconnect(1100, DisconnectReason::Requested);
    Ok(run)
}

/// The RPM/G format never allows a measurement.
pub fn legacy() -> Result<Scenario, MeasurementError> {
    let mut run = Scenario::with_arm("legacy", 0.5)?;
    run.receive(100, b"RPM:0.0;G:0.0\r\nRPM:1500.0;G:-400.0\r\n");
    run.start(200);
    run.receive(300, b"RPM:3000.0;G:-1000.0\n");
    run.disconnect(400, DisconnectReason::Requested);
    Ok(run)
}

/// Damaged, missing and repeated frames, a device restart and a lost connection.
pub fn disturbed() -> Result<Scenario, MeasurementError> {
    let mut run = Scenario::with_arm("disturbed", 0.5)?;
    run.request(20, Request::Tare);
    run.sent(25, DeviceCommand::Tare, true);
    run.receive(200, b"RPM:0.0;G:0.0;MS:200;SEQ:0;STATE:TARING\r\n");
    run.start(210);
    run.receive(300, b"TARE_OK\r\n");
    run.receive(400, b"RPM:0.0;G:0.0;MS:400;SEQ:1;STATE:OK\r\n");
    run.request(410, Request::ResetRpm);
    run.sent(415, DeviceCommand::ResetRpm, false);
    run.start(420);
    run.receive(600, b"RPM:0.0;G:0.0;MS:600;SEQ:2;STATE:OK\r\n");
    run.start(700);
    run.receive(800, b"RPM:3000.0;G:-1000.0;MS:800;SEQ:3;STATE:OK\r\n");
    run.receive(1000, b"RPM:31\xff0.0;G:-1000.0;MS:1000;SEQ:4;STATE:OK\r\n");
    run.receive(1390, b"RPM:3200.0;G:-9");
    run.receive(1400, b"00.0;MS:1400;SEQ:6;STATE:OK\r\n");
    run.receive(1450, b"RPM:3200.0;G:-900.0;MS:1400;SEQ:6;STATE:OK\r\n");
    run.receive(1460, b"RPM:3900.0;G:-900.0;MS:1400;SEQ:6;STATE:OK\r\n");
    run.receive(1600, b"RPM:3100.0;G:0.0;MS:1600;SEQ:7;STATE:STALE\r\n");
    run.receive(1650, b"RPM:3100.0;G:-950.0\r\n");
    run.request(1660, Request::Tare);
    run.receive(1900, b"RPM:0.0;G:0.0;MS:200;SEQ:0;STATE:TARING\r\n");
    run.receive(
        2100,
        b"TARE_OK\r\nRPM:3000.0;G:-1000.0;MS:400;SEQ:1;STATE:OK\r\n",
    );
    run.start(2200);
    run.receive(2300, b"RPM:3050.0;G:-1100.0;MS:600;SEQ:2;STATE:OK\r\n");
    run.receive(2500, b"RPM:3100.0;G:-10");
    run.disconnect(2600, DisconnectReason::ConnectionLost);
    Ok(run)
}

/// The recording ends during the second measurement.
pub fn unclosed() -> Result<Scenario, MeasurementError> {
    let mut run = Scenario::with_arm("unclosed", 0.5)?;
    run.receive(100, b"RPM:0.0;G:0.0;MS:1000;SEQ:4;STATE:OK\r\n");
    run.start(200);
    run.receive(300, b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n");
    run.request(400, Request::Stop);
    run.start(450);
    run.receive(500, b"RPM:3100.0;G:-1100.0;MS:1400;SEQ:6;STATE:OK\r\n");
    run.receive(
        700,
        b"RPM:3200.0;G:-1200.0;MS:1600;SEQ:7;STATE:OK\r\nRPM:33",
    );
    Ok(run)
}

/// The ratio 1, with which the torque on the engine is the one on the pump.
pub fn direct() -> Result<Drivetrain, MeasurementError> {
    GearRatio::new(1.0).map(Drivetrain::from_ratio)
}

impl Scenario {
    pub fn with_arm(name: &'static str, arm: f64) -> Result<Self, MeasurementError> {
        let mut scenario = Self {
            name,
            recording: Recording::new(MemoryStore::default()),
        };
        scenario.request(10, Request::SetArm(Meters::new(arm)?));
        scenario.request(10, Request::SetDrivetrain(direct()?));
        Ok(scenario)
    }

    /// Entries after the connection, with the decisions made by `live`.
    pub fn entries(&self) -> &[Entry] {
        &self.recording.store().entries
    }

    /// Results as calculated by `live`.
    pub fn results(&self) -> &[MeasurementResult] {
        &self.recording.store().results
    }

    /// The session that received the inputs while they were being recorded.
    pub fn live(&self) -> &Session {
        self.recording.session()
    }

    pub fn receive(&mut self, at_ms: u64, bytes: &[u8]) {
        unfailing(self.recording.receive(time(at_ms), bytes));
    }

    pub fn start(&mut self, at_ms: u64) {
        let _decision = unfailing(self.recording.start(time(at_ms)));
    }

    pub fn request(&mut self, at_ms: u64, request: Request) {
        let _decision = unfailing(self.recording.request(time(at_ms), request));
    }

    pub fn sent(&mut self, at_ms: u64, command: DeviceCommand, succeeded: bool) {
        unfailing(self.recording.command_sent(time(at_ms), command, succeeded));
    }

    pub fn disconnect(&mut self, at_ms: u64, reason: DisconnectReason) {
        unfailing(self.recording.disconnect(time(at_ms), reason));
    }

    pub fn write(&self, path: &Path) -> Result<(), SessionFileError> {
        let application = ApplicationInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            commit: None,
            dirty: None,
            profile: "debug".to_owned(),
        };
        let info = SessionInfo::new(application, SystemTime::now(), None);
        SessionWriter::create(path, &info)?.append(self.entries(), self.results())
    }
}

fn time(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn unfailing<T>(result: Result<T, Infallible>) -> T {
    match result {
        Ok(value) => value,
        Err(never) => match never {},
    }
}
