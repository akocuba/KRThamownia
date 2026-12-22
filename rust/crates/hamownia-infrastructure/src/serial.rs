//! The only place that opens a serial port. Library types stay inside.

use crate::session_file::{PortInfo, UsbId};
use serialport::{SerialPort, SerialPortBuilder, SerialPortType};
use std::io::{self, Read, Write};
use std::time::Duration;

/// Fixed in the firmware.
pub const BAUD_RATE: u32 = 115_200;
/// How long one read waits for data. Then the caller can handle other work.
const READ_TIMEOUT: Duration = Duration::from_millis(20);

/// Bytes exchanged with a device. A read that brought nothing in a short time
/// fails with [`io::ErrorKind::TimedOut`]. Any other error ends the connection.
pub trait DevicePort: Read + Write {
    /// Whether the system still knows the port. Useful when the device is silent,
    /// because an unplugged cable may not cause an error.
    fn is_present(&mut self) -> bool;
}

/// Finds and opens ports. Tests supply their own ports instead of the system's.
pub trait Ports {
    type Port: DevicePort;

    /// Never opens a port.
    fn list(&self) -> Result<Vec<PortDescription>, PortError>;

    fn open(&self, name: &str) -> Result<(Self::Port, PortInfo), PortError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortDescription {
    pub name: String,
    pub usb_id: Option<UsbId>,
}

/// The explanation given by the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortError(pub String);

/// The serial ports of this computer.
#[derive(Debug, Clone, Copy)]
pub struct SystemPorts;

pub struct SystemPort {
    port: Box<dyn SerialPort>,
    /// `None` for a port missing from the list although it could be opened.
    listed_name: Option<String>,
}

impl Ports for SystemPorts {
    type Port = SystemPort;

    fn list(&self) -> Result<Vec<PortDescription>, PortError> {
        let ports = serialport::available_ports()?;
        Ok(ports
            .into_iter()
            .map(|port| PortDescription {
                name: port.port_name,
                usb_id: match port.port_type {
                    SerialPortType::UsbPort(usb) => Some(UsbId {
                        vendor: usb.vid,
                        product: usb.pid,
                    }),
                    _ => None,
                },
            })
            .collect())
    }

    /// Requests DTR, which usually restarts an Arduino Uno.
    fn open(&self, name: &str) -> Result<(SystemPort, PortInfo), PortError> {
        // The description is optional, so a failure to list does not matter here.
        let listed = self.list().unwrap_or_default().into_iter();
        let listed = { listed }.find(|port| port.name.eq_ignore_ascii_case(name));
        let port = settings(name).open()?;
        let info = PortInfo {
            name: name.to_owned(),
            baud_rate: BAUD_RATE,
            dtr: true,
            usb_id: listed.as_ref().and_then(|port| port.usb_id),
        };
        let listed_name = listed.map(|port| port.name);
        Ok((SystemPort { port, listed_name }, info))
    }
}

fn settings(name: &str) -> SerialPortBuilder {
    serialport::new(name, BAUD_RATE)
        .timeout(READ_TIMEOUT)
        .dtr_on_open(true)
}

impl DevicePort for SystemPort {
    fn is_present(&mut self) -> bool {
        match (&self.listed_name, SystemPorts.list()) {
            (Some(name), Ok(ports)) => ports.iter().any(|port| port.name == *name),
            _ => true,
        }
    }
}

impl Read for SystemPort {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.port.read(buffer)
    }
}

impl Write for SystemPort {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.port.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.port.flush()
    }
}

impl From<serialport::Error> for PortError {
    fn from(error: serialport::Error) -> Self {
        Self(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_requests_dtr_and_the_speed_of_the_firmware() {
        let expected = serialport::new("COM3", 115_200)
            .timeout(Duration::from_millis(20))
            .dtr_on_open(true);
        assert_eq!(settings("COM3"), expected);
        assert_ne!(settings("COM3"), expected.dtr_on_open(false));
    }
}
