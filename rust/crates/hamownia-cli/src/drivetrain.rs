//! The gear given by the user or recorded in a file.

use crate::text::{decimal, rounded};
use clap::Args;
use hamownia_core::{Chain, Drivetrain, Gear, GearRatio};
use serde::Serialize;

#[derive(Args)]
pub struct DrivetrainArguments {
    #[arg(
        long,
        value_name = "BIEG",
        value_parser = parse_gear,
        allow_hyphen_values = true,
        help = "Bieg od 1 do 6. Moment i moc dotyczą wtedy wału silnika",
        help_heading = "Opcje"
    )]
    gear: Option<Gear>,
    #[arg(
        long,
        value_name = "ZĘBY",
        value_parser = parse_chain,
        allow_hyphen_values = true,
        requires = "gear",
        conflicts_with = "ratio",
        help = "Zęby łańcucha na silniku i pompie, od 5 do 99. Tylko z --gear, bez tej opcji 14/52",
        help_heading = "Opcje"
    )]
    chain: Option<Chain>,
    #[arg(
        long,
        value_name = "PRZEŁOŻENIE",
        value_parser = parse_ratio,
        allow_hyphen_values = true,
        conflicts_with = "gear",
        help = "Zamiast --gear: obroty silnika na jeden obrót pompy, np. 13.2",
        help_heading = "Opcje"
    )]
    ratio: Option<GearRatio>,
}

impl DrivetrainArguments {
    pub fn drivetrain(&self) -> Option<Drivetrain> {
        let chain = self.chain.unwrap_or_default();
        let selected = self.gear.map(|gear| Drivetrain::from_gear(gear, chain));
        selected.or(self.ratio.map(Drivetrain::from_ratio))
    }
}

/// The failure names the argument, so the reason only has to exist.
fn parse_gear(text: &str) -> Result<Gear, String> {
    let number = text.parse().map_err(|_| "not a number".to_owned())?;
    Gear::new(number).map_err(|error| format!("{error:?}"))
}

/// The engine first, e.g. `14/52`.
fn parse_chain(text: &str) -> Result<Chain, String> {
    let teeth = |text: &str| text.parse().map_err(|_| "not a number".to_owned());
    let (engine, pump) = text.split_once('/').ok_or("no slash")?;
    Chain::new(teeth(engine)?, teeth(pump)?).map_err(|error| format!("{error:?}"))
}

fn parse_ratio(text: &str) -> Result<GearRatio, String> {
    let value = text.parse().map_err(|_| "not a number".to_owned())?;
    GearRatio::new(value).map_err(|error| format!("{error:?}"))
}

pub fn describe(drivetrain: Drivetrain) -> String {
    describe_as(drivetrain, "bieg", "przełożenie")
}

/// The form used after "dla".
pub fn describe_after_for(drivetrain: Drivetrain) -> String {
    describe_as(drivetrain, "biegu", "przełożenia")
}

fn describe_as(drivetrain: Drivetrain, gear_word: &str, ratio_word: &str) -> String {
    let ratio = drivetrain.ratio().value();
    match drivetrain.selection() {
        Some((gear, chain)) => format!(
            "{}. {gear_word}, łańcuch {}/{}, przełożenie {}",
            gear.number(),
            chain.engine(),
            chain.pump(),
            rounded(ratio, 3)
        ),
        None => format!("{ratio_word} {}", decimal(ratio)),
    }
}

/// All values are `null` when the file has no gear. Without a gear, but with a
/// ratio, the user gave the ratio itself.
#[derive(Debug, Default, Serialize)]
pub struct DrivetrainReport {
    pub gear: Option<u8>,
    pub chain: Option<ChainReport>,
    pub gear_ratio: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct ChainReport {
    engine_teeth: u8,
    pump_teeth: u8,
}

impl From<Option<Drivetrain>> for DrivetrainReport {
    fn from(drivetrain: Option<Drivetrain>) -> Self {
        let selection = drivetrain.and_then(Drivetrain::selection);
        Self {
            gear: selection.map(|(gear, _)| gear.number()),
            chain: selection.map(|(_, chain)| ChainReport {
                engine_teeth: chain.engine(),
                pump_teeth: chain.pump(),
            }),
            gear_ratio: drivetrain.map(|drivetrain| drivetrain.ratio().value()),
        }
    }
}
