//! The result on the engine shaft, calculated again for a gear given by the user.

use crate::drivetrain::{DrivetrainReport, describe, describe_after_for};
use crate::text::{decimal, rounded};
use hamownia_core::{Drivetrain, Measurement, MeasurementError, Sample};
use hamownia_infrastructure::replay::Replay;
use hamownia_infrastructure::session_file::RecordedSession;
use serde::Serialize;
use std::fmt::{self, Write};

pub struct Recalculation {
    drivetrain: Drivetrain,
    measurements: Vec<Measurement>,
    /// As recorded, for the same measurements.
    recorded: Vec<Option<Drivetrain>>,
    /// Some recorded results have no replayed measurement.
    incomplete: bool,
}

impl Recalculation {
    pub fn new(
        recorded: &RecordedSession,
        replay: &Replay,
        drivetrain: Drivetrain,
    ) -> Result<Self, MeasurementError> {
        let measurements = replay.session().measurements().iter();
        let measurements = measurements.map(|measurement| measurement.recalculate(drivetrain));
        Ok(Self {
            drivetrain,
            measurements: measurements.collect::<Result<_, _>>()?,
            recorded: (replay.session().measurements().iter())
                .map(Measurement::drivetrain)
                .collect(),
            incomplete: replay.unmatched_results(recorded).next().is_some(),
        })
    }

    pub fn write_text(&self, out: &mut String, details: bool) -> fmt::Result {
        writeln!(out)?;
        if self.incomplete {
            writeln!(
                out,
                "Nie przeliczono zapisanych wyników bez odpowiednika w odtworzeniu"
            )?;
        }
        if self.measurements.is_empty() {
            if !self.incomplete {
                writeln!(out, "Nic nie przeliczono: nagranie nie zawiera pomiaru")?;
            }
            return Ok(());
        }
        writeln!(
            out,
            "Przeliczono dla {}. Plik bez zmian",
            describe_after_for(self.drivetrain)
        )?;
        writeln!(out, "  Bez uwzględnienia strat w napędzie")?;
        if self.measurements.len() > 1 {
            writeln!(
                out,
                "  To samo przełożenie dla wszystkich pomiarów: {}",
                self.measurements.len()
            )?;
        }
        for (measurement, recorded) in self.measurements.iter().zip(&self.recorded) {
            write!(out, "  Pomiar {}", measurement.number())?;
            if let Some(recorded) = recorded {
                write!(out, ", w pliku: {}", describe(*recorded))?;
            }
            write_maxima(out, measurement, details)?;
        }
        Ok(())
    }

    pub fn report(&self, details: bool) -> Report {
        Report {
            drivetrain: Some(self.drivetrain).into(),
            measurements: (self.measurements.iter())
                .map(|measurement| MeasurementReport {
                    number: measurement.number(),
                    max_torque: measurement.max_torque().map(SampleReport::new),
                    max_power: measurement.max_power().map(SampleReport::new),
                    samples: details.then(|| {
                        measurement
                            .samples()
                            .iter()
                            .map(SampleReport::new)
                            .collect()
                    }),
                })
                .collect(),
        }
    }
}

fn write_maxima(out: &mut String, measurement: &Measurement, details: bool) -> fmt::Result {
    let (Some(torque), Some(power)) = (measurement.max_torque(), measurement.max_power()) else {
        return writeln!(out, ": brak próbek, więc nie ma czego przeliczyć");
    };
    writeln!(
        out,
        "\n    Maks. moment na silniku: {} N·m przy {} RPM, na pompie {} N·m",
        rounded(torque.reading.calculation.torque.newton_meters(), 2),
        decimal(torque.reading.rpm.value()),
        rounded(torque.reading.calculation.pump_torque.newton_meters(), 2)
    )?;
    writeln!(
        out,
        "    Maks. moc: {} KM przy {} RPM",
        rounded(power.reading.calculation.power.metric_horsepower(), 2),
        decimal(power.reading.rpm.value())
    )?;
    if details {
        for sample in measurement.samples() {
            let calculation = &sample.reading.calculation;
            writeln!(
                out,
                "      {} s: {} RPM, {} N·m, {} KM, SEQ {}",
                rounded(sample.elapsed.as_secs_f64(), 3),
                decimal(sample.reading.rpm.value()),
                rounded(calculation.torque.newton_meters(), 2),
                rounded(calculation.power.metric_horsepower(), 2),
                sample.sequence
            )?;
        }
    }
    Ok(())
}

#[derive(Serialize)]
pub struct Report {
    #[serde(flatten)]
    drivetrain: DrivetrainReport,
    measurements: Vec<MeasurementReport>,
}

#[derive(Serialize)]
struct MeasurementReport {
    number: usize,
    max_torque: Option<SampleReport>,
    max_power: Option<SampleReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    samples: Option<Vec<SampleReport>>,
}

#[derive(Serialize)]
struct SampleReport {
    elapsed_us: u128,
    rpm: f64,
    load_g: f64,
    torque_nm: f64,
    pump_torque_nm: f64,
    power_km: f64,
    sequence: u32,
}

impl SampleReport {
    fn new(sample: &Sample) -> Self {
        let calculation = &sample.reading.calculation;
        Self {
            elapsed_us: sample.elapsed.as_micros(),
            rpm: sample.reading.rpm.value(),
            load_g: calculation.load.value(),
            torque_nm: calculation.torque.newton_meters(),
            pump_torque_nm: calculation.pump_torque.newton_meters(),
            power_km: calculation.power.metric_horsepower(),
            sequence: sample.sequence,
        }
    }
}
