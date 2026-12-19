use hamownia_core::{Grams, MeasurementError, Rpm};

// Match measurement.Lines.feed: count CR but exclude LF.
const MAX_LINE_BYTES: usize = 256;

/// A fresh reading from an extended STATE:OK frame.
/// Both device counters wrap at the u32 boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FreshReading {
    pub rpm: Rpm,
    pub load: Grams,
    pub device_ms: u32,
    pub sequence: u32,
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
    Measurement(MeasurementError),
}

/// Keeps the unfinished line across calls for a single byte stream.
#[derive(Default)]
pub struct FrameDecoder {
    pending: Vec<u8>,
    too_long: bool,
}

impl FrameDecoder {
    /// Returns one result per LF, in stream order. An unfinished line produces
    /// no result. Only extended CRLF frames in firmware order with STATE:OK
    /// are supported. The caller can reuse the input buffer immediately.
    /// RPM and G accept finite f64 values including integers and scientific
    /// notation. RPM must be non-negative.
    /// The 256-byte limit includes CR and excludes LF. For a longer line,
    /// the decoder discards excess bytes, returns [`FrameError::LineTooLong`]
    /// at LF, then resumes with the next line.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<Result<FreshReading, FrameError>> {
        let mut results = Vec::new();
        for &byte in chunk {
            if let Some(result) = self.push_byte(byte) {
                results.push(result);
            }
        }
        results
    }

    fn push_byte(&mut self, byte: u8) -> Option<Result<FreshReading, FrameError>> {
        if byte != b'\n' {
            if self.pending.len() < MAX_LINE_BYTES {
                self.pending.push(byte);
            } else {
                self.too_long = true;
            }
            return None;
        }

        let result = if self.too_long {
            Err(FrameError::LineTooLong)
        } else {
            parse_line(&self.pending)
        };
        self.pending.clear();
        self.too_long = false;
        Some(result)
    }
}

fn parse_line(bytes: &[u8]) -> Result<FreshReading, FrameError> {
    let line = std::str::from_utf8(bytes).map_err(|error| FrameError::InvalidEncoding {
        position: error.valid_up_to(),
    })?;
    let mut fields = line
        .strip_suffix('\r')
        .ok_or(FrameError::MissingCarriageReturn)?
        .split(';');
    let rpm = parse_number(fields.next(), Field::Rpm)?;
    let grams = parse_number(fields.next(), Field::Grams)?;
    let device_ms = parse_number(fields.next(), Field::DeviceMs)?;
    let sequence = parse_number(fields.next(), Field::Sequence)?;
    let state = extract_field_value(fields.next(), Field::State)?;
    if fields.next().is_some() {
        return Err(FrameError::ExtraField);
    }
    if state != "OK" {
        return Err(FrameError::UnsupportedState);
    }
    Ok(FreshReading {
        rpm: Rpm::new(rpm).map_err(FrameError::Measurement)?,
        load: Grams::new(grams).map_err(FrameError::Measurement)?,
        device_ms,
        sequence,
    })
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

    #[test]
    fn keeps_only_the_unfinished_line_when_input_is_reused() {
        let mut decoder = FrameDecoder::default();
        let mut input = b"RPM:200.0;G:2.5;MS:8;SEQ:1;STATE:OK\r\nRPM:400".to_vec();
        let first = decoder.feed(&input);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].unwrap().rpm.value(), 200.0);
        input.fill(0);
        let next = decoder.feed(b".0;G:-1.5;MS:9;SEQ:2;STATE:OK\r\n");
        assert_eq!(next.len(), 1);
        let reading = next[0].unwrap();
        assert_eq!(reading.rpm.value(), 400.0);
        assert_eq!(reading.load.value(), -1.5);
        assert_eq!((reading.device_ms, reading.sequence), (9, 2));
    }

    #[test]
    fn bounds_unterminated_input() {
        let mut decoder = FrameDecoder::default();
        assert!(decoder.feed(&[b'x'; MAX_LINE_BYTES + 1]).is_empty());
        assert_eq!(decoder.pending.len(), MAX_LINE_BYTES);
        assert_eq!(decoder.feed(b"\n"), [Err(FrameError::LineTooLong)]);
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
        let standard = decoder.feed(b"RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n");
        assert!(matches!(standard.as_slice(), [Ok(_)]));
        for frame in [
            b"RPM:3e3;G:-1000;MS:1200;SEQ:5;STATE:OK\r\n".as_slice(),
            b"RPM:+3000;G:-1e3;MS:1200;SEQ:5;STATE:OK\r\n",
            b"RPM:3000.000;G:-1000.00;MS:1200;SEQ:5;STATE:OK\r\n",
        ] {
            assert_eq!(decoder.feed(frame), standard);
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
            decoder.feed(b"\xc3\xa9\xff\r\n"),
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
        assert!(decoder.feed(line.as_bytes())[0].is_ok());
    }
}
