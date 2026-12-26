//! Draws the parts of [`Screen`] that inform the operator, and the controls
//! that change only the view of the chart. Those of the measurement are in `app`.

use crate::paint::{Button, CheckBox, Look, announce, cut, fit, fit_parts, fit_path, put, slanted};
use crate::screen::{Maxima, Message, NO_VALUE, Number, Row, Screen, Tone};
use crate::theme::{
    GREEN, GREEN_TEXT, GRID, ORANGE, PANEL, PLATE_OFF, POWER, Places, RED, RED_TEXT, TEXT,
    TEXT_DIM, TEXT_OFF, TORQUE, YELLOW, bold, narrow, narrow_bold, regular,
};
use crate::viewport::{Series, Viewport};
use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    Align2, Color32, FontId, Galley, Painter, Pos2, Rect, ScrollArea, Shape, Stroke, Ui, UiBuilder,
    pos2, vec2,
};
use std::path::Path;
use std::sync::Arc;

/// The state and, below it, why the last operation failed.
pub fn draw_status(ui: &mut Ui, places: &Places, screen: &Screen, problems: &[&str]) {
    let (place, u) = (places.status, places.unit);
    let (fill, color) = match screen.status.tone {
        Tone::Good if screen.can_stop => (GREEN, Color32::WHITE),
        Tone::Plain | Tone::Good => (TEXT, PANEL),
        // Red is for what has ended. A measurement that lasts can still be saved.
        Tone::Error if !screen.can_stop => (RED, Color32::WHITE),
        Tone::Warning | Tone::Error => (YELLOW, PANEL),
    };
    slanted(ui.painter(), place, 2.2 * u, fill);
    let inside = Rect::from_min_max(
        place.min + vec2(3.2, 0.3) * u,
        place.max - vec2(2.6, 0.3) * u,
    );
    // Must not be lost on the ground of a calm state.
    let problem_color = if fill == TEXT { RED } else { color };
    let texts: Vec<_> = std::iter::once(screen.status.text.as_str())
        .chain(problems.iter().copied())
        .collect();
    let galleys = fit_status(
        ui.painter(),
        &texts,
        [color, problem_color],
        inside.size().into(),
        u,
    );
    let height: f32 = galleys.iter().map(|galley| galley.size().y).sum();
    let mut top = inside.center().y - height / 2.0;
    for (text, galley) in texts.into_iter().zip(galleys) {
        let at = pos2(inside.left(), top);
        top = put(ui, at, Align2::LEFT_TOP, text, galley).bottom();
    }
}

/// The largest letters with which all the texts have room in the box.
fn fit_status(
    painter: &Painter,
    texts: &[&str],
    [color, problem_color]: [Color32; 2],
    [width, height]: [f32; 2],
    u: f32,
) -> Vec<Arc<Galley>> {
    let lay_out = |title: f32, detail: f32, rows: usize| -> Vec<_> {
        let texts = texts.iter().enumerate().map(|(number, text)| {
            let (font, color) = match number {
                0 => (narrow_bold(title * u), color),
                _ => (narrow_bold(detail * u), problem_color),
            };
            let mut job = LayoutJob::simple((*text).to_owned(), font, color, width);
            job.wrap = TextWrapping {
                max_rows: rows,
                ..TextWrapping::wrap_at_width(width)
            };
            painter.layout_job(job)
        });
        texts.collect()
    };
    let sizes = [(2.7, 1.7), (2.3, 1.6), (2.0, 1.4), (1.7, 1.25), (1.5, 1.15)];
    for (title, detail) in sizes {
        let galleys = lay_out(title, detail, usize::MAX);
        if galleys.iter().map(|galley| galley.size().y).sum::<f32>() <= height {
            return galleys;
        }
    }
    // Two problems at once with long explanations of the system.
    lay_out(1.5, 1.15, if texts.len() > 2 { 1 } else { 2 })
}

pub fn draw_numbers(ui: &mut Ui, places: &Places, screen: &Screen) {
    let plates = [
        ("RPM teraz", &screen.rpm, None),
        ("Moment teraz, N·m", &screen.torque, None),
        ("Moc teraz, KM", &screen.power, None),
        ("Nacisk teraz, kg", &screen.load, Some(&screen.load_limit)),
    ];
    for (place, (title, number, limit)) in places.plates.into_iter().zip(plates) {
        let plate = Plate {
            title,
            number,
            limit,
            warns: limit.is_some() && screen.warns_of_load,
            measuring: screen.can_stop,
        };
        plate.draw(ui, place, places.unit);
    }
}

struct Plate<'a> {
    title: &'a str,
    number: &'a Number,
    limit: Option<&'a String>,
    warns: bool,
    measuring: bool,
}

impl Plate<'_> {
    fn draw(self, ui: &mut Ui, place: Rect, u: f32) {
        let missing = self.number.now == NO_VALUE;
        let (fill, color) = if missing {
            (PLATE_OFF, TEXT)
        } else if self.warns {
            (YELLOW, PANEL)
        } else {
            (ORANGE, PANEL)
        };
        cut(ui.painter(), place, vec2(1.1, 2.6) * u, fill);
        let inside = place.shrink2(vec2(1.4, 0.8) * u);

        let title = fit(
            ui.painter(),
            self.title,
            &regular(1.6 * u),
            color,
            inside.width(),
        );
        put(ui, inside.left_top(), Align2::LEFT_TOP, self.title, title);

        if missing {
            // A shape and not a letter, so that it stands level with the text.
            let line = Rect::from_min_max(
                inside.right_center() - vec2(4.6, 0.48) * u,
                inside.right_center() + vec2(0.0, 0.48) * u,
            );
            ui.painter().rect_filled(line, 0.0, TEXT_OFF);
            announce(ui, line, NO_VALUE);
            if let Some(last) = &self.number.last {
                let color = if self.measuring { YELLOW } else { TEXT };
                let width = line.left() - inside.left() - u;
                let galley = fit(ui.painter(), last, &regular(1.9 * u), color, width);
                put(ui, inside.left_center(), Align2::LEFT_CENTER, last, galley);
            }
        } else {
            let now = &self.number.now;
            // Lower than the middle, because the title is above.
            let at = inside.right_center() + vec2(0.0, 0.75 * u);
            // A number is never cut, only smaller.
            let lay_out =
                |size: f32| (ui.painter()).layout_no_wrap(now.clone(), narrow_bold(size), color);
            let natural = lay_out(6.6 * u);
            let scale = (0.98 * inside.width() / natural.size().x).min(1.0);
            let galley = lay_out(6.6 * u * scale);
            put(ui, at, Align2::RIGHT_CENTER, now, galley);
        }

        if let Some(limit) = self.limit {
            let font = regular(1.45 * u);
            let galley = fit(ui.painter(), limit, &font, color, inside.width());
            let at = inside.left_bottom();
            put(ui, at, Align2::LEFT_BOTTOM, limit, galley);
        }
    }
}

/// The place of the list with the measurements to compare with, in the second
/// row of the exact results.
pub fn place_choice(places: &Places) -> Rect {
    let u = places.unit;
    let place = places.maxima;
    Rect::from_min_size(
        pos2(place.left() + 3.4 * u, place.bottom() - 2.4 * u),
        vec2(28.6, 2.4) * u,
    )
}

/// The exact results of the last measurement and of the one compared with it,
/// or their samples at the `pointer`. The headings and the lines are also the
/// legend of the chart, which this way covers no curve. The headings hide and
/// show torque and power.
pub fn draw_maxima(
    ui: &mut Ui,
    places: &Places,
    maxima: Option<&Maxima>,
    reference: Option<&Maxima>,
    warnings: &[String],
    pointer: Option<f64>,
    view: &mut Viewport,
) {
    let (place, u) = (places.maxima, places.unit);
    let columns = [0.0, 33.5, 51.0].map(|x| place.left() + x * u);
    let widths = [32.0, 16.5, place.width() / u - 51.0].map(|width| width * u);
    let small = regular(1.2 * u);

    let title = pointer.map_or_else(
        || "Wartości maksymalne".to_owned(),
        |rpm| format!("Przy kursorze, {rpm:.0} RPM"),
    );
    let title = &title;
    let galley = fit(ui.painter(), title, &small, TEXT_DIM, widths[0]);
    let middle = place.top() + galley.size().y / 2.0;
    // The second row of warnings needs some of its place.
    let raised = if warnings.len() > 1 { 0.75 * u } else { 0.0 };
    let at = pos2(columns[0], middle - raised);
    let title = put(ui, at, Align2::LEFT_CENTER, title, galley);
    let right = columns[0] + widths[0];
    let mut put_warning = |at: Pos2, size: f32, warning: &str| {
        let galley = fit(ui.painter(), warning, &bold(size), YELLOW, right - at.x);
        put(ui, at, Align2::LEFT_CENTER, warning, galley).right()
    };
    if let Some((first, others)) = warnings.split_first() {
        put_warning(pos2(title.right() + u, title.center().y), 1.2 * u, first);
        let mut at = pos2(columns[0], middle + 0.74 * u);
        for warning in others {
            at.x = put_warning(at, 1.1 * u, warning) + 1.2 * u;
        }
    }
    for (x, label, color, series) in [
        (columns[1], "Moment", TORQUE, Series::Torque),
        (columns[2], "Moc", POWER, Series::Power),
    ] {
        let corner = pos2(x, middle - u);
        let mark = CheckBox {
            label,
            font: small.clone(),
            color,
            checked: view.shows(series),
            enabled: view.can_toggle(series),
        };
        if mark.put(ui, Rect::from_min_size(corner, vec2(9.0, 2.0) * u)) {
            view.toggle(series);
            ui.request_repaint();
        }
    }

    let y = place.top() + 3.0 * u;
    let line = Stroke::new(0.42 * u, TEXT);
    let sample = columns[0]..=columns[0] + 2.6 * u;
    ui.painter().hline(sample.clone(), y, line);
    let (text, color) = match maxima {
        Some(maxima) => (maxima.title.as_str(), TEXT),
        None => ("Nie ma jeszcze pomiaru", TEXT_DIM),
    };
    let left = columns[0] + 3.4 * u;
    let width = columns[0] + widths[0] - left;
    let mut galley = fit(ui.painter(), text, &regular(1.5 * u), color, width);
    if galley.elided {
        // Only the longest reason of an interruption.
        galley = fit(ui.painter(), text, &narrow(1.5 * u), color, width);
    }
    put(ui, pos2(left, y), Align2::LEFT_CENTER, text, galley);

    let below = place_choice(places).center().y;
    if reference.is_some() {
        let ends = [pos2(*sample.start(), below), pos2(*sample.end(), below)];
        let line = Stroke::new(0.24 * u, TEXT);
        let dashes = Shape::dashed_line(&ends, line, 0.7 * u, 0.25 * u);
        ui.painter().extend(dashes);
    }
    for (maxima, y) in [(maxima, y), (reference, below)] {
        let Some(maxima) = maxima else {
            continue;
        };
        for (number, text) in [(1, &maxima.torque), (2, &maxima.power)] {
            let number_end = text
                .find(' ')
                .filter(|_| text.starts_with(|first: char| first == '-' || first.is_ascii_digit()));
            let (value, rest) = text.split_at(number_end.unwrap_or(0));
            let parts = [(value, bold(1.7 * u)), (rest, regular(1.35 * u))];
            let galley = fit_parts(ui.painter(), &parts, TEXT, widths[number]);
            let at = pos2(columns[number], y);
            put(ui, at, Align2::LEFT_CENTER, text, galley);
        }
    }
}

/// Above the chart. The place next to them tells that the current point of a
/// measurement is not on the chart.
pub fn draw_chart_buttons(ui: &mut Ui, places: &Places, view: &mut Viewport, is_beyond: bool) {
    let u = places.unit;
    let [whole, large] = places.chart_buttons;
    let button = |label, enabled| Button {
        label,
        font: regular(1.25 * u),
        hint: None,
        look: Look::Outlined,
        enabled,
    };
    if button("Całość", view.is_zoomed()).put(ui, whole) {
        view.show_all();
        ui.request_repaint();
    }
    let label = if view.is_large {
        "Zmniejsz"
    } else {
        "Duży wykres"
    };
    if button(label, true).put(ui, large) {
        view.is_large = !view.is_large;
        ui.request_repaint();
    }
    if is_beyond {
        let text = "Pomiar poza widokiem";
        let at = whole.left_center() - vec2(0.8 * u, 0.0);
        let galley = fit(ui.painter(), text, &narrow_bold(1.45 * u), YELLOW, 12.4 * u);
        put(ui, at, Align2::RIGHT_CENTER, text, galley);
    }
}

/// All measurements of the session. The newest three are visible at once.
pub fn draw_rows(ui: &mut Ui, places: &Places, rows: &[Row]) {
    let (place, u) = (places.rows, places.unit);
    let above = place.top() - 0.4 * u;
    (ui.painter()).hline(place.x_range(), above, Stroke::new(0.08 * u, GRID));
    let columns = [0.0, 6.2, 20.4, 28.0, 41.9, 55.4, place.width() / u - 1.0];
    ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let area = ScrollArea::vertical()
            .auto_shrink(false)
            .stick_to_bottom(true);
        area.show(ui, |ui| {
            for row in rows {
                let size = vec2(ui.available_width(), place.height() / 3.0);
                let (_, line) = ui.allocate_space(size);
                let texts = [
                    &row.title,
                    &row.settings,
                    &row.samples,
                    &row.torque,
                    &row.power,
                ];
                let texts = texts.map(|text| (text, TEXT));
                let saved = (&row.saved.text, color_on_dark(row.saved.tone));
                for ((text, color), edges) in
                    texts.into_iter().chain([saved]).zip(columns.windows(2))
                {
                    let width = (edges[1] - edges[0] - 0.6) * u;
                    let mut galley = fit(ui.painter(), text, &regular(1.2 * u), color, width);
                    if galley.size().y < 1.2 * u {
                        galley = fit(ui.painter(), text, &narrow(1.2 * u), color, width);
                    }
                    let at = line.left_center() + vec2(edges[0] * u, 0.0);
                    put(ui, at, Align2::LEFT_CENTER, text, galley);
                }
            }
        });
    });
}

/// The state of the saving, if it is known, and the file below it.
pub fn draw_storage(
    ui: &mut Ui,
    place: Rect,
    u: f32,
    storage: Option<&Message>,
    file: Option<&Path>,
) {
    let Some(storage) = storage else {
        if let Some(file) = file {
            draw_file(ui, place, u, place.bottom(), TEXT_DIM, file);
        }
        return;
    };
    let mut color = color_on_dark(storage.tone);
    let mut inside = place;
    if storage.tone == Tone::Error {
        // Must be seen from a distance, also when the rest of the screen is calm.
        ui.painter().rect_filled(place, 0.0, RED);
        inside = place.shrink2(vec2(1.0, 0.3) * u);
        color = Color32::WHITE;
    }
    let text = &storage.text;
    let parts = split_storage(text, u, storage.tone == Tone::Error);
    let mut galley = fit_parts(ui.painter(), &parts, color, inside.width());
    if galley.elided {
        galley = fit_two_rows(ui.painter(), &parts, color, inside.width());
    }
    let Some(file) = file else {
        put(ui, inside.left_center(), Align2::LEFT_CENTER, text, galley);
        return;
    };
    let first = put(ui, inside.left_top(), Align2::LEFT_TOP, text, galley);
    let color = match storage.tone {
        Tone::Error => Color32::WHITE,
        _ => TEXT_DIM,
    };
    let bottom = inside.bottom().max(first.bottom());
    draw_file(ui, inside, u, bottom, color, file);
}

/// A failure with its reason needs more room than there is in one row.
fn fit_two_rows(
    painter: &Painter,
    parts: &[(&str, FontId)],
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob {
        wrap: TextWrapping {
            max_rows: 2,
            ..TextWrapping::wrap_at_width(width)
        },
        ..LayoutJob::default()
    };
    for (text, font) in parts {
        let font = FontId::new(0.75 * font.size, font.family.clone());
        job.append(text, 0.0, TextFormat::simple(font, color));
    }
    painter.layout_job(job)
}

fn draw_file(ui: &mut Ui, inside: Rect, u: f32, bottom: f32, color: Color32, file: &Path) {
    let text = format!("Plik: {}", file.display());
    let galley = fit_path(ui.painter(), &text, &narrow(1.2 * u), color, inside.width());
    let at = pos2(inside.left(), bottom);
    put(ui, at, Align2::LEFT_BOTTOM, &text, galley);
}

/// What has happened stands out from its details.
fn split_storage(text: &str, u: f32, failed: bool) -> [(&str, FontId); 2] {
    let end = if failed {
        text.find(['.', '('])
    } else {
        text.find(',')
    };
    let (what, details) = text.split_at(end.unwrap_or(text.len()));
    if failed {
        [(what, bold(1.7 * u)), (details, narrow(1.45 * u))]
    } else {
        [(what, bold(1.35 * u)), (details, regular(1.35 * u))]
    }
}

pub fn color_on_dark(tone: Tone) -> Color32 {
    match tone {
        Tone::Plain => TEXT,
        Tone::Good => GREEN_TEXT,
        Tone::Warning => YELLOW,
        Tone::Error => RED_TEXT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::tests::{colors_of, draw_shapes, has_ground};
    use crate::screen::{Connection, describe};
    use crate::theme::{SMALLEST_WINDOW, windows_font};
    use eframe::egui::Pos2;

    /// The longest texts of every place at the same time.
    fn longest() -> Screen {
        let message = |tone, text: &str| Message {
            tone,
            text: text.to_owned(),
        };
        let missing = || Number {
            now: NO_VALUE.to_owned(),
            last: Some("ostatnio -123,45".to_owned()),
        };
        let row = |number| Row {
            title: format!("Pomiar {number}"),
            settings: "6. bieg, 14/52, ramię 0,525 m".to_owned(),
            samples: "próbki: 1234".to_owned(),
            torque: "101,25 N·m przy 10000 RPM".to_owned(),
            power: "101,25 KM przy 10000 RPM".to_owned(),
            saved: message(Tone::Warning, "zapis niepotwierdzony"),
        };
        Screen {
            status: message(
                Tone::Error,
                "Pomiar przerwany: restart płytki albo uszkodzona linia. \
                 Odciąż i poczekaj na tarę",
            ),
            storage: Some(message(
                Tone::Error,
                "BŁĄD ZAPISU. W pliku dane do 1234,5 s (zapis nie nadążał za danymi)",
            )),
            rpm: Number {
                now: "10000".to_owned(),
                last: None,
            },
            torque: missing(),
            power: missing(),
            load: missing(),
            maxima: Some(Maxima {
                title: "Pomiar 12, przerwany: restart płytki albo uszkodzona linia".to_owned(),
                torque: "101,25 N·m przy 10000 RPM".to_owned(),
                power: "101,25 KM przy 10000 RPM".to_owned(),
            }),
            measurements: vec![row(10), row(11), row(12)],
            ..describe(Connection::None, false)
        }
    }

    #[test]
    fn longest_texts_are_whole_and_stay_in_their_places() {
        let screen = longest();
        let problem = "Tara odrzucona: płytka nie potwierdziła polecenia";
        for font in [windows_font(), None] {
            // Also a small window, other proportions and a screen scaled to 150%.
            for size in [
                [1280.0, 720.0],
                [1600.0, 900.0],
                [960.0, 540.0],
                [910.0, 480.0],
                SMALLEST_WINDOW,
                [1024.0, 768.0],
                [1920.0, 800.0],
            ] {
                for is_large in [false, true] {
                    let window = Rect::from_min_size(Pos2::ZERO, size.into());
                    let places = Places::arrange(window, is_large);
                    let shapes = draw_shapes(size, font.clone(), |ui, _| {
                        draw_status(ui, &places, &screen, &[problem]);
                        if !is_large {
                            draw_numbers(ui, &places, &screen);
                            draw_rows(ui, &places, &screen.measurements);
                        }
                        let maxima = screen.maxima.as_ref();
                        let warnings = longest_warnings();
                        for pointer in [None, Some(14_000.0)] {
                            let view = &mut Viewport::default();
                            draw_maxima(ui, &places, maxima, maxima, &warnings, pointer, view);
                        }
                        let view = &mut Viewport::default();
                        view.is_large = is_large;
                        draw_chart_buttons(ui, &places, view, true);
                        let left = places.footer.left() + 67.0 * places.unit;
                        let place = places.footer.with_min_x(left);
                        let file = Path::new("C:/Sesje/2026-12-23 14-44-12 (2).krt");
                        if let Some(storage) = &screen.storage {
                            draw_storage(ui, place, places.unit, Some(storage), Some(file));
                        }
                    });
                    let texts = shapes.into_iter().filter_map(|shape| match shape {
                        Shape::Text(text) => Some((text.visual_bounding_rect(), text.galley)),
                        _ => None,
                    });
                    let galleys: Vec<_> = texts.collect();
                    assert!(galleys.len() > 15, "{}", galleys.len());
                    // Two rows of warnings raise the title within the panel.
                    let maxima = places.maxima.with_min_y(places.panel.top());
                    let mut parts = vec![places.status, maxima, places.rows, places.footer];
                    if !is_large {
                        parts.extend(places.plates);
                    }
                    parts.extend(places.chart_buttons);
                    // After the mark of trial data, which ends here.
                    let note = places.chart_buttons[0];
                    let left = places.chart.left() + 27.5 * places.unit;
                    parts.push(note.with_max_x(note.left()).with_min_x(left));
                    for (place, galley) in galleys {
                        let text = galley.text();
                        assert!(!galley.elided, "{font:?} {size:?}: {text}");
                        let inside =
                            (parts.iter()).any(|part| part.expand(1.0).contains_rect(place));
                        assert!(inside, "{font:?} {size:?}: {text} {place:?}");
                    }
                }
            }
        }
    }

    fn longest_warnings() -> [String; 3] {
        [
            "Różne ramię: 0,525 m i 0,515 m",
            "Różny bieg: 6 i 5",
            "Różny łańcuch: 14/52 i 15/52",
        ]
        .map(str::to_owned)
    }

    #[test]
    fn warnings_are_whole_and_cover_nothing() {
        let screen = longest();
        let [arm, gear, chain] = longest_warnings();
        let all = [arm.clone(), gear.clone(), chain.clone()];
        let sets = [
            vec![arm.clone()],
            vec![gear.clone()],
            vec![chain.clone()],
            vec![arm.clone(), gear.clone()],
            vec![arm, chain.clone()],
            vec![gear, chain],
            all.to_vec(),
        ];
        for (font, size, pointer) in [windows_font(), None].into_iter().flat_map(|font| {
            let sizes = [SMALLEST_WINDOW, [1280.0, 720.0]].into_iter();
            sizes.flat_map(move |size| {
                [None, Some(14_000.0)].map(|pointer| (font.clone(), size, pointer))
            })
        }) {
            for warnings in &sets {
                let window = Rect::from_min_size(Pos2::ZERO, size.into());
                let places = Places::arrange(window, false);
                let shapes = draw_shapes(size, font.clone(), |ui, _| {
                    let maxima = screen.maxima.as_ref();
                    let view = &mut Viewport::default();
                    draw_maxima(ui, &places, maxima, maxima, warnings, pointer, view);
                });
                let texts = shapes.iter().filter_map(|shape| match shape {
                    Shape::Text(text) => Some((text.visual_bounding_rect(), &text.galley)),
                    _ => None,
                });
                let texts: Vec<_> = texts.collect();
                for warning in warnings {
                    let found = texts.iter().filter(|(_, galley)| galley.text() == warning);
                    assert_eq!(found.count(), 1, "{warning}");
                }
                for (index, (place, galley)) in texts.iter().enumerate() {
                    let text = galley.text();
                    assert!(!galley.elided, "{font:?} {size:?}: {text}");
                    assert!(places.panel.contains_rect(*place), "{size:?}: {text}");
                    for (other, galley) in &texts[index + 1..] {
                        let other_text = galley.text();
                        assert!(
                            !place.intersects(*other),
                            "{font:?} {size:?}: {text} {place} i {other_text} {other}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn numbers_are_whole_and_cover_no_other_text() {
        let mut screen = longest();
        for (rpm, value, load) in [
            ("0", "0,75", "0,0"),
            ("9000", "19,61", "-7,4"),
            ("12345", "-12,34", "-10,2"),
        ] {
            let now = |text: &str| Number {
                now: text.to_owned(),
                last: None,
            };
            screen.rpm = now(rpm);
            screen.torque = now(value);
            screen.power = now(value);
            screen.load = now(load);
            for font in [windows_font(), None] {
                for size in [SMALLEST_WINDOW, [1280.0, 720.0]] {
                    let window = Rect::from_min_size(Pos2::ZERO, size.into());
                    let places = Places::arrange(window, false);
                    let shapes = draw_shapes(size, font.clone(), |ui, _| {
                        draw_numbers(ui, &places, &screen);
                    });
                    let texts = shapes.iter().filter_map(|shape| match shape {
                        Shape::Text(text) => Some((text.visual_bounding_rect(), &text.galley)),
                        _ => None,
                    });
                    let texts: Vec<_> = texts.collect();
                    // Four titles, four numbers and the limit.
                    assert_eq!(texts.len(), 9);
                    for (index, (place, galley)) in texts.iter().enumerate() {
                        let text = galley.text();
                        assert!(!galley.elided, "{font:?} {size:?}: {text}");
                        let mut plates = places.plates.iter();
                        assert!(plates.any(|plate| plate.contains_rect(*place)), "{text}");
                        if [rpm, value, load].contains(&text) {
                            assert!(place.height() > 2.0 * places.unit, "{text} {place:?}");
                        }
                        for (other, galley) in &texts[index + 1..] {
                            let other_text = galley.text();
                            let covers = place.intersects(*other);
                            assert!(!covers, "{font:?} {size:?}: {text} i {other_text}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn only_the_current_load_near_the_limit_is_yellow() {
        let ground = |now: &str, warns| {
            let mut screen = longest();
            screen.load.now = now.to_owned();
            screen.warns_of_load = warns;
            let shapes = draw_shapes([1280.0, 720.0], None, |ui, _| {
                draw_numbers(ui, &Places::new(ui.max_rect()), &screen);
            });
            let plates = shapes.iter().filter_map(|shape| match shape {
                Shape::Path(path) => Some(path.fill),
                _ => None,
            });
            plates.collect::<Vec<_>>()
        };
        let usual = [ORANGE, PLATE_OFF, PLATE_OFF];
        let with = |last| [&usual[..], &[last]].concat();
        assert_eq!(ground("6,9", false), with(ORANGE));
        assert_eq!(ground("7,0", true), with(YELLOW));
        // The bar still warns after one frame without a load.
        assert_eq!(ground(NO_VALUE, true), with(PLATE_OFF));
    }

    #[test]
    fn warning_about_the_load_leaves_room_for_every_other_state() {
        let mut screen = longest();
        screen.status = Message {
            tone: Tone::Warning,
            text: "Nacisk osiągnął granicę: 10,2 z 9 kg".to_owned(),
        };
        let failed = "Tara odrzucona: płytka nie potwierdziła polecenia";
        let lost = "Polecenie nie dotarło do pomiaru, powtórz je";
        for displaced in [
            "Pomiar 12 trwa",
            "Brak potwierdzenia tary. Odciąż i ponów Tarę",
            "Pomiar przerwany: restart płytki albo uszkodzona linia. Odciąż i poczekaj na tarę",
        ] {
            let all = [displaced, lost, failed];
            for problems in [&all[..1], &all[..2], &all[..]] {
                for font in [windows_font(), None] {
                    for size in [SMALLEST_WINDOW, [1280.0, 720.0]] {
                        let places = Places::new(Rect::from_min_size(Pos2::ZERO, size.into()));
                        let shapes = draw_shapes(size, font.clone(), |ui, _| {
                            draw_status(ui, &places, &screen, problems);
                        });
                        assert!(has_ground(&shapes, YELLOW));
                        let mut count = 0;
                        for shape in &shapes {
                            if let Shape::Text(text) = shape {
                                let place = text.visual_bounding_rect();
                                let inside = places.status.expand(1.0).contains_rect(place);
                                let shown = text.galley.text();
                                assert!(inside && !text.galley.elided, "{size:?}: {shown}");
                                count += 1;
                            }
                        }
                        assert_eq!(count, 1 + problems.len());
                    }
                }
            }
        }
    }

    /// The letters that are really drawn.
    fn read(galley: &Galley) -> String {
        let glyphs = galley.rows.iter().flat_map(|row| &row.glyphs);
        glyphs.map(|glyph| glyph.chr).collect()
    }

    #[test]
    fn long_explanation_of_the_system_loses_only_its_end() {
        let system = "Proces nie może uzyskać dostępu do pliku, ponieważ jest on używany \
                      przez inny proces. (os error 32)";
        let mut screen = longest();
        let failed = format!("BŁĄD ZAPISU. W pliku dane do 1234,5 s ({system})");
        let without = format!("BEZ ZAPISU ({system})");
        let problem = format!("Nie połączono: {system}");
        for font in [windows_font(), None] {
            for size in [[1280.0, 720.0], SMALLEST_WINDOW] {
                for (storage, kept) in [
                    (&failed, "BŁĄD ZAPISU. W pliku dane do 1234,5 s"),
                    (&without, "BEZ ZAPISU (Proces nie może"),
                ] {
                    let places = Places::new(Rect::from_min_size(Pos2::ZERO, size.into()));
                    let left = places.footer.left() + 67.0 * places.unit;
                    let storage_place = places.footer.with_min_x(left);
                    screen.storage = Some(Message {
                        tone: Tone::Error,
                        text: storage.clone(),
                    });
                    let shapes = draw_shapes(size, font.clone(), |ui, _| {
                        draw_status(ui, &places, &screen, &[&problem]);
                        if let Some(storage) = &screen.storage {
                            draw_storage(ui, storage_place, places.unit, Some(storage), None);
                        }
                    });
                    let mut shown = Vec::new();
                    for shape in &shapes {
                        if let Shape::Text(text) = shape {
                            let place = text.visual_bounding_rect();
                            let parts = [places.status, storage_place];
                            let inside = parts.map(|part| part.expand(1.0).contains_rect(place));
                            assert!(inside.contains(&true), "{font:?} {size:?} {place:?}");
                            shown.push(read(&text.galley));
                        }
                    }
                    for kept in [kept, "Nie połączono: Proces nie może"] {
                        let found = shown.iter().any(|text| text.starts_with(kept));
                        assert!(found, "{font:?} {size:?}: {kept}, {shown:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn colors_tell_a_failure_from_a_correct_state() {
        let draw = |tone, text: &str, file: Option<&Path>| {
            let message = Message {
                tone,
                text: text.to_owned(),
            };
            draw_shapes([1280.0, 720.0], None, |ui, u| {
                let place = Rect::from_min_size(pos2(500.0, 600.0), vec2(600.0, 50.0));
                draw_storage(ui, place, u, Some(&message), file);
            })
        };
        let file = Path::new("C:/1.krt");
        for text in [
            "BŁĄD ZAPISU. W pliku dane do 3 s",
            "BEZ ZAPISU (brak miejsca)",
        ] {
            let shapes = draw(Tone::Error, text, Some(file));
            assert!(has_ground(&shapes, RED));
            assert_eq!(colors_of(&shapes, "B"), [Color32::WHITE]);
            assert_eq!(colors_of(&shapes, "Plik"), [Color32::WHITE]);
        }
        for (tone, color) in [
            (Tone::Plain, TEXT),
            (Tone::Good, GREEN_TEXT),
            (Tone::Warning, YELLOW),
        ] {
            let shapes = draw(tone, "Zapis", None);
            assert!(!has_ground(&shapes, RED));
            assert_eq!(colors_of(&shapes, "Zapis"), [color]);
        }
    }

    #[test]
    fn problem_is_seen_on_every_ground_of_the_state() {
        let states = [
            (Tone::Plain, false, TEXT, RED),
            (Tone::Good, true, GREEN, Color32::WHITE),
            (Tone::Warning, false, YELLOW, PANEL),
            (Tone::Error, false, RED, Color32::WHITE),
            // A measurement that lasts is not lost yet.
            (Tone::Error, true, YELLOW, PANEL),
        ];
        for (tone, can_stop, ground, problem) in states {
            let mut screen = longest();
            screen.status.tone = tone;
            screen.can_stop = can_stop;
            let shapes = draw_shapes([1280.0, 720.0], None, |ui, _| {
                draw_status(ui, &Places::new(ui.max_rect()), &screen, &["Nie wysłano"]);
            });
            assert!(has_ground(&shapes, ground), "{tone:?} {can_stop}");
            assert_eq!(colors_of(&shapes, "Nie"), [problem], "{tone:?} {can_stop}");
        }
    }
}
