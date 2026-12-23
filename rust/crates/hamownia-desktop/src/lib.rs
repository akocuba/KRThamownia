//! The window of the operator.
//!
//! [`Setup`] supplies the ports and the file names, so that examples and tests
//! can run the same window without a device.

mod app;
mod arm;
mod build;
mod link;
mod screen;

pub use app::{App, Setup};

use eframe::egui;
use hamownia_infrastructure::serial::Ports;

/// Opens the window and returns after it is closed and the session is saved.
pub fn run<P: Ports + Send + Sync + 'static>(setup: Setup<P>) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 720.0]),
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "Hamownia KRT",
        options,
        Box::new(|_| Ok(Box::new(App::new(setup)))),
    )
}
