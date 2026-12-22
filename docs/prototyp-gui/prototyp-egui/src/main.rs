//! Throwaway egui prototype of the A2 operator screen. Sample data only: no port, no storage.

mod chart;
mod sample_data;
mod selftest;
mod snapshot;
mod theme;

use chart::{ChartView, FULL_RPM, Quantity, find_max, find_nearest};
use eframe::egui::{
    self, Align, Align2, Color32, ComboBox, Key, Layout, Rect, RichText, Shape, Stroke, TextEdit,
    Ui, UiBuilder, pos2, vec2,
};
use sample_data::{CURRENT, OTHER_SESSION, PREVIOUS, Sample};
use snapshot::{Phase, Snapshot, format_number};
use std::time::{Duration, Instant};
use theme::*;

/// The Arduino sketch in the repository sends one frame every 200 ms.
const FRAME_S: f64 = 0.2;

#[derive(Clone, Copy, PartialEq)]
enum Reference {
    OtherSession,
    Previous,
    None,
}

impl Reference {
    const ALL: [Self; 3] = [Self::OtherSession, Self::Previous, Self::None];

    fn name(self) -> &'static str {
        match self {
            Self::OtherSession => "Pomiar 1, sesja z 14 grudnia",
            Self::Previous => "Pomiar 2, ta sesja",
            Self::None => "bez porównania",
        }
    }

    fn samples(self) -> &'static [Sample] {
        match self {
            Self::OtherSession => OTHER_SESSION,
            Self::Previous => PREVIOUS,
            Self::None => &[],
        }
    }
}

struct App {
    snap: Snapshot,
    started: Option<Instant>,
    reference: Reference,
    chart: ChartView,
    enlarged: bool,
    port: &'static str,
    arm: String,
    styled_for: f32,
    shot: Option<String>,
    frames: u32,
    selftest: Option<selftest::SelfTest>,
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let app = App::from_args(&args);
    let small = args.iter().any(|a| a == "--maly");
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size(if small { vec2(1280.0, 720.0) } else { vec2(1600.0, 900.0) })
        .with_maximized(app.shot.is_none() && app.selftest.is_none())
        .with_title("Hamownia KRT, prototyp A2 w egui (F1–F4 przełącza stany)");
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "podglad-a2",
        options,
        Box::new(move |cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            install_fonts(&cc.egui_ctx);
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            Ok(Box::new(app))
        }),
    )
}

impl eframe::App for App {
    /// Screenshots and the self-test must not depend on where the real mouse happens to be.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if self.shot.is_some() || self.selftest.is_some() {
            raw_input.events.clear();
        }
        if let Some(test) = &mut self.selftest {
            raw_input.events.extend(test.next_events());
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_keys(&ctx);
        self.advance(&ctx);

        // Everything scales with the window, as in the HTML mock-up.
        let window = ui.max_rect();
        let u = (window.width() / 100.0).min(window.height() / 56.25);
        if (u - self.styled_for).abs() > 0.01 {
            self.styled_for = u;
            apply_style(&ctx, u);
        }
        ui.painter().rect_filled(window, 0.0, GROUND);
        let r = Rect::from_min_max(window.min + vec2(1.8, 1.4) * u, window.max - vec2(1.8, 1.1) * u);

        let header_height = if self.enlarged { 5.0 } else { 6.0 } * u;
        let header = Rect::from_min_size(r.min, vec2(r.width(), header_height));
        self.header(ui, header, u);

        let top = header.bottom() + 1.2 * u;
        let panel = if self.enlarged {
            let row = Rect::from_min_size(pos2(r.left(), top), vec2(r.width(), 5.4 * u));
            self.plates(ui, row, u);
            Rect::from_min_max(pos2(r.left(), row.bottom() + 0.9 * u), r.max)
        } else {
            let bottom = r.bottom() - 4.8 * u;
            let column = Rect::from_min_max(pos2(r.left(), top), pos2(r.left() + 25.0 * u, bottom));
            self.plates(ui, column, u);
            self.footer(ui, Rect::from_min_max(pos2(r.left(), bottom + 1.2 * u), r.max), u);
            Rect::from_min_max(pos2(column.right() + 1.4 * u, top), pos2(r.right(), bottom))
        };
        ui.painter().rect_filled(panel, 0.0, PANEL);
        let inner = panel.shrink2(vec2(1.2, 0.9) * u);
        self.comparison(ui, inner, u);
        let plot = Rect::from_min_max(inner.min + vec2(0.0, 7.0 * u), inner.max);
        self.chart.show(ui, plot, u, &self.snap, self.reference.samples());

        self.save_screenshot(&ctx);
        if let Some(mut test) = self.selftest.take() {
            test.check(self, &ctx, frame.info().cpu_usage);
            self.selftest = Some(test);
        }
    }
}

impl App {
    /// `--stan gotowy|trwa|brak|utrata --duzy --maly --kursor RPM --zblizenie OD DO --zrzut plik.png`
    fn from_args(args: &[String]) -> Self {
        let after = |flag: &str, n: usize| {
            let at = args.iter().position(|a| a == flag)?;
            args.get(at + n).cloned()
        };
        let number = |flag: &str, n: usize| after(flag, n).and_then(|v| v.parse::<f64>().ok());
        let rpm = number("--zblizenie", 1).zip(number("--zblizenie", 2)).unwrap_or(FULL_RPM);
        let mut app = Self {
            snap: Snapshot::ready(),
            started: None,
            reference: Reference::OtherSession,
            chart: ChartView { rpm, cursor: number("--kursor", 1), torque: true, power: true },
            enlarged: args.iter().any(|a| a == "--duzy"),
            port: "COM4",
            arm: "0,50".into(),
            styled_for: 0.0,
            shot: after("--zrzut", 1),
            frames: 0,
            selftest: args.iter().any(|a| a == "--proba").then(Default::default),
        };
        match after("--stan", 1).as_deref() {
            Some("trwa") => app.snap = Snapshot::at(7.0),
            Some("brak") => app.snap = Snapshot::at(9.4),
            Some("utrata") => app.snap = Snapshot::lost(),
            Some(_) => {}
            None if app.selftest.is_some() => {}
            None => app.start(),
        }
        app
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let fixed = [
            (Key::F1, Snapshot::ready as fn() -> Snapshot),
            (Key::F2, || Snapshot::at(7.0)),
            (Key::F3, || Snapshot::at(9.4)),
            (Key::F4, Snapshot::lost),
        ];
        for (key, make) in fixed {
            if ctx.input(|i| i.key_pressed(key)) {
                self.started = None;
                self.snap = make();
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.enlarged = false;
        }
    }

    fn start(&mut self) {
        self.started = Some(Instant::now());
        self.snap = Snapshot::at(0.0);
    }

    fn stop(&mut self) {
        self.started = None;
        self.snap = Snapshot::finished(self.snap.count);
    }

    fn advance(&mut self, ctx: &egui::Context) {
        let Some(started) = self.started else { return };
        let t = (started.elapsed().as_secs_f64() / FRAME_S).floor() * FRAME_S;
        if t > CURRENT[CURRENT.len() - 1].time_s + 0.01 {
            return self.stop();
        }
        self.snap = Snapshot::at(t);
        ctx.request_repaint_after(Duration::from_millis(30));
    }

    fn header(&mut self, ui: &mut Ui, r: Rect, u: f32) {
        let logo = Rect::from_min_size(pos2(r.left(), r.center().y - 1.16 * u), vec2(11.5, 2.33) * u);
        ui.put(logo, egui::Image::new(egui::include_image!("../assets/krt.svg")).alt_text("KRT"));

        let mut x = r.left() + 12.7 * u;
        for (i, name) in ["Pomiar", "Historia", "Diagnostyka"].into_iter().enumerate() {
            let (font, color) = match i {
                0 => (bold(1.4 * u), TEXT),
                _ => (regular(1.4 * u), TEXT_DIM),
            };
            let at = pos2(x + 0.8 * u, r.center().y);
            let right = text(ui.painter(), at, Align2::LEFT_CENTER, name, font, color).right() + 0.8 * u;
            if i == 0 {
                let line = Rect::from_x_y_ranges(x..=right, r.bottom() - 0.35 * u..=r.bottom());
                ui.painter().rect_filled(line, 0.0, ORANGE);
            }
            x = right;
        }

        let stop = Rect::from_min_max(pos2(r.right() - 9.4 * u, r.top()), r.max);
        let start = stop.translate(vec2(-10.6 * u, 0.0));
        let banner = Rect::from_x_y_ranges(x + 1.2 * u..=start.left() - 1.2 * u, r.y_range());
        self.banner(ui, banner, u);

        let measuring = self.snap.is_measuring();
        let can_start = !measuring && self.snap.phase != Phase::Lost;
        let font = bold(2.5 * u);
        if button(ui, start, "Start", font.clone(), Look::Filled(ORANGE), can_start).clicked() {
            self.start();
        }
        if button(ui, stop, "Stop", font, Look::Filled(Color32::WHITE), measuring).clicked() {
            self.stop();
        }
    }

    fn banner(&self, ui: &Ui, r: Rect, u: f32) {
        let (fill, color) = match self.snap.phase {
            Phase::Ready | Phase::Finished => (TEXT, PANEL),
            Phase::Running => (GREEN, Color32::WHITE),
            Phase::Stale => (YELLOW, PANEL),
            Phase::Lost => (RED, Color32::WHITE),
        };
        let p = ui.painter();
        slanted_banner(p, r, 2.2 * u, fill);
        let middle = pos2(r.left() + 3.6 * u, r.top() + r.height() * 0.6);
        let size = if self.enlarged { 2.3 } else { 2.7 } * u;
        text(p, middle, Align2::LEFT_BOTTOM, self.snap.title(), narrow_bold(size), color);
        text(p, middle, Align2::LEFT_TOP, &self.snap.detail, narrow(1.35 * u), color);
    }

    fn plates(&self, ui: &Ui, r: Rect, u: f32) {
        let s = &self.snap;
        let max = |q: Quantity| {
            let m = find_max(s.samples(), q)?;
            let (value, rpm) = (format_number(q.of(m), 1), format_number(m.rpm, 0));
            Some(format!("maks. {value} przy {rpm} RPM"))
        };
        let last = |value: fn(&Sample) -> f64, decimals| {
            s.last.map(|l| format!("ostatnio {}", format_number(value(&l), decimals)))
        };
        let rows = [
            ("RPM teraz", s.rpm, 0, None, last(|l| l.rpm, 0)),
            ("Moment teraz, N·m", s.torque_nm, 1, max(Quantity::Torque), last(|l| l.torque_nm, 1)),
            ("Moc teraz, KM", s.power_km, 1, max(Quantity::Power), last(|l| l.power_km, 1)),
        ];
        let p = ui.painter();
        for (i, (label, value, decimals, max, last)) in rows.into_iter().enumerate() {
            let i = i as f32;
            let (fill, color, digits_color) = match value {
                Some(_) => (ORANGE, PANEL, PANEL),
                None => (PLATE_OFF, TEXT, TEXT_OFF),
            };
            let digits = value.map_or("—".into(), |v| format_number(v, decimals));
            let note = if value.is_some() { max } else { last }.unwrap_or_default();
            let note_color = if value.is_none() && s.phase == Phase::Stale { YELLOW } else { color };
            if self.enlarged {
                let w = (r.width() - 2.0 * u) / 3.0;
                let plate = Rect::from_min_size(r.min + vec2(i * (w + u), 0.0), vec2(w, r.height()));
                p.rect_filled(plate, 0.0, fill);
                let at = plate.left_center() + vec2(1.4 * u, 0.0);
                let end = text(p, at, Align2::LEFT_CENTER, label, regular(1.4 * u), color).right();
                let at = pos2(end + u, plate.center().y);
                text(p, at, Align2::LEFT_CENTER, digits, narrow_bold(4.6 * u), digits_color);
                let at = plate.right_center() - vec2(1.4 * u, 0.0);
                // The number and the note share one row, so the note goes on two lines.
                let (first, second) = note.split_once(" przy ").unwrap_or((&note, ""));
                if second.is_empty() {
                    text(p, at, Align2::RIGHT_CENTER, first, regular(1.25 * u), note_color);
                } else {
                    text(p, at, Align2::RIGHT_BOTTOM, first, regular(1.2 * u), note_color);
                    text(p, at, Align2::RIGHT_TOP, format!("przy {second}"), regular(1.2 * u), note_color);
                }
            } else {
                let h = (r.height() - 2.0 * u) / 3.0;
                let plate = Rect::from_min_size(r.min + vec2(0.0, i * (h + u)), vec2(r.width(), h));
                cut_plate(p, plate, vec2(1.1, 2.6) * u, fill);
                let at = plate.left_top() + vec2(1.4, 0.8) * u;
                text(p, at, Align2::LEFT_TOP, label, regular(1.6 * u), color);
                let at = plate.right_center() - vec2(1.4 * u, 0.0);
                text(p, at, Align2::RIGHT_CENTER, digits, narrow_bold(8.2 * u), digits_color);
                let at = plate.left_bottom() + vec2(1.4, -0.8) * u;
                text(p, at, Align2::LEFT_BOTTOM, note, regular(1.45 * u), note_color);
            }
        }
    }

    /// Legend and exact values in one: maxima, or the nearest samples when the pointer is on the chart.
    fn comparison(&mut self, ui: &mut Ui, r: Rect, u: f32) {
        let columns = [r.left(), r.left() + 26.0 * u, r.left() + 39.2 * u];
        let p = ui.painter().clone();
        let mode = match self.chart.cursor {
            Some(rpm) => format!("Przy kursorze, {} RPM", format_number(rpm, 0)),
            None => "Wartości maksymalne".into(),
        };
        for (x, title) in columns.into_iter().zip([mode.as_str(), "Moment", "Moc"]) {
            text(&p, pos2(x, r.top()), Align2::LEFT_TOP, title, regular(1.2 * u), TEXT_DIM);
        }

        let small = || regular(1.35 * u);
        for (row, run) in [self.snap.samples(), self.reference.samples()].into_iter().enumerate() {
            let y = r.top() + (2.7 + 2.4 * row as f32) * u;
            let swatch = [pos2(r.left(), y), pos2(r.left() + 3.2 * u, y)];
            if row == 0 {
                p.line_segment(swatch, Stroke::new(0.4 * u, TEXT));
                let at = pos2(r.left() + 4.0 * u, y);
                text(&p, at, Align2::LEFT_CENTER, "Pomiar 3, bieżący", small(), TEXT);
            } else {
                p.extend(Shape::dashed_line(&swatch, Stroke::new(0.24 * u, TEXT), 0.6 * u, 0.4 * u));
            }
            for (x, q, unit) in [(columns[1], Quantity::Torque, "N·m"), (columns[2], Quantity::Power, "KM")] {
                let sample = match self.chart.cursor {
                    Some(rpm) => find_nearest(run, rpm),
                    None => find_max(run, q),
                };
                let at = pos2(x, y);
                let Some(s) = sample else {
                    text(&p, at, Align2::LEFT_CENTER, "—", small(), TEXT);
                    continue;
                };
                let value = format_number(q.of(s), 1);
                let end = text(&p, at, Align2::LEFT_CENTER, value, bold(1.6 * u), TEXT).right();
                let rest = format!("{unit} przy {}", format_number(s.rpm, 0));
                text(&p, pos2(end + 0.4 * u, y), Align2::LEFT_CENTER, rest, small(), TEXT);
            }
        }

        let picker = Rect::from_min_size(r.min + vec2(4.0, 3.9) * u, vec2(21.2, 2.4) * u);
        ui.scope_builder(UiBuilder::new().max_rect(picker), |ui| {
            ComboBox::from_id_salt("reference")
                .width(picker.width())
                .truncate()
                .selected_text(self.reference.name())
                .show_ui(ui, |ui| {
                    for option in Reference::ALL {
                        ui.selectable_value(&mut self.reference, option, option.name());
                    }
                });
        });

        let place = |col: f32, row: f32| {
            let at = pos2(r.right() - (15.3 - col * 7.9) * u, r.top() + row * 3.1 * u);
            Rect::from_min_size(at, vec2(7.4, 2.6) * u)
        };
        let font = regular(1.2 * u);
        let toggle = |on| if on { Look::Filled(TEXT) } else { Look::Outline };
        let look = toggle(self.chart.torque);
        if button(ui, place(0.0, 0.0), "Moment", font.clone(), look, true).clicked() {
            self.chart.torque ^= true;
        }
        let look = toggle(self.chart.power);
        if button(ui, place(1.0, 0.0), "Moc", font.clone(), look, true).clicked() {
            self.chart.power ^= true;
        }
        if button(ui, place(0.0, 1.0), "Całość", font, Look::Outline, true).clicked() {
            self.chart.show_all();
        }
        let label = if self.enlarged { "Zmniejsz" } else { "Powiększ" };
        let look = Look::Filled(ORANGE);
        if button(ui, place(1.0, 1.0), label, bold(1.2 * u), look, true).clicked() {
            self.enlarged ^= true;
        }
    }

    fn footer(&mut self, ui: &mut Ui, r: Rect, u: f32) {
        let online = self.snap.phase != Phase::Lost;
        let measuring = self.snap.is_measuring();
        let row = UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center));
        let note = |text: &str| RichText::new(text).font(regular(1.15 * u)).color(TEXT_DIM);
        ui.scope_builder(row, |ui| {
            ui.spacing_mut().item_spacing.x = u;
            ui.label("Port");
            ui.add_enabled_ui(!online, |ui| {
                let ports = ComboBox::from_id_salt("port").width(7.6 * u).selected_text(self.port);
                ports.show_ui(ui, |ui| {
                    for port in ["COM3", "COM4"] {
                        ui.selectable_value(&mut self.port, port, port);
                    }
                });
            });
            let (rect, _) = ui.allocate_exact_size(vec2(7.0, 2.8) * u, egui::Sense::hover());
            let label = if online { "Rozłącz" } else { "Połącz" };
            button(ui, rect, label, regular(1.35 * u), Look::Outline, true);
            ui.add_space(1.4 * u);
            ui.label("Ramię, m");
            let arm = TextEdit::singleline(&mut self.arm).desired_width(5.0 * u);
            ui.add_enabled(!measuring, arm.background_color(PLATE_OFF).align(egui::Align2::LEFT_CENTER));
            if measuring {
                ui.label(note("zablokowane"));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(note("Dane przykładowe, nie ze stanowiska"));
                ui.add_space(1.4 * u);
                let (what, when) = match online {
                    true => ("Zapis działa", "potwierdzony 0,4 s temu"),
                    false => ("Sesja zapisana", "plik zamknięty o 14:41:25"),
                };
                ui.label(when);
                ui.label(RichText::new(what).font(bold(1.35 * u)));
            });
        });
    }

    fn save_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.clone() else { return };
        self.frames += 1;
        ctx.request_repaint();
        if self.frames != 20 {
            return;
        }
        let closing = ctx.clone();
        ctx.request_screenshot(move |pixels| {
            save_png(&path, &pixels);
            closing.send_viewport_cmd(egui::ViewportCommand::Close);
        });
    }
}

fn save_png(path: &str, pixels: &egui::ColorImage) {
    let [w, h] = pixels.resolution();
    let color = image::ColorType::Rgba8;
    let saved = image::save_buffer(path, pixels.as_raw(), w as u32, h as u32, color);
    println!("{path}: {w}x{h} {saved:?}");
}
