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
mod gear;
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
use hamownia_infrastructure::settings::WindowSettings;

/// Opens the window and returns after it is closed. The session is saved then,
/// unless the operator chose not to wait. The caller should end the program.
pub fn run<P: Ports + Send + Sync + 'static>(setup: Setup<P>) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: describe_window(setup.settings.settings.window),
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "Hamownia KRT",
        options,
        Box::new(|_| Ok(Box::new(App::new(setup)))),
    )
}

/// The library keeps the window within the size of the monitor.
fn describe_window(remembered: Option<WindowSettings>) -> egui::ViewportBuilder {
    let window = remembered.unwrap_or(WindowSettings {
        size: [1280.0, 720.0],
        is_maximized: false,
    });
    let size = egui::Vec2::from(window.size).max(SMALLEST_WINDOW.into());
    egui::ViewportBuilder::default()
        .with_inner_size(size)
        .with_min_inner_size(SMALLEST_WINDOW)
        .with_maximized(window.is_maximized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_opens_as_it_was_but_never_too_small() {
        let open = |size, is_maximized| {
            let window = describe_window(Some(WindowSettings { size, is_maximized }));
            (window.inner_size.unwrap().into(), window.maximized)
        };
        assert_eq!(open([1000.0, 600.0], true), ([1000.0, 600.0], Some(true)));
        assert_eq!(open([1.0, 600.0], false), ([780.0, 600.0], Some(false)));
        let first = describe_window(None);
        assert_eq!(first.inner_size, Some([1280.0, 720.0].into()));
        assert_eq!(first.maximized, Some(false));
    }
}
