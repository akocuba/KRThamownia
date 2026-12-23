//! A device that restarts after the connection, tares and then repeats two runs
//! of an engine, a weaker one and a stronger one.

use crate::faults::Fault;
use hamownia_infrastructure::serial::{BAUD_RATE, DevicePort, PortDescription, PortError, Ports};
use hamownia_infrastructure::session_file::PortInfo;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::thread;
use std::time::{Duration, Instant};

pub const PORT_NAME: &str = "PRÓBNY";
const READ_TIMEOUT: Duration = Duration::from_millis(20);

const FRAME_INTERVAL: Duration = Duration::from_millis(200);
const RESTARTED: Duration = Duration::from_millis(1500);
const TARE_FRAMES: u32 = 10;
/// Frames of one run together with the pauses around it, 20 s.
const RUN_FRAMES: u32 = 100;

/// Lines with their times since the connection.
pub type Lines = Box<dyn Iterator<Item = (Duration, String)>>;

pub struct TrialPorts;

pub struct TrialPort {
    connected: Instant,
    lines: Lines,
    /// The line that has not come yet.
    next: Option<(Duration, String)>,
    /// Bytes that did not fit in the buffer of the reader.
    rest: VecDeque<u8>,
}

impl Ports for TrialPorts {
    type Port = TrialPort;

    fn list(&self) -> Result<Vec<PortDescription>, PortError> {
        let ports = Fault::ALL.map(|fault| PortDescription {
            name: fault.port_name(),
            usb_id: None,
        });
        Ok(ports.into())
    }

    fn open(&self, name: &str) -> Result<(TrialPort, PortInfo), PortError> {
        let port = TrialPort {
            connected: Instant::now(),
            lines: Fault::of_port(name).lines(),
            next: None,
            rest: VecDeque::new(),
        };
        let info = PortInfo {
            name: name.to_owned(),
            baud_rate: BAUD_RATE,
            dtr: true,
            usb_id: None,
        };
        Ok((port, info))
    }
}

/// Every line with its time since the connection. They never end.
pub fn lines() -> impl Iterator<Item = (Duration, String)> {
    let before_restart = (
        Duration::from_millis(10),
        frame(60_000, 300, "OK", (0.0, 0.0)),
    );
    let tare = (0..TARE_FRAMES).map(|sequence| (sequence, "TARING", (0.0, 0.0)));
    let confirmed = RESTARTED + TARE_FRAMES * FRAME_INTERVAL;
    let runs = (TARE_FRAMES..).map(|sequence| {
        let index = sequence - TARE_FRAMES;
        let strength = if (index / RUN_FRAMES).is_multiple_of(2) {
            1.0
        } else {
            1.1
        };
        (sequence, "OK", reading(index % RUN_FRAMES, strength))
    });
    let numbered = |(sequence, state, reading)| {
        let since_restart = sequence * FRAME_INTERVAL;
        let device_ms = 200 * sequence;
        let line = frame(device_ms, sequence, state, reading);
        (RESTARTED + since_restart, line)
    };
    std::iter::once(before_restart)
        .chain(tare.map(numbered))
        .chain([(confirmed, "TARE_OK\r\n".to_owned())])
        .chain(runs.map(numbered))
}

fn frame(device_ms: u32, sequence: u32, state: &str, (rpm, load): (f64, f64)) -> String {
    format!("RPM:{rpm:.1};G:{load:.1};MS:{device_ms};SEQ:{sequence};STATE:{state}\r\n")
}

/// RPM and grams at one frame of a run. The torque is highest at 6000 RPM and
/// the power at 10 000 RPM.
fn reading(index: u32, strength: f64) -> (f64, f64) {
    match index {
        10..=60 => {
            let rpm = 1000.0 + 200.0 * f64::from(index - 10);
            let load = if rpm <= 6000.0 {
                2000.0 + 0.4 * (rpm - 1000.0)
            } else if rpm <= 10_000.0 {
                4000.0 - 0.125 * (rpm - 6000.0)
            } else {
                3500.0 - 0.7 * (rpm - 10_000.0)
            };
            (rpm, -strength * load)
        }
        // The engine slows down without a load.
        61..=75 => (11_000.0 - 700.0 * f64::from(index - 60), -50.0),
        _ => (0.0, 0.0),
    }
}

impl Read for TrialPort {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.rest.is_empty() {
            let next = self.next.take().or_else(|| self.lines.next());
            let Some((at, line)) = next else {
                return Err(io::ErrorKind::BrokenPipe.into());
            };
            let wait = at.saturating_sub(self.connected.elapsed());
            thread::sleep(wait.min(READ_TIMEOUT));
            if wait > READ_TIMEOUT {
                self.next = Some((at, line));
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.rest.extend(line.into_bytes());
        }
        self.rest.read(buffer)
    }
}

impl Write for TrialPort {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl DevicePort for TrialPort {
    fn is_present(&mut self) -> bool {
        true
    }
}
