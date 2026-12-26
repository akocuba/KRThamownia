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
const TARE_FINISHED: &str = "TARE_OK\r\n";
/// From the first pause between the runs the load cell without any load shows
/// 35 g, until the next tare. Only on the port without a failure.
const DRIFT_START: Duration = Duration::from_millis(18_600);
const DRIFT: f64 = -35.0;

/// Lines with their times since the connection.
pub type Lines = Box<dyn Iterator<Item = (Duration, Line)>>;

pub enum Line {
    Frame(Frame),
    /// The same in the RPM/G format.
    Reading(Frame),
    TareFinished,
}

pub struct Frame {
    device_ms: u32,
    sequence: u32,
    /// The tare at startup.
    taring: bool,
    rpm: f64,
    load: f64,
}

/// Gives lines with their times and answers the requests for a tare.
pub struct TrialDevice {
    fault: Fault,
    lines: Lines,
    /// When the requested tare began.
    tare: Option<Duration>,
    requested_tares: u32,
    zero: f64,
}

impl TrialDevice {
    pub fn new(fault: Fault) -> Self {
        Self {
            fault,
            lines: fault.lines(),
            tare: None,
            requested_tares: 0,
            zero: 0.0,
        }
    }

    pub fn receive(&mut self, at: Duration, bytes: &[u8]) -> io::Result<usize> {
        if bytes.contains(&b't') {
            self.requested_tares += 1;
            if self.fault == Fault::FailedTare && self.requested_tares == 1 {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.tare = Some(at);
        }
        Ok(bytes.len())
    }

    fn weigh(&mut self, at: Duration, frame: &Frame) -> String {
        if frame.taring {
            // A restarted device forgets the request.
            self.tare = None;
            self.zero = 0.0;
            return describe(frame, "TARING", 0.0);
        }
        if self.fault.is_load_stale(at) {
            return describe(frame, "STALE", 0.0);
        }
        let drifts = self.fault == Fault::None && at >= DRIFT_START;
        let load = frame.load + if drifts { DRIFT } else { 0.0 };
        let confirmation = match self.tare {
            Some(began) if at < began + TARE_FRAMES * FRAME_INTERVAL => {
                return describe(frame, "TARING", 0.0);
            }
            Some(_) => {
                self.tare = None;
                self.zero = load;
                if self.fault == Fault::UnconfirmedTare && self.requested_tares == 1 {
                    // One letter was lost on the way.
                    "TAR_OK\r\n"
                } else {
                    TARE_FINISHED
                }
            }
            None => "",
        };
        confirmation.to_owned() + &describe(frame, "OK", load - self.zero)
    }
}

impl Iterator for TrialDevice {
    type Item = (Duration, String);

    fn next(&mut self) -> Option<Self::Item> {
        let (at, line) = self.lines.next()?;
        let text = match line {
            Line::Frame(frame) => self.weigh(at, &frame),
            Line::Reading(Frame { rpm, load, .. }) => format!("RPM:{rpm:.1};G:{load:.1}\r\n"),
            Line::TareFinished => TARE_FINISHED.to_owned(),
        };
        Some((at, text))
    }
}

fn describe(frame: &Frame, state: &str, load: f64) -> String {
    let Frame {
        rpm,
        device_ms,
        sequence,
        ..
    } = frame;
    format!("RPM:{rpm:.1};G:{load:.1};MS:{device_ms};SEQ:{sequence};STATE:{state}\r\n")
}

pub struct TrialPorts;

pub struct TrialPort {
    connected: Instant,
    device: TrialDevice,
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
            device: TrialDevice::new(Fault::of_port(name)),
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
pub fn lines() -> impl Iterator<Item = (Duration, Line)> {
    repeat_runs(|run, index| {
        let strength = if run.is_multiple_of(2) { 1.0 } else { 1.1 };
        reading(index, strength)
    })
}

/// The first run ends with 7.4 kg and the second one with 9.3 kg.
pub fn lines_with_large_load() -> impl Iterator<Item = (Duration, Line)> {
    repeat_runs(|run, index| {
        let largest = if run.is_multiple_of(2) {
            7400.0
        } else {
            9300.0
        };
        let (rpm, _) = reading(index, 1.0);
        (rpm, large_load(index, largest))
    })
}

/// `read` gives RPM and grams at one frame of a run. Runs are counted from 0.
fn repeat_runs(read: fn(u32, u32) -> (f64, f64)) -> impl Iterator<Item = (Duration, Line)> {
    let frame = |device_ms, sequence, taring, (rpm, load)| {
        Line::Frame(Frame {
            device_ms,
            sequence,
            taring,
            rpm,
            load,
        })
    };
    let before_restart = (
        Duration::from_millis(10),
        frame(60_000, 300, false, (0.0, 0.0)),
    );
    let tare = (0..TARE_FRAMES).map(|sequence| (sequence, true, (0.0, 0.0)));
    let confirmed = RESTARTED + TARE_FRAMES * FRAME_INTERVAL;
    let runs = (TARE_FRAMES..).map(move |sequence| {
        let index = sequence - TARE_FRAMES;
        let reading = read(index / RUN_FRAMES, index % RUN_FRAMES);
        (sequence, false, reading)
    });
    let numbered = move |(sequence, taring, reading)| {
        let since_restart = sequence * FRAME_INTERVAL;
        let device_ms = 200 * sequence;
        let line = frame(device_ms, sequence, taring, reading);
        (RESTARTED + since_restart, line)
    };
    std::iter::once(before_restart)
        .chain(tare.map(numbered))
        .chain([(confirmed, Line::TareFinished)])
        .chain(runs.map(numbered))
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

/// Grams, positive unlike in the usual run. The last seconds of the load are
/// without the engine, which stands from the frame 76.
fn large_load(index: u32, largest: f64) -> f64 {
    match index {
        10..=40 => 2000.0 + (largest - 2000.0) * f64::from(index - 10) / 30.0,
        41..=60 => largest,
        61..=85 => 7400.0,
        86..=95 => 740.0 * f64::from(95 - index),
        _ => 0.0,
    }
}

impl Read for TrialPort {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.rest.is_empty() {
            let next = self.next.take().or_else(|| self.device.next());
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
        self.device.receive(self.connected.elapsed(), bytes)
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
