//! The same program as `hamownia-cli`, but its ports are scripts in text files
//! instead of the serial ports of the computer. It never opens a real port.
//!
//! The port name is the path of the script. Each line has a time in milliseconds
//! and an action. Times count from the connection, or from a tare after `t+`:
//!
//! ```text
//! 100 data RPM:0.0;G:0.3\r\n
//! t+2000 data TARE_OK\r\n
//! 40200 unplug
//! ```
//!
//! Bytes other than text are written as `\xFF`. Connecting creates a file with
//! the extension `sent`, which collects the bytes sent to the device.

use hamownia_infrastructure::serial::{BAUD_RATE, DevicePort, PortDescription, PortError, Ports};
use hamownia_infrastructure::session_file::{PortInfo, UsbId};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

const READ_TIMEOUT: Duration = Duration::from_millis(20);

fn main() -> ExitCode {
    hamownia_cli::run(&ScriptedPorts)
}

struct ScriptedPorts;

struct ScriptedPort {
    connected: Instant,
    actions: VecDeque<(Duration, Action)>,
    after_tare: Vec<(Duration, Action)>,
    sent: File,
}

enum Action {
    Data(Vec<u8>),
    Unplug,
}

impl Ports for ScriptedPorts {
    type Port = ScriptedPort;

    fn list(&self) -> Result<Vec<PortDescription>, PortError> {
        Ok(Vec::new())
    }

    fn open(&self, name: &str) -> Result<(ScriptedPort, PortInfo), PortError> {
        let explain = |error: io::Error| PortError(error.to_string());
        let script = fs::read_to_string(name).map_err(explain)?;
        let mut port = ScriptedPort {
            connected: Instant::now(),
            actions: VecDeque::new(),
            after_tare: Vec::new(),
            sent: File::create(Path::new(name).with_extension("sent")).map_err(explain)?,
        };
        for line in script.lines() {
            let action =
                parse(line).ok_or_else(|| PortError(format!("bad script line: {line}")))?;
            match action {
                (true, at, action) => port.after_tare.push((at, action)),
                (false, at, action) => port.actions.push_back((at, action)),
            }
        }
        let info = PortInfo {
            name: "COM-TEST".to_owned(),
            baud_rate: BAUD_RATE,
            dtr: true,
            usb_id: Some(UsbId {
                vendor: 0x2341,
                product: 0x0043,
            }),
        };
        Ok((port, info))
    }
}

/// Returns whether the time counts from a tare, the time and the action.
fn parse(line: &str) -> Option<(bool, Duration, Action)> {
    let (time, action) = line.split_once(' ')?;
    let after_tare = time.strip_prefix("t+");
    let at = Duration::from_millis(after_tare.unwrap_or(time).parse().ok()?);
    let action = match action.split_once(' ') {
        Some(("data", text)) => Action::Data(unescape(text)?),
        None if action == "unplug" => Action::Unplug,
        _ => return None,
    };
    Some((after_tare.is_some(), at, action))
}

fn unescape(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut parts = text.split('\\');
    bytes.extend_from_slice(parts.next()?.as_bytes());
    for part in parts {
        let rest = if let Some(rest) = part.strip_prefix('r') {
            bytes.push(b'\r');
            rest
        } else if let Some(rest) = part.strip_prefix('n') {
            bytes.push(b'\n');
            rest
        } else {
            let digits = part.strip_prefix('x')?;
            bytes.push(u8::from_str_radix(digits.get(..2)?, 16).ok()?);
            digits.get(2..)?
        };
        bytes.extend_from_slice(rest.as_bytes());
    }
    Some(bytes)
}

impl Read for ScriptedPort {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let waited = self
            .actions
            .front()
            .map(|(at, _)| at.saturating_sub(self.connected.elapsed()));
        match waited {
            Some(wait) if wait <= READ_TIMEOUT => thread::sleep(wait),
            _ => {
                thread::sleep(READ_TIMEOUT);
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
        match self.actions.pop_front() {
            Some((_, Action::Data(bytes))) => {
                // Script lines are far shorter than the buffer.
                let count = bytes.len().min(buffer.len());
                buffer[..count].copy_from_slice(&bytes[..count]);
                Ok(count)
            }
            _ => Err(io::Error::other("unplugged")),
        }
    }
}

impl Write for ScriptedPort {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let now = self.connected.elapsed();
        if bytes.contains(&b't') && !self.after_tare.is_empty() {
            self.actions.clear();
            let answer = self.after_tare.drain(..);
            self.actions
                .extend(answer.map(|(at, action)| (now + at, action)));
        }
        self.sent.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.sent.flush()
    }
}

impl DevicePort for ScriptedPort {
    fn is_present(&mut self) -> bool {
        true
    }
}
