//! The program of the operator. It uses the serial ports of this computer.
// The released program has no console window of its own.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use hamownia_desktop::{Setup, create_dated_file, windows_font};
use hamownia_infrastructure::serial::SystemPorts;
use hamownia_infrastructure::settings::SettingsFile;
use std::env;
use std::path::PathBuf;

fn main() -> eframe::Result {
    let documents = env::home_dir().unwrap_or_default().join("Documents");
    let directory = documents.join("Hamownia").join("Sesje");
    hamownia_desktop::run(Setup {
        ports: SystemPorts,
        create_file: Box::new(move |info| create_dated_file(&directory, info)),
        banner: None,
        session_ended: Box::new(|_| {}),
        font: windows_font(),
        settings: open_settings(),
    })
}

/// Without this directory of Windows nothing is remembered.
fn open_settings() -> SettingsFile {
    let directory = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    directory.map_or_else(SettingsFile::default, |directory| {
        SettingsFile::open(directory.join("Hamownia").join("settings.toml"))
    })
}
