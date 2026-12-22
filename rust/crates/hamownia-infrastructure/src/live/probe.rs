use super::{LineFormat, READ_BUFFER, read_available};
use crate::arduino_protocol::{FrameDecoder, Message};
use crate::serial::DevicePort;
use std::time::Duration;

const FIRST_LINE_LIMIT: Duration = Duration::from_secs(10);
/// A longer gap is taken for a restart caused by connecting.
const MAX_GAP: Duration = Duration::from_secs(1);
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
///
/// A complete line sent just before the restart would make the listening time
/// too short and the mean interval too long. After a gap in the first ten
/// seconds the recognized lines are therefore counted again.
pub fn probe(port: &mut impl DevicePort, mut now: impl FnMut() -> Duration) -> ProbeResult {
    let mut decoder = FrameDecoder::default();
    let mut stream = Vec::new();
    let mut buffer = [0; READ_BUFFER];
    let mut invalid_lines = 0;
    let mut last_data = Duration::ZERO;
    let mut recognized = Recognized::default();
    loop {
        let at = now();
        let restarting = at < FIRST_LINE_LIMIT && at - last_data >= MAX_GAP;
        let deadline = match recognized.first_line_at {
            Some(first) if !restarting => first + LISTENING_TIME,
            _ => FIRST_LINE_LIMIT,
        };
        if at >= deadline {
            break;
        }
        let Ok(count) = read_available(port, &mut buffer) else {
            return ProbeResult::ConnectionLost;
        };
        if count == 0 {
            continue;
        }
        let at = now();
        if at < FIRST_LINE_LIMIT && at - last_data >= MAX_GAP {
            recognized = Recognized::default();
        }
        last_data = at;
        stream.extend_from_slice(&buffer[..count]);
        for line in decoder.feed(&buffer[..count]) {
            match line.content {
                Ok(message) => {
                    recognized.add(at, message, &stream[..line.source.end as usize]);
                }
                Err(_) => invalid_lines += 1,
            }
        }
    }
    let Recognized {
        first_line_at,
        lines,
        readings,
        endings,
    } = recognized;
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

#[derive(Default)]
struct Recognized {
    first_line_at: Option<Duration>,
    lines: u64,
    readings: Vec<(Duration, LineFormat)>,
    endings: Vec<LineEnding>,
}

impl Recognized {
    /// `received` ends with the line.
    fn add(&mut self, at: Duration, message: Message, received: &[u8]) {
        self.first_line_at.get_or_insert(at);
        self.lines += 1;
        match message {
            Message::Frame(_) => self.readings.push((at, LineFormat::Extended)),
            Message::LegacyReading { .. } => self.readings.push((at, LineFormat::RpmG)),
            Message::Confirmation(_) => {}
        }
        self.endings.push(if received.ends_with(b"\r\n") {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        });
    }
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
