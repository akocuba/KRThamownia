use crate::raw_stream::{self, RawLine};
use hamownia_core::{
    ByteRange, DeviceCommand, DeviceFrame, Event, Grams, LoadStatus, MeasurementError, Rpm,
};

// Match measurement.Lines.feed: count CR but exclude LF.
const MAX_LINE_BYTES: usize = 256;

/// The bytes that order the device to carry out the command.
pub fn encode_command(command: DeviceCommand) -> &'static [u8] {
    match command {
        DeviceCommand::Tare => b"t",
        DeviceCommand::ResetRpm => b"r",
    }
}

/// One line ended by LF and its place in the received stream.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecodedLine {
    pub source: ByteRange,
    pub content: Result<Message, FrameError>,
}

impl DecodedLine {
    /// Translates the line for the session, which does not need the error details.
    /// `None` for raw sensor data, because it changes no decision.
    pub fn event(&self) -> Option<Event> {
        Some(match self.content {
            Ok(Message::Frame(frame)) => Event::FrameReceived {
                frame,
                source: self.source,
            },
            Ok(Message::LegacyReading { .. }) => Event::LegacyReadingReceived,
            Ok(Message::Confirmation(command)) => Event::CommandConfirmed(command),
            Ok(Message::Raw(_)) => return None,
            Err(_) => Event::InvalidLineReceived,
        })
    }

    /// Whether this is raw sensor data, also a damaged one. It comes between
    /// frames, so it says nothing about them.
    pub fn is_raw(&self) -> bool {
        matches!(
            self.content,
            Ok(Message::Raw(_)) | Err(FrameError::DamagedRawData)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Message {
    /// An extended frame. For STALE and TARING the placeholder G is dropped.
    Frame(DeviceFrame),
    /// The older format. It does not tell when the load was read.
    LegacyReading {
        rpm: Rpm,
        load: Grams,
    },
    Confirmation(DeviceCommand),
    Raw(RawLine),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Rpm,
    Grams,
    DeviceMs,
    Sequence,
    State,
}

impl Field {
    fn prefix(self) -> &'static str {
        match self {
            Self::Rpm => "RPM:",
            Self::Grams => "G:",
            Self::DeviceMs => "MS:",
            Self::Sequence => "SEQ:",
            Self::State => "STATE:",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    LineTooLong,
    /// Zero-based byte offset of the first invalid UTF-8 sequence within this line.
    InvalidEncoding {
        position: usize,
    },
    MissingCarriageReturn,
    /// The expected slot was absent or empty.
    MissingField(Field),
    /// A nonempty slot did not have the expected prefix, including reordered fields.
    UnexpectedField {
        expected: Field,
    },
    InvalidNumber(Field),
    ExtraField,
    UnsupportedState,
    /// The line starts like raw sensor data, but its layout or checksum is wrong.
    DamagedRawData,
    Measurement(MeasurementError),
}

/// Keeps the unfinished line and the position across calls for one session.
#[derive(Debug, Default, PartialEq)]
pub struct FrameDecoder {
    pending: Vec<u8>,
    too_long: bool,
    line_start: u64,
    position: u64,
}

impl FrameDecoder {
    /// Returns one result per LF, in stream order. An unfinished line produces
    /// no result. Extended frames must have the firmware field order and, like
    /// confirmations, end with CRLF. A line with exactly RPM and G may also end
    /// with LF alone. The caller can reuse the input buffer immediately.
    /// RPM and G accept finite f64 values including integers and scientific
    /// notation. RPM must be non-negative.
    /// The 256-byte limit includes CR and excludes LF. For a longer line,
    /// the decoder discards excess bytes, returns [`FrameError::LineTooLong`]
    /// at LF, then resumes with the next line.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<DecodedLine> {
        let mut results = Vec::new();
        for &byte in chunk {
            if let Some(result) = self.push_byte(byte) {
                results.push(result);
            }
        }
        results
    }

    /// Position of the bytes received after the last LF, for example when the
    /// connection ends in the middle of a frame.
    pub fn unfinished_line(&self) -> Option<ByteRange> {
        (self.position > self.line_start).then_some(self.current_range())
    }

    /// Whether the bytes after the last LF belong to something else than raw
    /// sensor data.
    pub fn has_unfinished_ordinary_line(&self) -> bool {
        !self.pending.is_empty() && !raw_stream::is_raw(&self.pending)
    }

    fn push_byte(&mut self, byte: u8) -> Option<DecodedLine> {
        self.position += 1;
        if byte != b'\n' {
            if self.pending.len() < MAX_LINE_BYTES {
                self.pending.push(byte);
            } else {
                self.too_long = true;
            }
            return None;
        }

        let content = if raw_stream::is_raw(&self.pending) {
            let line = (!self.too_long).then_some(self.pending.as_slice());
            (line.and_then(raw_stream::parse))
                .map(Message::Raw)
                .ok_or(FrameError::DamagedRawData)
        } else if self.too_long {
            Err(FrameError::LineTooLong)
        } else {
            parse_line(&self.pending)
        };
        let source = self.current_range();
        self.pending.clear();
        self.too_long = false;
        self.line_start = self.position;
        Some(DecodedLine { source, content })
    }

    fn current_range(&self) -> ByteRange {
        ByteRange {
            start: self.line_start,
            end: self.position,
        }
    }
}

fn parse_line(bytes: &[u8]) -> Result<Message, FrameError> {
    let line = std::str::from_utf8(bytes).map_err(|error| FrameError::InvalidEncoding {
        position: error.valid_up_to(),
    })?;
    if let Some((rpm, grams)) = split_legacy_reading(line.strip_suffix('\r').unwrap_or(line)) {
        return Ok(Message::LegacyReading {
            rpm: parse_rpm(Some(rpm))?,
            load: parse_load(Some(grams))?,
        });
    }
    match line
        .strip_suffix('\r')
        .ok_or(FrameError::MissingCarriageReturn)?
    {
        "TARE_OK" => Ok(Message::Confirmation(DeviceCommand::Tare)),
        "RPM_RESET_OK" => Ok(Message::Confirmation(DeviceCommand::ResetRpm)),
        text => parse_extended_frame(text).map(Message::Frame),
    }
}

/// Matches exactly two fields, so a damaged extended frame with any trace of
/// a third one is never reduced to a legacy reading.
fn split_legacy_reading(text: &str) -> Option<(&str, &str)> {
    text.split_once(';')
        .filter(|(_, second)| !second.contains(';'))
}

fn parse_extended_frame(text: &str) -> Result<DeviceFrame, FrameError> {
    let mut fields = text.split(';');
    let rpm = parse_rpm(fields.next())?;
    let load = parse_load(fields.next())?;
    let device_ms = parse_number(fields.next(), Field::DeviceMs)?;
    let sequence = parse_number(fields.next(), Field::Sequence)?;
    let state = extract_field_value(fields.next(), Field::State)?;
    if fields.next().is_some() {
        return Err(FrameError::ExtraField);
    }
    let load = match state {
        "OK" => LoadStatus::Fresh(load),
        "STALE" => LoadStatus::Stale,
        "TARING" => LoadStatus::Taring,
        _ => return Err(FrameError::UnsupportedState),
    };
    Ok(DeviceFrame {
        rpm,
        load,
        device_ms,
        sequence,
    })
}

fn parse_rpm(slot: Option<&str>) -> Result<Rpm, FrameError> {
    Rpm::new(parse_number(slot, Field::Rpm)?).map_err(FrameError::Measurement)
}

fn parse_load(slot: Option<&str>) -> Result<Grams, FrameError> {
    Grams::new(parse_number(slot, Field::Grams)?).map_err(FrameError::Measurement)
}

fn parse_number<T: std::str::FromStr>(
    slot: Option<&str>,
    expected: Field,
) -> Result<T, FrameError> {
    extract_field_value(slot, expected)?
        .parse()
        .map_err(|_| FrameError::InvalidNumber(expected))
}

fn extract_field_value(slot: Option<&str>, expected: Field) -> Result<&str, FrameError> {
    let text = slot
        .filter(|text| !text.is_empty())
        .ok_or(FrameError::MissingField(expected))?;
    text.strip_prefix(expected.prefix())
        .ok_or(FrameError::UnexpectedField { expected })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contents(lines: &[DecodedLine]) -> Vec<Result<Message, FrameError>> {
        lines.iter().map(|line| line.content).collect()
    }

    fn frame(line: &DecodedLine) -> DeviceFrame {
        match line.content {
            Ok(Message::Frame(frame)) => frame,
            other => panic!("expected a frame, got {other:?}"),
        }
    }

    #[test]
    fn keeps_only_the_unfinished_line_when_input_is_reused() {
        let mut decoder = FrameDecoder::default();
        let mut input = b"RPM:200.0;G:2.5;MS:8;SEQ:1;STATE:OK\r\nRPM:400".to_vec();
        let first = decoder.feed(&input);
        assert_eq!(first.len(), 1);
        assert_eq!(frame(&first[0]).rpm.value(), 200.0);
        input.fill(0);
        let next = decoder.feed(b".0;G:-1.5;MS:9;SEQ:2;STATE:OK\r\n");
        assert_eq!(next.len(), 1);
        let reading = frame(&next[0]);
        assert_eq!(reading.rpm.value(), 400.0);
        assert_eq!(reading.load, LoadStatus::Fresh(Grams::new(-1.5).unwrap()));
        assert_eq!((reading.device_ms, reading.sequence), (9, 2));
    }

    #[test]
    fn bounds_unterminated_input() {
        let mut decoder = FrameDecoder::default();
        assert!(decoder.feed(&[b'x'; MAX_LINE_BYTES + 1]).is_empty());
        assert_eq!(decoder.pending.len(), MAX_LINE_BYTES);
        assert_eq!(
            contents(&decoder.feed(b"\n")),
            [Err(FrameError::LineTooLong)]
        );
    }

    #[test]
    fn distinguishes_missing_wrong_and_empty_numeric_fields() {
        assert_eq!(
            parse_line(b"RPM:1;;MS:1;SEQ:2;STATE:OK\r"),
            Err(FrameError::MissingField(Field::Grams))
        );
        assert_eq!(
            parse_line(b"RPM:1;MS:1;G:2;SEQ:2;STATE:OK\r"),
            Err(FrameError::UnexpectedField {
                expected: Field::Grams
            })
        );
        assert_eq!(
            parse_line(b"RPM:1;G:;MS:1;SEQ:2;STATE:OK\r"),
            Err(FrameError::InvalidNumber(Field::Grams))
        );
    }

    #[test]
    fn accepts_equivalent_numeric_formats() {
        let mut decoder = FrameDecoder::default();
        let standard = contents(&decoder.feed(b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n"));
        assert!(matches!(standard.as_slice(), [Ok(Message::Frame(_))]));
        for frame in [
            b"RPM:3e3;G:-1000;MS:1200;SEQ:5;STATE:OK\r\n".as_slice(),
            b"RPM:+3000;G:-1e3;MS:1200;SEQ:5;STATE:OK\r\n",
            b"RPM:3000.000;G:-1000.00;MS:1200;SEQ:5;STATE:OK\r\n",
        ] {
            assert_eq!(contents(&decoder.feed(frame)), standard);
        }
    }

    #[test]
    fn identifies_invalid_device_counters() {
        assert_eq!(
            parse_line(b"RPM:1;G:2;MS:4294967296;SEQ:1;STATE:OK\r"),
            Err(FrameError::InvalidNumber(Field::DeviceMs))
        );
        assert_eq!(
            parse_line(b"RPM:1;G:2;MS:0;SEQ:-5;STATE:OK\r"),
            Err(FrameError::InvalidNumber(Field::Sequence))
        );
    }

    #[test]
    fn encoding_position_counts_bytes_from_line_start() {
        let mut decoder = FrameDecoder::default();
        assert!(decoder.feed(b"RPM:1;G:").is_empty());
        assert_eq!(
            contents(&decoder.feed(b"\xc3\xa9\xff\r\n")),
            [Err(FrameError::InvalidEncoding { position: 10 })]
        );
    }

    #[test]
    fn accepts_exactly_256_bytes_before_lf() {
        let suffix = "1;G:1;MS:0;SEQ:0;STATE:OK\r";
        let padding = "0".repeat(256 - "RPM:".len() - suffix.len());
        let line = format!("RPM:{padding}{suffix}\n");
        assert_eq!(line.len(), 257);
        let mut decoder = FrameDecoder::default();
        assert!(decoder.feed(line.as_bytes())[0].content.is_ok());
    }

    #[test]
    fn unavailable_load_drops_the_placeholder_and_keeps_the_rest() {
        for (state, load) in [("STALE", LoadStatus::Stale), ("TARING", LoadStatus::Taring)] {
            let line = format!("RPM:3050.0;G:0.0;MS:1400;SEQ:6;STATE:{state}\r\n");
            let lines = FrameDecoder::default().feed(line.as_bytes());
            let expected = DeviceFrame {
                rpm: Rpm::new(3050.0).unwrap(),
                load,
                device_ms: 1400,
                sequence: 6,
            };
            assert_eq!(frame(&lines[0]), expected);
        }
        assert_eq!(
            parse_line(b"RPM:1;G:0;MS:1;SEQ:1;STATE:NEW\r"),
            Err(FrameError::UnsupportedState)
        );
    }

    #[test]
    fn confirmations_require_the_exact_text_and_crlf() {
        for (text, command) in [
            ("TARE_OK", DeviceCommand::Tare),
            ("RPM_RESET_OK", DeviceCommand::ResetRpm),
        ] {
            assert_eq!(
                parse_line(format!("{text}\r").as_bytes()),
                Ok(Message::Confirmation(command))
            );
            assert_eq!(
                parse_line(text.as_bytes()),
                Err(FrameError::MissingCarriageReturn)
            );
            assert!(parse_line(format!("{text} \r").as_bytes()).is_err());
        }
    }

    #[test]
    fn legacy_reading_accepts_both_line_endings() {
        let expected = Ok(Message::LegacyReading {
            rpm: Rpm::new(3000.0).unwrap(),
            load: Grams::new(-1000.0).unwrap(),
        });
        assert_eq!(parse_line(b"RPM:3000.0;G:-1000.0"), expected);
        assert_eq!(parse_line(b"RPM:3000.0;G:-1000.0\r"), expected);
        assert_eq!(
            parse_line(b"RPM:-1;G:2"),
            Err(FrameError::Measurement(MeasurementError::InvalidRpm))
        );
        assert_eq!(
            parse_line(b"RPM:1;G:x"),
            Err(FrameError::InvalidNumber(Field::Grams))
        );
    }

    #[test]
    fn damaged_extended_frame_is_not_a_legacy_reading() {
        for line in [
            b"RPM:1;G:2;".as_slice(),
            b"RPM:1;G:2;MS:3",
            b"RPM:1;G:2;MS:3;SEQ:4;STATE:OK",
        ] {
            assert_eq!(parse_line(line), Err(FrameError::MissingCarriageReturn));
        }
        for (line, expected) in [
            (b"G:2;RPM:1".as_slice(), Field::Rpm),
            (b"RPM:1;MS:3", Field::Grams),
        ] {
            assert_eq!(
                parse_line(line),
                Err(FrameError::UnexpectedField { expected })
            );
        }
        assert_eq!(
            parse_line(b"RPM:1;G:2;\r"),
            Err(FrameError::MissingField(Field::DeviceMs))
        );
    }
}
