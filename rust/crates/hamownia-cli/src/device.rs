//! The commands `devices` and `probe`, which leave no file.

use crate::failure::Failure;
use crate::json::SCHEMA_VERSION;
use crate::text::seconds;
use crate::{json, tell};
use hamownia_infrastructure::live::{self, LineEnding, LineFormat, ProbeReport, ProbeResult};
use hamownia_infrastructure::serial::{PortDescription, Ports};
use hamownia_infrastructure::session_file::PortInfo;
use serde_json::json;
use std::time::{Duration, Instant};

/// Shown before every connection, because connecting starts a tare.
pub fn announce_connection(port: &str) {
    tell(&format!(
        "Odciąż tensometr. Łączę z {port}, płytka zwykle się restartuje i taruje."
    ));
}

pub fn list(ports: &impl Ports, json: bool) -> Result<String, Failure> {
    let found = ports.list().map_err(|error| {
        let message = format!("nie udało się odczytać listy portów ({})", error.0);
        Failure::device("port_list_failed", message, json!({}))
    })?;
    Ok(if json {
        let ports = found.iter().map(
            |port| json!({ "name": port.name, "usb_id": port.usb_id.map(|id| id.to_string()) }),
        );
        json!({ "schema_version": SCHEMA_VERSION, "ports": ports.collect::<Vec<_>>() }).to_string()
    } else {
        describe_ports(&found)
    })
}

fn describe_ports(ports: &[PortDescription]) -> String {
    if ports.is_empty() {
        return "Nie znaleziono portów".to_owned();
    }
    let lines = ports.iter().map(|port| match port.usb_id {
        Some(id) => format!("{}, USB {id}", port.name),
        None => port.name.clone(),
    });
    lines.collect::<Vec<_>>().join("\n")
}

pub fn probe(ports: &impl Ports, name: &str, json: bool) -> Result<String, Failure> {
    announce_connection(name);
    let (mut port, info) = ports
        .open(name)
        .map_err(|error| Failure::from_port(name, &error))?;
    let connected = Instant::now();
    let failure = |code, message: String, mut context: serde_json::Value| {
        context["port"] = json!(name);
        Err(Failure::device(code, message, context))
    };
    match live::probe(&mut port, || connected.elapsed()) {
        ProbeResult::Recognized(report) if json => Ok(render_json(&info, &report)),
        ProbeResult::Recognized(report) => Ok(render_text(&report)),
        ProbeResult::NoData => failure(
            "no_data",
            format!("{name}: brak danych przez 10 s"),
            json!({}),
        ),
        ProbeResult::Unrecognized {
            bytes,
            invalid_lines,
        } => failure(
            "unrecognized_data",
            format!(
                "{name}: 0 rozpoznanych linii przez 10 s. Odebrano {bytes} B, błędne linie: {invalid_lines}"
            ),
            json!({ "bytes": bytes, "invalid_lines": invalid_lines }),
        ),
        ProbeResult::ConnectionLost => failure(
            "connection_lost",
            format!("{name}: utrata połączenia"),
            json!({}),
        ),
    }
}

fn render_json(info: &PortInfo, report: &ProbeReport) -> String {
    json!({
        "schema_version": SCHEMA_VERSION,
        "probe": {
            "port": json::Port::from(info),
            "format": report.format.map(format_code),
            "recognized_lines": report.lines,
            "invalid_lines": report.invalid_lines,
            "first_line_at_us": microseconds(report.first_line_at),
            "mean_interval_us": report.mean_interval.map(microseconds),
            "line_ending": report.line_ending.map(|ending| match ending {
                LineEnding::CrLf => "crlf",
                LineEnding::Lf => "lf",
            }),
        },
    })
    .to_string()
}

fn render_text(report: &ProbeReport) -> String {
    let format = report.format.map_or("nieustalony", describe_format);
    let interval = report.mean_interval.map_or_else(String::new, |interval| {
        format!(", co {} s", seconds(interval))
    });
    let ending = match report.line_ending {
        Some(LineEnding::CrLf) => "CR LF",
        Some(LineEnding::Lf) => "LF",
        None => "różne zakończenia linii",
    };
    format!(
        "Format {format}, rozpoznane linie: {}, błędne: {}, pierwsza po {} s{interval}, {ending}",
        report.lines,
        report.invalid_lines,
        seconds(report.first_line_at)
    )
}

pub fn format_code(format: LineFormat) -> &'static str {
    match format {
        LineFormat::RpmG => "rpm_g",
        LineFormat::Extended => "extended",
    }
}

pub fn describe_format(format: LineFormat) -> &'static str {
    match format {
        LineFormat::RpmG => "RPM/G",
        LineFormat::Extended => "rozszerzony",
    }
}

/// JSON numbers of `serde_json` have at most 64 bits.
pub fn microseconds(time: Duration) -> u64 {
    time.as_micros().try_into().unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamownia_infrastructure::session_file::UsbId;

    #[test]
    fn ports_are_listed_with_their_usb_identifiers() {
        let port = |name: &str, usb_id| PortDescription {
            name: name.to_owned(),
            usb_id,
        };
        let original_uno = UsbId {
            vendor: 0x2341,
            product: 0x43,
        };
        let ch340_clone = UsbId {
            vendor: 0x1A86,
            product: 0x7523,
        };
        let ports = [
            port("COM1", None),
            port("COM3", Some(original_uno)),
            port("COM4", Some(ch340_clone)),
        ];
        assert_eq!(
            describe_ports(&ports),
            "COM1\nCOM3, USB 2341:0043\nCOM4, USB 1A86:7523"
        );
        assert_eq!(describe_ports(&[]), "Nie znaleziono portów");
    }
}
