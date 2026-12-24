//! The window of the operator.
//!
//! [`Setup`] supplies the ports and the file names, so that examples and tests
//! can run the same window without a device.

mod app;
mod arm;
mod build;
mod chart;
mod comparison;
mod cursor;
mod files;
mod link;
mod paint;
mod screen;
mod theme;
mod view;
mod viewport;

pub use app::{App, Setup};
pub use files::{NewFile, create_dated_file, create_first_free};
pub use theme::{SMALLEST_WINDOW, windows_font};

use eframe::egui;
use hamownia_infrastructure::serial::Ports;

/// Opens the window and returns after it is closed. The session is saved then,
/// unless the operator chose not to wait. The caller should end the program.
pub fn run<P: Ports + Send + Sync + 'static>(setup: Setup<P>) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size(SMALLEST_WINDOW),
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "Hamownia KRT",
        options,
        Box::new(|_| Ok(Box::new(App::new(setup)))),
    )
}
