//! Writes every synthetic session to a new temporary directory.

#[path = "../tests/scenarios/mod.rs"]
mod scenarios;

use hamownia_infrastructure::session_file::SessionId;
use std::error::Error;
use std::fs;

fn main() -> Result<(), Box<dyn Error>> {
    let name = format!("hamownia-sessions-{}", SessionId::new_random());
    let directory = std::env::temp_dir().join(name);
    fs::create_dir(&directory)?;
    for scenario in scenarios::all().map_err(|error| format!("{error:?}"))? {
        let path = directory.join(scenario.name).with_extension("krt");
        scenario
            .write(&path)
            .map_err(|error| format!("{error:?}"))?;
        let measurements = scenario.live().measurements().len();
        println!("{} (measurements: {measurements})", path.display());
    }
    Ok(())
}
