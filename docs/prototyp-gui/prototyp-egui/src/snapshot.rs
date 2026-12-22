//! What the screen shows at one moment. Replaces the real runtime with canned data.

use crate::sample_data::{CURRENT, STALE_RPM, Sample};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Ready,
    Running,
    Stale,
    Lost,
    Finished,
}

pub struct Snapshot {
    pub phase: Phase,
    pub detail: String,
    pub rpm: Option<f64>,
    pub torque_nm: Option<f64>,
    pub power_km: Option<f64>,
    /// Last good reading, shown small when the current value is missing.
    pub last: Option<Sample>,
    /// Number of accepted samples of the current run.
    pub count: usize,
    /// RPM ranges without data. Curves are not joined across them.
    pub gaps: Vec<(f64, f64)>,
}

impl Snapshot {
    pub fn ready() -> Self {
        Self::idle(Phase::Ready, "Można rozpocząć pomiar 3.".into(), 0)
    }

    pub fn finished(count: usize) -> Self {
        let detail = format!("Pomiar 3, próbek: {count}. Można rozpocząć następny.");
        Self::idle(Phase::Finished, detail, count)
    }

    fn idle(phase: Phase, detail: String, count: usize) -> Self {
        Self {
            phase,
            detail,
            rpm: Some(1840.0),
            torque_nm: Some(0.12),
            power_km: Some(0.03),
            last: None,
            count,
            gaps: find_gaps(&CURRENT[..count]),
        }
    }

    pub fn lost() -> Self {
        let count = CURRENT.len();
        Self {
            phase: Phase::Lost,
            detail: format!("COM4 nie odpowiada. Pomiar 3 przerwany, zachowane próbki: {count}."),
            rpm: None,
            torque_nm: None,
            power_km: None,
            last: CURRENT.last().copied(),
            count,
            gaps: find_gaps(CURRENT),
        }
    }

    /// State `t` seconds into the run. Values come from the latest frame, without smoothing.
    pub fn at(t: f64) -> Self {
        let accepted = CURRENT.iter().take_while(|s| s.time_s <= t + 0.01);
        let count = accepted.count().max(1);
        let last = CURRENT[count - 1];
        let mut gaps = find_gaps(&CURRENT[..count]);
        let stale = STALE_RPM.iter().find(|(time, _)| (time - t).abs() < 0.01);

        let (phase, detail, rpm, load) = match stale {
            Some(&(_, rpm)) => {
                gaps.push((last.rpm, rpm));
                let age = format_number(t - last.time_s, 1);
                let detail = format!("Brak nowych danych obciążenia od {age} s. Pomiar trwa.");
                (Phase::Stale, detail, rpm, None)
            }
            None => {
                let detail = format!("Pomiar 3, {} s, próbek: {count}.", format_number(t, 1));
                (Phase::Running, detail, last.rpm, Some(last))
            }
        };
        Self {
            phase,
            detail,
            rpm: Some(rpm),
            torque_nm: load.map(|s| s.torque_nm),
            power_km: load.map(|s| s.power_km),
            last: Some(last),
            count,
            gaps,
        }
    }

    pub fn title(&self) -> &'static str {
        match self.phase {
            Phase::Ready => "Gotowy",
            Phase::Running => "Pomiar trwa",
            Phase::Stale => "Brak świeżego odczytu",
            Phase::Lost => "Utrata połączenia",
            Phase::Finished => "Pomiar zakończony",
        }
    }

    pub fn is_measuring(&self) -> bool {
        matches!(self.phase, Phase::Running | Phase::Stale)
    }

    pub fn samples(&self) -> &'static [Sample] {
        &CURRENT[..self.count]
    }
}

fn find_gaps(samples: &[Sample]) -> Vec<(f64, f64)> {
    let broken = samples.windows(2).filter(|w| is_gap(&w[0], &w[1]));
    broken.map(|w| (w[0].rpm, w[1].rpm)).collect()
}

pub fn is_gap(a: &Sample, b: &Sample) -> bool {
    b.time_s - a.time_s > 0.3
}

/// Polish formatting: decimal comma and a narrow space between thousands.
pub fn format_number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push('\u{202f}');
        }
        out.push(digit);
    }
    if !fraction.is_empty() {
        out.push(',');
        out.push_str(fraction);
    }
    out
}
