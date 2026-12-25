//! The choice of the gear and of the chain, which together give the ratio.

use crate::paint::keep_list_width;
use crate::screen::rounded;
use crate::theme::{PLATE_OFF, RED_TEXT, narrow};
use eframe::egui::accesskit::Role;
use eframe::egui::{
    Align2, ComboBox, Id, Popup, PopupCloseBehavior, Rect, RichText, Stroke, TextEdit, Ui,
    WidgetInfo, vec2,
};
use hamownia_core::{Chain, Drivetrain, Gear};

const WRONG_TEETH: &str = "Zęby łańcucha: od 5 do 99";

pub struct GearChoice {
    gear: Option<Gear>,
    engine_teeth: String,
    pump_teeth: String,
    /// From the previous run. Nobody has changed or used it yet.
    is_remembered: bool,
    was_open: bool,
}

impl GearChoice {
    pub fn new(remembered: Option<(Gear, Chain)>) -> Self {
        let chain = remembered.map_or_else(Chain::default, |(_, chain)| chain);
        Self {
            gear: remembered.map(|(gear, _)| gear),
            engine_teeth: chain.engine().to_string(),
            pump_teeth: chain.pump().to_string(),
            is_remembered: remembered.is_some(),
            was_open: false,
        }
    }

    pub fn is_remembered(&self) -> bool {
        self.is_remembered
    }

    /// An accepted Start confirms the choice.
    pub fn confirm(&mut self) {
        self.is_remembered = false;
    }

    /// `None` without a gear or with wrong teeth.
    pub fn drivetrain(&self) -> Option<Drivetrain> {
        Some(Drivetrain::from_gear(self.gear?, self.chain()?))
    }

    /// Why no measurement can start.
    pub fn problem(&self) -> Option<&'static str> {
        if self.chain().is_none() {
            Some(WRONG_TEETH)
        } else if self.gear.is_none() {
            Some("Start wymaga biegu")
        } else {
            None
        }
    }

    fn chain(&self) -> Option<Chain> {
        let (engine, pump) = (parse(&self.engine_teeth)?, parse(&self.pump_teeth)?);
        Chain::new(engine, pump).ok()
    }

    fn describe(&self) -> String {
        match (self.drivetrain(), self.gear) {
            (Some(drivetrain), _) => describe(drivetrain),
            (None, Some(gear)) => format!("{}. bieg", gear.number()),
            (None, None) => "Wybierz bieg".to_owned(),
        }
    }

    /// Returns the place of the list and whether the operator has finished a
    /// change. `locked` is the gear of an active measurement.
    pub fn draw(&mut self, ui: &mut Ui, u: f32, locked: Option<&str>) -> (Rect, bool) {
        if locked.is_some() && self.was_open {
            Popup::close_all(ui.ctx());
        }
        let shown = locked.map_or_else(|| self.describe(), str::to_owned);
        let is_wrong = locked.is_none() && self.problem().is_some();
        let (place, is_open, finished) = ui
            .scope(|ui| {
                if is_wrong {
                    mark_wrong(ui, u);
                }
                ui.add_enabled_ui(locked.is_none(), |ui| {
                    let list = ComboBox::from_id_salt("gear")
                        .width(12.0 * u)
                        .truncate()
                        // The teeth are typed in the open list.
                        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                        .height(43.0 * u)
                        .selected_text(shown.clone())
                        .show_ui(ui, |ui| self.draw_list(ui, u));
                    list.response.widget_info(|| {
                        let mut info =
                            WidgetInfo::labeled(Role::ComboBox, locked.is_none(), "Bieg");
                        info.current_text_value = Some(shown.clone());
                        info
                    });
                    let is_open = list.inner.is_some();
                    (list.response.rect, is_open, list.inner == Some(true))
                })
                .inner
            })
            .inner;
        self.was_open = is_open;
        (place, finished && locked.is_none())
    }

    fn draw_list(&mut self, ui: &mut Ui, u: f32) -> bool {
        let mut finished = false;
        keep_list_width(ui);
        // The row of the teeth is wider than the names and would be cut.
        ui.set_min_width(20.0 * u);
        // Wrong teeth give no ratio, but a gear can still be chosen.
        let chain = self.chain();
        for number in 1..=6 {
            let Ok(gear) = Gear::new(number) else {
                continue;
            };
            let name = match chain {
                Some(chain) => format!(
                    "{number}. bieg, przełożenie {}",
                    rounded(gear.ratio(chain).value(), 3)
                ),
                None => format!("{number}. bieg"),
            };
            if ui.selectable_label(self.gear == Some(gear), name).clicked() {
                self.gear = Some(gear);
                self.is_remembered = false;
                finished = true;
                ui.close();
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            for (label, id, teeth) in [
                ("Zęby: silnik", "engine teeth", &mut self.engine_teeth),
                ("pompa", "pump teeth", &mut self.pump_teeth),
            ] {
                let label = ui.label(label);
                let is_wrong = parse(teeth).is_none_or(|teeth| Chain::new(teeth, teeth).is_err());
                let field = ui.scope(|ui| {
                    if is_wrong {
                        mark_wrong(ui, u);
                    }
                    let field = TextEdit::singleline(teeth)
                        .id(Id::unique(id))
                        .background_color(PLATE_OFF)
                        .align(Align2::LEFT_CENTER)
                        .min_size(vec2(0.0, 2.4 * u))
                        .desired_width(3.0 * u);
                    ui.add(field).labelled_by(label.id)
                });
                self.is_remembered &= !field.inner.changed();
                finished |= field.inner.lost_focus();
            }
        });
        if self.chain().is_none() {
            let text = "Podaj liczby całkowite od 5 do 99";
            ui.label(RichText::new(text).font(narrow(1.3 * u)).color(RED_TEXT));
        }
        finished
    }
}

fn parse(teeth: &str) -> Option<u8> {
    let teeth = teeth.trim();
    // A sign is not a part of a number of teeth.
    let is_plain = teeth.chars().all(|c| c.is_ascii_digit());
    is_plain.then(|| teeth.parse().ok()).flatten()
}

/// The border of a field that prevents the Start.
pub fn mark_wrong(ui: &mut Ui, u: f32) {
    let border = Stroke::new(0.15 * u, RED_TEXT);
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.bg_stroke = border;
    widgets.hovered.bg_stroke = border;
    ui.visuals_mut().selection.stroke = border;
}

/// With the chain, e.g. "6. bieg, 14/52".
pub fn describe(drivetrain: Drivetrain) -> String {
    match drivetrain.selection() {
        Some((gear, chain)) => {
            let gear = gear.number();
            format!("{gear}. bieg, {}/{}", chain.engine(), chain.pump())
        }
        None => describe_briefly(drivetrain),
    }
}

/// Without the chain, for the place next to the numbers.
pub fn describe_briefly(drivetrain: Drivetrain) -> String {
    match drivetrain.selection() {
        Some((gear, _)) => format!("{}. bieg", gear.number()),
        None => format!("przełożenie {}", rounded(drivetrain.ratio().value(), 3)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(engine: &str, pump: &str) -> GearChoice {
        GearChoice {
            engine_teeth: engine.to_owned(),
            pump_teeth: pump.to_owned(),
            ..GearChoice::new(Some((Gear::new(6).unwrap(), Chain::default())))
        }
    }

    #[test]
    fn first_run_has_the_usual_chain_but_no_gear() {
        let choice = GearChoice::new(None);
        assert_eq!(choice.chain(), Some(Chain::default()));
        assert_eq!((choice.drivetrain(), choice.is_remembered), (None, false));
        assert_eq!(choice.describe(), "Wybierz bieg");
        assert_eq!(choice.problem(), Some("Start wymaga biegu"));
    }

    #[test]
    fn teeth_from_5_to_99_are_accepted() {
        for teeth in ["5", "99", " 14 "] {
            assert!(choice(teeth, "52").drivetrain().is_some(), "{teeth}");
            assert!(choice("14", teeth).drivetrain().is_some(), "{teeth}");
        }
        assert_eq!(choice("5", "99").describe(), "6. bieg, 5/99");
        for teeth in [
            "4", "100", "14,5", "14.5", "", " ", "+14", "-14", "x", "300",
        ] {
            for wrong in [choice(teeth, "52"), choice("14", teeth)] {
                assert_eq!(wrong.drivetrain(), None, "{teeth}");
                assert_eq!(wrong.problem(), Some(WRONG_TEETH), "{teeth}");
                assert_eq!(wrong.describe(), "6. bieg", "{teeth}");
            }
        }
    }
}
