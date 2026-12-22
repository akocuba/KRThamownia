use super::{LineFormat, READ_BUFFER, read_available};
use crate::arduino_protocol::{FrameDecoder, Message};
use crate::serial::DevicePort;
use std::time::Duration;

const FIRST_LINE_LIMIT: Duration = Duration::from_secs(10);
/// Counted from the first recognized line.
const LISTENING_TIME: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeResult {
    Recognized(ProbeReport),
    NoData,
    Unrecognized { bytes: u64, invalid_lines: u64 },
    ConnectionLost,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeReport {
    /// `None` when the device mixed both formats or sent no readings.
    pub format: Option<LineFormat>,
    pub lines: u64,
    pub invalid_lines: u64,
    pub first_line_at: Duration,
    /// Between readings. `None` for a single one.
    pub mean_interval: Option<Duration>,
    /// Of recognized lines. `None` when they differ.
    pub line_ending: Option<LineEnding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    CrLf,
    Lf,
}

/// Listens to the device without sending or saving anything.
/// `now` gives the time since the connection.
pub fn probe(port: &mut impl DevicePort, mut now: impl FnMut() -> Duration) -> ProbeResult {
    let mut decoder = FrameDecoder::default();
    let mut stream = Vec::new();
    let mut buffer = [0; READ_BUFFER];
    let mut lines: u64 = 0;
    let mut invalid_lines = 0;
    let mut first_line_at = None;
    let mut readings: Vec<(Duration, LineFormat)> = Vec::new();
    let mut endings = Vec::new();
    while now() < first_line_at.map_or(FIRST_LINE_LIMIT, |at| at + LISTENING_TIME) {
        let Ok(count) = read_available(port, &mut buffer) else {
            return ProbeResult::ConnectionLost;
        };
        let at = now();
        stream.extend_from_slice(&buffer[..count]);
        for line in decoder.feed(&buffer[..count]) {
            let Ok(message) = line.content else {
                invalid_lines += 1;
                continue;
            };
            lines += 1;
            first_line_at.get_or_insert(at);
            match message {
                Message::Frame(_) => readings.push((at, LineFormat::Extended)),
                Message::LegacyReading { .. } => readings.push((at, LineFormat::RpmG)),
                Message::Confirmation(_) => {}
            }
            let received = &stream[..line.source.end as usize];
            endings.push(if received.ends_with(b"\r\n") {
                LineEnding::CrLf
            } else {
                LineEnding::Lf
            });
        }
    }
    let Some(first_line_at) = first_line_at else {
        return if stream.is_empty() {
            ProbeResult::NoData
        } else {
            ProbeResult::Unrecognized {
                bytes: stream.len() as u64,
                invalid_lines,
            }
        };
    };
    ProbeResult::Recognized(ProbeReport {
        format: common_value(readings.iter().map(|(_, format)| *format)),
        lines,
        invalid_lines,
        first_line_at,
        mean_interval: mean_interval(&readings),
        line_ending: common_value(endings.into_iter()),
    })
}

fn mean_interval(readings: &[(Duration, LineFormat)]) -> Option<Duration> {
    let (first, last) = (readings.first()?.0, readings.last()?.0);
    let gaps = u32::try_from(readings.len() - 1).ok()?;
    (last - first).checked_div(gaps)
}

fn common_value<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}
