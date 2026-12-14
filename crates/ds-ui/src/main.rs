#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use ds_bridge::{start_bridge, BridgeConfig, BridgeHandle};
use ds_proto::{trigger::TriggerEffect, OutputState};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2};
use std::sync::Arc;
use std::time::Duration;

const PS_BLUE: Color32 = Color32::from_rgb(0, 112, 209);
const BG_CARD: Color32 = Color32::from_rgb(26, 29, 36);
const BG_DARK: Color32 = Color32::from_rgb(17, 19, 24);
const GREEN_OK: Color32 = Color32::from_rgb(56, 201, 118);
const AMBER_WARN: Color32 = Color32::from_rgb(245, 173, 52);

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrigMode {
    Off,
    Rigid,
    Pulse,
}

impl TrigMode {
    fn label(self) -> &'static str {
        match self {
            TrigMode::Off => "Выкл",
            TrigMode::Rigid => "Жёсткий (Rigid)",
            TrigMode::Pulse => "Пульсация (Pulse)",
        }
    }
}

#[derive(Clone, Copy)]
struct TrigCfg {
    mode: TrigMode,
    start: u8,
    force: u8,
    freq: u8,
}

impl Default for TrigCfg {
    fn default() -> Self {
        Self {
            mode: TrigMode::Off,
            start: 2,
            force: 200,
            freq: 20,
        }
    }
}

impl TrigCfg {
    fn to_effect(self) -> TriggerEffect {
        match self.mode {
            TrigMode::Off => TriggerEffect::Off,
            TrigMode::Rigid => TriggerEffect::Rigid {
                start: self.start,
                force: self.force,
            },
            TrigMode::Pulse => TriggerEffect::Pulse {
                start: self.start,
                force: self.force,
                freq: self.freq,
            },
        }
    }
}

struct DsApp {
    bridge: Arc<BridgeHandle>,
    gain: f32,
    restore_audio: bool,
    rgb: [u8; 3],
    player_leds: u8,
    left_trig: TrigCfg,
    right_trig: TrigCfg,
    notice: Option<String>,
}

impl DsApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG_DARK;
        visuals.window_fill = BG_CARD;
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(38, 42, 52);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(50, 56, 70);
        visuals.selection.bg_fill = PS_BLUE;
        cc.egui_ctx.set_visuals(visuals);

        let bridge = start_bridge(BridgeConfig {
            listen_addr: "127.0.0.1:3240".into(),
            gain: 2.0,
            auto_attach: true,
            restore_audio: true,
        });

        Self {
            bridge,
            gain: 2.0,
            restore_audio: true,
            rgb: [0, 64, 255],
            player_leds: 0x04, // центральный LED
            left_trig: TrigCfg::default(),
            right_trig: TrigCfg::default(),
            notice: None,
        }
    }

    fn apply_output(&self) {
        let st = OutputState {
            lightbar: Some((self.rgb[0], self.rgb[1], self.rgb[2])),
            player_leds: Some(self.player_leds),
            left_trigger: Some(self.left_trig.to_effect()),
            right_trigger: Some(self.right_trig.to_effect()),
            ..Default::default()
        };
        self.bridge.send_output(&st);
    }
}

impl Drop for DsApp {
    fn drop(&mut self) {
        self.bridge.stop();
    }
}

impl eframe::App for DsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(16));
        let snap = self.bridge.snapshot();

        egui::TopBottomPanel::top("top_bar")
            .frame(egui::Frame::none().fill(BG_CARD).inner_margin(12.0))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.heading(RichText::new("DualSense BT Bridge").color(Color32::WHITE).strong());
                    ui.separator();

                    let (bt_col, bt_txt) = if snap.bt_connected {
                        (GREEN_OK, "BT: Подключён")
                    } else {
                        (AMBER_WARN, "BT: Ожидание (нажмите PS)")
                    };
                    ui.colored_label(bt_col, RichText::new(bt_txt).strong());

                    ui.separator();
                    let (usb_col, usb_txt) = if snap.usb_attached {
                        (GREEN_OK, "USB: Виртуальный DualSense активен")
                    } else {
                        (AMBER_WARN, "USB: Отключён")
                    };
                    ui.colored_label(usb_col, RichText::new(usb_txt).strong());

                    if snap.bt_connected {
                        ui.separator();
                        let chg = if snap.input.battery_charging { " ⚡" } else { "" };
                        ui.label(format!("Батарея: {}%{chg}", snap.input.battery_percent));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if snap.usb_attached {
                            if ui.button("Отключить USB").clicked() {
                                let _ = self.bridge.detach_usb();
                            }
                        } else if ui.button("Подключить USB").clicked() {
                            if let Err(e) = self.bridge.attach_usb() {
                                self.notice = Some(format!("USB attach: {e}"));
                            }
                        }
                        if ui.button("Вернуть звук Windows").clicked() {
                            match self.bridge.restore_default_audio() {
                                Ok(msg) => self.notice = Some(msg),
                                Err(e) => self.notice = Some(format!("Звук: {e}")),
                            }
                        }
                    });
                });

                if let Some(err) = &snap.last_error {
                    ui.colored_label(AMBER_WARN, format!("Предупреждение: {err}"));
                }
                if let Some(note) = &self.notice {
                    ui.colored_label(Color32::LIGHT_BLUE, note);
                }
            });

        egui::TopBottomPanel::bottom("bottom_bar")
            .frame(egui::Frame::none().fill(BG_CARD).inner_margin(10.0))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Статус: {} | Пакеты вход: {} | Haptics 0x32: {}",
                            snap.status_text, snap.input_packets, snap.haptic_packets
                        ))
                        .small(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Открыть HidHide (скрыть BT-пад)").clicked() {
                            let _ = std::process::Command::new("powershell")
                                .args([
                                    "-NoProfile",
                                    "-Command",
                                    "Start-Process 'C:\\Program Files\\Nefarius Software Solutions\\HidHide\\x64\\HidHideClient.exe' -Verb RunAs",
                                ])
                                .spawn();
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG_DARK).inner_margin(14.0))
            .show(ctx, |ui| {
                ui.columns(2, |cols| {
                    // === Левая колонка: живая визуализация контроллера ===
                    egui::ScrollArea::vertical().id_salt("left_col").show(&mut cols[0], |ui| {
                        card(ui, "Контроллер в реальном времени", |ui| {
                            ui.horizontal(|ui| {
                                draw_stick(ui, "Левый стик (L)", snap.input.lx, snap.input.ly, snap.input.l3());
                                ui.add_space(16.0);
                                draw_stick(ui, "Правый стик (R)", snap.input.rx, snap.input.ry, snap.input.r3());
                            });
                            ui.add_space(10.0);

                            // Курки L2 / R2
                            ui.horizontal(|ui| {
                                ui.label("L2:");
                                ui.add(
                                    egui::ProgressBar::new(snap.input.l2 as f32 / 255.0)
                                        .desired_width(140.0)
                                        .text(format!("{}", snap.input.l2)),
                                );
                                ui.add_space(12.0);
                                ui.label("R2:");
                                ui.add(
                                    egui::ProgressBar::new(snap.input.r2 as f32 / 255.0)
                                        .desired_width(140.0)
                                        .text(format!("{}", snap.input.r2)),
                                );
                            });
                            ui.add_space(10.0);

                            // Кнопки
                            let i = &snap.input;
                            let dpad_txt = match i.dpad() {
                                0 => "↑",
                                1 => "↗",
                                2 => "→",
                                3 => "↘",
                                4 => "↓",
                                5 => "↙",
                                6 => "←",
                                7 => "↖",
                                _ => "•",
                            };
                            ui.horizontal_wrapped(|ui| {
                                btn_pill(ui, &format!("D-Pad {dpad_txt}"), i.dpad() <= 7);
                                btn_pill(ui, "✕", i.cross());
                                btn_pill(ui, "○", i.circle());
                                btn_pill(ui, "□", i.square());
                                btn_pill(ui, "△", i.triangle());
                                btn_pill(ui, "L1", i.l1());
                                btn_pill(ui, "R1", i.r1());
                                btn_pill(ui, "Create", i.create());
                                btn_pill(ui, "Options", i.options());
                                btn_pill(ui, "PS", i.ps());
                                btn_pill(ui, "Touch", i.touchpad());
                                btn_pill(ui, "Mute", i.mute());
                            });
                            ui.add_space(10.0);

                            // Тачпад
                            draw_touchpad(ui, &i.touch);
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(format!(
                                    "Гироскоп: [{}, {}, {}]   Акселерометр: [{}, {}, {}]",
                                    i.gyro[0], i.gyro[1], i.gyro[2], i.accel[0], i.accel[1], i.accel[2]
                                ))
                                .small()
                                .color(Color32::GRAY),
                            );
                        });
                    });

                    // === Правая колонка: Haptics, Лайтбар, Адаптивные курки ===
                    egui::ScrollArea::vertical().id_salt("right_col").show(&mut cols[1], |ui| {
                        card(ui, "HD-Haptics (тактильная отдача)", |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Левый (L): ");
                                ui.add(egui::ProgressBar::new(snap.level_l).desired_width(120.0));
                                ui.add_space(12.0);
                                ui.label("Правый (R): ");
                                ui.add(egui::ProgressBar::new(snap.level_r).desired_width(120.0));
                            });
                            ui.add_space(6.0);
                            if ui
                                .add(egui::Slider::new(&mut self.gain, 0.2..=4.0).text("Усиление Haptics"))
                                .changed()
                            {
                                self.bridge.set_gain(self.gain);
                            }
                            if ui
                                .checkbox(&mut self.restore_audio, "Не переключать звук Windows на геймпад при подключении")
                                .changed()
                            {
                                self.bridge.set_restore_audio(self.restore_audio);
                            }
                            ui.add_space(4.0);
                            if ui.button("Тест HD-вибрации (60 Гц, 2 сек)").clicked() {
                                self.bridge.trigger_test_haptics(60.0, 120.0, 2.0);
                            }
                        });

                        ui.add_space(10.0);

                        card(ui, "Лайтбар и индикатор игроков", |ui| {
                            let mut changed = false;
                            ui.horizontal(|ui| {
                                ui.label("Цвет:");
                                if ui.color_edit_button_srgb(&mut self.rgb).changed() {
                                    changed = true;
                                }
                                for (name, c) in [
                                    ("PS5", [0, 64, 255]),
                                    ("Красный", [255, 0, 0]),
                                    ("Зелёный", [0, 220, 60]),
                                    ("Фиолет.", [160, 0, 255]),
                                    ("Выкл", [0, 0, 0]),
                                ] {
                                    if ui.button(name).clicked() {
                                        self.rgb = c;
                                        changed = true;
                                    }
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("LED игроков:");
                                for bit in 0..5u8 {
                                    let mask = 1 << bit;
                                    let mut on = (self.player_leds & mask) != 0;
                                    if ui.checkbox(&mut on, format!("{}", bit + 1)).changed() {
                                        if on {
                                            self.player_leds |= mask;
                                        } else {
                                            self.player_leds &= !mask;
                                        }
                                        changed = true;
                                    }
                                }
                            });
                            if changed || ui.button("Применить свет").clicked() {
                                self.apply_output();
                            }
                        });

                        ui.add_space(10.0);

                        card(ui, "Адаптивные курки (ручной тест)", |ui| {
                            let mut changed = false;
                            changed |= trigger_controls(ui, "Левый (L2)", &mut self.left_trig);
                            ui.separator();
                            changed |= trigger_controls(ui, "Правый (R2)", &mut self.right_trig);
                            ui.add_space(4.0);
                            if changed || ui.button("Применить курки").clicked() {
                                self.apply_output();
                            }
                        });
                    });
                });
            });
    }
}

fn card(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none()
        .fill(BG_CARD)
        .rounding(Rounding::same(8.0))
        .inner_margin(12.0)
        .stroke(Stroke::new(1.0, Color32::from_rgb(45, 50, 62)))
        .show(ui, |ui| {
            ui.label(RichText::new(title).size(15.0).strong().color(Color32::WHITE));
            ui.add_space(6.0);
            body(ui);
        });
}

fn btn_pill(ui: &mut egui::Ui, text: &str, pressed: bool) {
    let bg = if pressed { PS_BLUE } else { Color32::from_rgb(38, 42, 52) };
    let fg = if pressed { Color32::WHITE } else { Color32::LIGHT_GRAY };
    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(5.0))
        .inner_margin(egui::Margin::symmetric(8.0, 4.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(fg).strong());
        });
}

fn draw_stick(ui: &mut egui::Ui, label: &str, x: u8, y: u8, clicked: bool) {
    ui.vertical(|ui| {
        ui.label(format!("{label}: {x}, {y}"));
        let size = 96.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        let p = ui.painter_at(rect);
        let c = rect.center();
        let r = size * 0.45;
        p.circle(c, r, BG_DARK, Stroke::new(1.5, if clicked { PS_BLUE } else { Color32::GRAY }));
        p.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], Stroke::new(1.0, Color32::from_rgb(50, 55, 65)));
        p.line_segment([Pos2::new(c.x, c.y - r), Pos2::new(c.x, c.y + r)], Stroke::new(1.0, Color32::from_rgb(50, 55, 65)));
        let nx = (x as f32 - 128.0) / 128.0;
        let ny = (y as f32 - 128.0) / 128.0;
        let dot = Pos2::new(c.x + nx * r * 0.88, c.y + ny * r * 0.88);
        p.circle_filled(dot, 7.0, if clicked { GREEN_OK } else { PS_BLUE });
    });
}

fn draw_touchpad(ui: &mut egui::Ui, touch: &[ds_proto::input::TouchPoint; 2]) {
    ui.label("Тачпад (1920×1080):");
    let (rect, _) = ui.allocate_exact_size(Vec2::new(260.0, 120.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect(
        rect,
        Rounding::same(6.0),
        BG_DARK,
        Stroke::new(1.0, Color32::from_rgb(60, 66, 80)),
    );
    for (idx, t) in touch.iter().enumerate() {
        if t.active {
            let px = rect.left() + (t.x as f32 / 1920.0) * rect.width();
            let py = rect.top() + (t.y as f32 / 1080.0) * rect.height();
            let col = if idx == 0 { PS_BLUE } else { GREEN_OK };
            p.circle_filled(Pos2::new(px, py), 7.0, col);
        }
    }
    let _ = Rect::NOTHING;
}

fn trigger_controls(ui: &mut egui::Ui, label: &str, cfg: &mut TrigCfg) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).strong());
        for m in [TrigMode::Off, TrigMode::Rigid, TrigMode::Pulse] {
            if ui.selectable_value(&mut cfg.mode, m, m.label()).changed() {
                changed = true;
            }
        }
    });
    if cfg.mode != TrigMode::Off {
        changed |= ui.add(egui::Slider::new(&mut cfg.start, 0..=9).text("Начало")).changed();
        changed |= ui.add(egui::Slider::new(&mut cfg.force, 0..=255).text("Сила")).changed();
        if cfg.mode == TrigMode::Pulse {
            changed |= ui.add(egui::Slider::new(&mut cfg.freq, 1..=60).text("Частота")).changed();
        }
    }
    changed
}

fn main() -> eframe::Result<()> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 680.0])
            .with_min_inner_size([780.0, 520.0])
            .with_title("DualSense BT Bridge"),
        ..Default::default()
    };
    eframe::run_native(
        "DualSense BT Bridge",
        opts,
        Box::new(|cc| Ok(Box::new(DsApp::new(cc)))),
    )
}
