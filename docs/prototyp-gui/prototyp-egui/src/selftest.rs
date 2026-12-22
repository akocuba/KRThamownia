//! `--proba`: drives the window with synthetic mouse and key events and prints what happened.
//! Positions are for the fixed 1600x900 window, where one layout unit is 16 points.

use crate::App;
use crate::chart::FULL_RPM;
use crate::snapshot::Phase;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use std::time::Instant;

const CHART: Pos2 = pos2(1010.0, 520.0);
const START: Pos2 = pos2(1326.0, 70.0);
const STOP: Pos2 = pos2(1496.0, 70.0);
const ENLARGE: Pos2 = pos2(1492.0, 222.0);
const TORQUE: Pos2 = pos2(1366.0, 172.0);
const LIST: Pos2 = pos2(700.0, 233.0);
const SECOND_OPTION: Pos2 = pos2(620.0, 312.0);
const SHOW_ALL: Pos2 = pos2(1366.0, 222.0);

#[derive(Default)]
pub struct SelfTest {
    frame: u32,
    range: (f64, f64),
    live_from: Option<Instant>,
    phases: Vec<Phase>,
    live_frames: u32,
    cpu: Vec<f32>,
}

impl SelfTest {
    pub fn next_events(&mut self) -> Vec<Event> {
        self.frame += 1;
        let press = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let moved = Event::PointerMoved;
        let wheel = Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, 5.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            };
        match self.frame {
            20 => vec![moved(CHART)],
            30 | 280 => vec![wheel],
            90 => vec![press(CHART, true)],
            92 => vec![moved(CHART + vec2(60.0, 0.0))],
            94 => vec![moved(CHART + vec2(120.0, 0.0))],
            96 => vec![press(CHART + vec2(120.0, 0.0), false)],
            110 => vec![moved(SHOW_ALL)],
            112 => vec![press(SHOW_ALL, true)],
            114 => vec![press(SHOW_ALL, false)],
            120 => vec![moved(TORQUE)],
            122 => vec![press(TORQUE, true)],
            124 => vec![press(TORQUE, false)],
            130 => vec![moved(ENLARGE)],
            132 => vec![press(ENLARGE, true)],
            134 => vec![press(ENLARGE, false)],
            140 => vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            142 => vec![moved(LIST)],
            143 => vec![press(LIST, true)],
            144 => vec![press(LIST, false)],
            200 => vec![moved(SECOND_OPTION)],
            205 => vec![press(SECOND_OPTION, true)],
            206 => vec![press(SECOND_OPTION, false)],
            222 => vec![moved(START)],
            224 => vec![press(START, true)],
            226 => vec![press(START, false)],
            240 => vec![moved(STOP)],
            242 => vec![press(STOP, true)],
            244 => vec![press(STOP, false)],
            275 => vec![moved(CHART)],
            312 | 316 => vec![press(CHART, true)],
            314 | 318 => vec![press(CHART, false)],
            250 => vec![moved(STOP)],
            252 => vec![press(STOP, true)],
            254 => vec![press(STOP, false)],
            260 => vec![moved(START)],
            262 => vec![press(START, true)],
            264 => vec![press(START, false)],
            _ => vec![],
        }
    }

    pub fn check(&mut self, app: &App, ctx: &egui::Context, cpu: Option<f32>) {
        let report = |what: &str, ok: bool| println!("{} {what}", if ok { "OK  " } else { "ZLE " });
        let (a, b) = app.chart.rpm;
        match self.frame {
            5 => report("na poczatku kursor nieaktywny", app.chart.cursor.is_none()),
            25 => report(&format!("kursor na wykresie: {:?}", app.chart.cursor), app.chart.cursor.is_some()),
            85 => {
                report(&format!("kolko przybliza: {a:.0}..{b:.0}"), b - a < FULL_RPM.1 - 1000.0);
                self.range = (a, b);
            }
            100 => {
                let kept = ((b - a) - (self.range.1 - self.range.0)).abs() < 1.0;
                report(&format!("przeciaganie w prawo cofa zakres: {a:.0}..{b:.0}"), a < self.range.0 && kept);
            }
            118 => report("Calosc przywraca pelny zakres", app.chart.rpm == FULL_RPM),
            128 => report("przycisk Moment ukrywa krzywa", !app.chart.torque),
            138 => report("Powieksz wlacza duzy wykres", app.enlarged),
            141 => report("Escape zmniejsza wykres", !app.enlarged),
            202 => ctx.request_screenshot(|pixels| {
                crate::save_png("../zrzuty/8-lista-porownania.png", &pixels);
            }),
            220 => report(
                &format!("lista zmienia porownanie: {}", app.reference.name()),
                app.reference == crate::Reference::Previous,
            ),
            236 => report("pierwszy Start uruchamia pomiar", app.snap.is_measuring()),
            248 => report("Stop konczy trwajacy pomiar", app.snap.phase == Phase::Finished),
            258 => report("nieaktywny Stop nic nie robi", app.snap.phase == Phase::Finished),
            310 => report("kolko przybliza w trakcie pomiaru", app.snap.is_measuring() && b - a < 13_000.0),
            325 => report("podwojne klikniecie przywraca zakres", app.chart.rpm == FULL_RPM),
            270 => {
                report("Start uruchamia pomiar", app.snap.is_measuring());
                self.live_from = Some(Instant::now());
            }
            _ => {}
        }
        if let Some(from) = self.live_from {
            self.live_frames += 1;
            self.cpu.extend(cpu);
            if self.phases.last() != Some(&app.snap.phase) {
                self.phases.push(app.snap.phase);
            }
            if app.snap.phase == Phase::Finished || from.elapsed().as_secs() > 20 {
                let expected = [Phase::Running, Phase::Stale, Phase::Running, Phase::Finished];
                report("na zywo: trwa, brak odczytu, trwa, zakonczony", self.phases == expected);
                self.cpu.sort_by(f32::total_cmp);
                let at = |q: f32| self.cpu[(self.cpu.len() as f32 * q) as usize] * 1000.0;
                let fps = self.live_frames as f64 / from.elapsed().as_secs_f64();
                println!("     {fps:.0} klatek/s, czas klatki: mediana {:.1} ms, 95% {:.1} ms", at(0.5), at(0.95));
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                self.live_from = None;
                return;
            }
        }
        // Real frames only while the run is live, so the measured rate is the app's own.
        if self.live_from.is_none() {
            ctx.request_repaint();
        }
    }
}
