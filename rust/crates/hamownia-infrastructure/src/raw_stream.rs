//! Raw sensor data sent by the sketch between frames: every edge of the
//! revolution sensor, every HX711 conversion and the zero after a tare.

use crate::arduino_protocol::{DecodedLine, FrameError, Message};
use std::time::Duration;

/// A line without its checksum. Times are microseconds of the device clock,
/// which wraps after about 71 minutes. Numbers wrap after 65 535.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RawLine {
    Edges {
        first_number: u16,
        count: u16,
        first_at_us: u32,
    },
    Load {
        number: u16,
        at_us: u32,
        value: i32,
    },
    Zero {
        at_us: u32,
        value: i32,
        units_per_gram: f64,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RawCounts {
    pub edges: u64,
    pub lost_edges: u64,
    pub loads: u64,
    pub lost_loads: u64,
    pub zeros: u64,
    /// Their edges or conversion also count as lost, because the next line
    /// shows the gap.
    pub damaged_lines: u64,
}

impl RawCounts {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// The clock may go back by less than this between lines, because edges wait on
/// the board for a full line.
const LONGEST_WAIT_US: u32 = 1_000_000;

/// Lines delayed on their way to the program come faster than they were sent,
/// so the clock may get ahead of the program by less than this.
const LONGEST_DELAY: Duration = Duration::from_secs(10);

/// Finds gaps in the numbers of edges and conversions.
#[derive(Debug, Default, PartialEq)]
pub struct RawMonitor {
    counts: RawCounts,
    /// When the last line came and its device time.
    last: Option<(Duration, u32)>,
    next_edge: Option<u16>,
    next_load: Option<u16>,
}

impl RawMonitor {
    pub fn counts(&self) -> RawCounts {
        self.counts
    }

    /// Skips lines without raw data.
    pub fn receive(&mut self, at: Duration, line: &DecodedLine) {
        match line.content {
            Ok(Message::Raw(line)) => self.count(at, line),
            Err(FrameError::DamagedRawData) => self.counts.damaged_lines += 1,
            _ => {}
        }
    }

    /// Data lost before the first line is unknown. After a restart the sketch
    /// numbers from zero, so a gap is then counted from there.
    fn count(&mut self, at: Duration, line: RawLine) {
        let (RawLine::Edges {
            first_at_us: at_us, ..
        }
        | RawLine::Load { at_us, .. }
        | RawLine::Zero { at_us, .. }) = line;
        let last = self.last.replace((at, at_us));
        if last.is_some_and(|(last, last_us)| {
            is_restart(at.saturating_sub(last), at_us.wrapping_sub(last_us))
        }) {
            self.next_edge = Some(0);
            self.next_load = Some(0);
        }
        let counts = &mut self.counts;
        match line {
            RawLine::Edges {
                first_number,
                count,
                ..
            } => {
                counts.lost_edges += count_missing(self.next_edge, first_number);
                counts.edges += u64::from(count);
                self.next_edge = Some(first_number.wrapping_add(count));
            }
            RawLine::Load { number, .. } => {
                counts.lost_loads += count_missing(self.next_load, number);
                counts.loads += 1;
                self.next_load = Some(number.wrapping_add(1));
            }
            RawLine::Zero { .. } => counts.zeros += 1,
        }
    }
}

/// `step_us` is the change of the device clock. The clock wraps, so a restart
/// looks like a step forward too long for the time that has passed.
fn is_restart(passed: Duration, step_us: u32) -> bool {
    let went_back_a_little = step_us > u32::MAX - LONGEST_WAIT_US;
    let step = Duration::from_micros(step_us.into());
    !went_back_a_little && step > passed + LONGEST_DELAY
}

fn count_missing(expected: Option<u16>, number: u16) -> u64 {
    expected.map_or(0, |expected| u64::from(number.wrapping_sub(expected)))
}

/// Recognizes also the unfinished beginning of a raw line. No other line of the
/// device starts like this.
pub fn is_raw(line: &[u8]) -> bool {
    match line {
        [b'P' | b'W' | b'Z'] => true,
        [b'P' | b'W' | b'Z', digit, ..] => is_hex_digit(*digit),
        _ => false,
    }
}

/// `line` still ends with CR. `None` means that it is damaged.
pub fn parse(line: &[u8]) -> Option<RawLine> {
    let text = std::str::from_utf8(line).ok()?.strip_suffix('\r')?;
    let (body, sum) = text.split_once('*')?;
    if parse_hex(sum, 2)? != u32::from(checksum(body.as_bytes())) {
        return None;
    }
    let (kind, rest) = body.split_at_checked(1)?;
    match kind {
        "P" => parse_edges(rest),
        "W" => {
            let (number, rest) = parse_number(rest)?;
            let (at, value) = rest.split_once(' ')?;
            Some(RawLine::Load {
                number,
                at_us: parse_hex(at, 8)?,
                value: value.parse().ok()?,
            })
        }
        "Z" => {
            let (at, rest) = rest.split_once(' ')?;
            let (value, units_per_gram) = rest.split_once(' ')?;
            Some(RawLine::Zero {
                at_us: parse_hex(at, 8)?,
                value: value.parse().ok()?,
                units_per_gram: units_per_gram.parse().ok().filter(|units| *units > 0.0)?,
            })
        }
        _ => None,
    }
}

/// The first edge has its time, the next ones the time since the previous one.
fn parse_edges(text: &str) -> Option<RawLine> {
    let (first_number, rest) = parse_number(text)?;
    let mut edges = rest.strip_prefix(['+', '-'])?.split(['+', '-']);
    let first_at_us = parse_hex(edges.next()?, 8)?;
    let mut count = 1;
    for interval in edges {
        interval.parse::<u32>().ok()?;
        count += 1;
    }
    Some(RawLine::Edges {
        first_number,
        count,
        first_at_us,
    })
}

fn parse_number(text: &str) -> Option<(u16, &str)> {
    let (number, rest) = text.split_at_checked(4)?;
    Some((parse_hex(number, 4)?.try_into().ok()?, rest))
}

fn parse_hex(text: &str, digits: usize) -> Option<u32> {
    let valid = text.len() == digits && text.bytes().all(is_hex_digit);
    valid.then(|| u32::from_str_radix(text, 16).ok())?
}

fn is_hex_digit(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'A'..=b'F')
}

/// CRC-8 with the polynomial 0x07.
fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |sum, byte| {
        (0..8).fold(sum ^ byte, |sum, _| {
            let shifted = sum << 1;
            if sum & 0x80 == 0 {
                shifted
            } else {
                shifted ^ 0x07
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGES: &[u8] = b"P0A3F-07BFA480+1148-52+32-8000*42\r";
    const LOAD: &[u8] = b"W01C207BFB120 -182344*BE\r";
    const ZERO: &[u8] = b"Z07BFB120 -201133 214.4*D0\r";

    fn sealed(body: &str) -> Vec<u8> {
        format!("{body}*{:02X}\r", checksum(body.as_bytes())).into_bytes()
    }

    /// Received and lost edges, then received and lost conversions.
    fn count(lines: &[RawLine]) -> [u64; 4] {
        count_timed(&lines.iter().map(|line| (0, *line)).collect::<Vec<_>>())
    }

    /// With the second in which each line came.
    fn count_timed(lines: &[(u64, RawLine)]) -> [u64; 4] {
        let mut monitor = RawMonitor::default();
        for (second, line) in lines {
            monitor.count(Duration::from_secs(*second), *line);
        }
        let counts = monitor.counts();
        [
            counts.edges,
            counts.lost_edges,
            counts.loads,
            counts.lost_loads,
        ]
    }

    fn edges(first_number: u16, count: u16, first_at_us: u32) -> RawLine {
        RawLine::Edges {
            first_number,
            count,
            first_at_us,
        }
    }

    fn load(number: u16, at_us: u32) -> RawLine {
        RawLine::Load {
            number,
            at_us,
            value: 0,
        }
    }

    #[test]
    fn examples_from_the_protocol_are_read() {
        assert_eq!(checksum(b"123456789"), 0xF4);
        assert_eq!(parse(EDGES), Some(edges(0x0A3F, 5, 0x07BF_A480)));
        assert_eq!(
            parse(LOAD),
            Some(RawLine::Load {
                number: 0x01C2,
                at_us: 0x07BF_B120,
                value: -182_344
            })
        );
        assert_eq!(
            parse(ZERO),
            Some(RawLine::Zero {
                at_us: 0x07BF_B120,
                value: -201_133,
                units_per_gram: 214.4
            })
        );
    }

    #[test]
    fn every_changed_or_missing_byte_is_noticed() {
        for line in [EDGES, LOAD, ZERO] {
            for position in 0..line.len() {
                for bit in 0..8 {
                    let mut damaged = line.to_vec();
                    damaged[position] ^= 1 << bit;
                    assert_eq!(parse(&damaged), None, "{position} {bit}");
                }
                assert_eq!(parse(&line[..position]), None);
            }
        }
    }

    #[test]
    fn a_valid_checksum_does_not_excuse_a_wrong_layout() {
        for body in [
            "P0A3F",
            "P0A3F07BFA480",
            "P0A3F-07BFA48",
            "P0a3f-07BFA480",
            "P0A3F-07BFA480+",
            "P0A3F-07BFA480+1x",
            "W01C207BFB120",
            "W01C207BFB120 1.5",
            "W01C207BFB12 1",
            "Z07BFB120 1",
            "Z07BFB120 1 0",
            "Z07BFB120 1 NaN",
            "",
        ] {
            assert_eq!(parse(&sealed(body)), None, "{body}");
        }
        assert!(parse(&sealed("P0A3F-07BFA480")).is_some());
    }

    #[test]
    fn a_raw_line_is_recognized_by_its_beginning() {
        for line in [&b"P"[..], b"P0A", b"W01", b"Z0", b"PF*broken"] {
            assert!(is_raw(line));
        }
        for line in [&b""[..], b"RPM:1", b"PPM:1", b"TARE_OK", b"P\r", b"0A3F"] {
            assert!(!is_raw(line));
        }
    }

    #[test]
    fn gaps_are_counted_in_both_streams() {
        // The example from docs/protocol.md: 12 edges are missing.
        let lines = [edges(0x0A3F, 5, 0), edges(0x0A50, 2, 50)];
        assert_eq!(count(&lines), [7, 12, 0, 0]);
        let lines = [load(7, 0), edges(3, 1, 10), load(8, 20), load(11, 30)];
        assert_eq!(count(&lines), [1, 0, 3, 2]);
    }

    #[test]
    fn wrapped_numbers_and_clock_are_no_loss() {
        let lines = [
            edges(0xFFFE, 2, u32::MAX - 100),
            load(0xFFFF, u32::MAX - 50),
            // Waited on the board longer than the conversion.
            edges(0, 1, u32::MAX - 80),
            load(0, 40),
        ];
        assert_eq!(count(&lines), [3, 0, 2, 0]);
    }

    #[test]
    fn a_restart_is_no_loss_but_its_lost_beginning_is() {
        let before = [load(500, 60_000_000), edges(900, 4, 60_000_000)];
        let after = [load(0, 400_000), edges(0, 3, 500_000)];
        assert_eq!(count(&[before, after].concat()), [7, 0, 2, 0]);
        let after = [load(2, 600_000), edges(6, 3, 700_000)];
        assert_eq!(count(&[before, after].concat()), [7, 6, 2, 2]);
    }

    #[test]
    fn a_restart_is_noticed_at_any_time_of_the_clock() {
        for minute in [1, 10, 35, 36, 40, 70, 71] {
            let clock = minute * 60_000_000;
            let before = [(0, edges(900, 4, clock)), (0, load(500, clock))];
            let after = [(2, load(0, 400_000)), (2, edges(0, 3, 500_000))];
            let counts = count_timed(&[before, after].concat());
            assert_eq!(counts, [7, 0, 2, 0], "{minute} min");
        }
    }

    #[test]
    fn time_without_lines_and_late_lines_are_no_restart() {
        for minutes in [1, 40, 71] {
            let clock = minutes * 60_000_000;
            let lines = [
                (0, load(7, 1000)),
                (60 * u64::from(minutes), load(8, 1000 + clock)),
            ];
            assert_eq!(count_timed(&lines), [0, 0, 2, 0], "{minutes} min");
        }
        // The program stood still for 9 s and then got all lines at once.
        let clock = u32::MAX - 4_000_000;
        let lines = (0..10).map(|number| {
            let line = load(number, clock.wrapping_add(1_000_000 * u32::from(number)));
            (if number == 0 { 0 } else { 9 }, line)
        });
        assert_eq!(count_timed(&lines.collect::<Vec<_>>()), [0, 0, 10, 0]);
    }
}
