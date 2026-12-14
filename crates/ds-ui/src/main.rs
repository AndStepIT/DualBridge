#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use ds_bridge::{start_bridge, BridgeConfig, BridgeHandle, BridgeSnapshot};
use ds_proto::{trigger::TriggerEffect, OutputState};
use eframe::egui::{self, Color32, FontId, Pos2, RichText, Rounding, Sense, Stroke, Vec2};
use std::sync::Arc;
use std::time::Duration;

const PS_BLUE: Color32 = Color32::from_rgb(0, 118, 224);
const PS_BLUE_SOFT: Color32 = Color32::from_rgb(20, 62, 110);
const BG_APP: Color32 = Color32::from_rgb(13, 15, 20);
const BG_SIDEBAR: Color32 = Color32::from_rgb(18, 21, 28);
const BG_CARD: Color32 = Color32::from_rgb(24, 28, 37);
const BG_INSET: Color32 = Color32::from_rgb(16, 19, 25);
const BORDER: Color32 = Color32::from_rgb(42, 48, 62);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 158, 178);
const GREEN_OK: Color32 = Color32::from_rgb(56, 201, 118);
const AMBER_WARN: Color32 = Color32::from_rgb(245, 173, 52);
const RED_ERR: Color32 = Color32::from_rgb(235, 87, 87);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Controller,
    Haptics,
    LightsTriggers,
    Settings,
}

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
    tab: Tab,
    gain: f32,
    test_freq: f32,
    restore_audio: bool,
    auto_attach: bool,
    rgb: [u8; 3],
    player_leds: u8,
    left_trig: TrigCfg,
    right_trig: TrigCfg,
    notice: Option<(Color32, String)>,
}

impl DsApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(10.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BG_APP;
        style.visuals.window_fill = BG_CARD;
        style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(34, 39, 50);
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        style.visuals.widgets.inactive.rounding = Rounding::same(6.0);
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(46, 53, 68);
        style.visuals.widgets.hovered.rounding = Rounding::same(6.0);
        style.visuals.widgets.active.bg_fill = PS_BLUE;
        style.visuals.widgets.active.rounding = Rounding::same(6.0);
        style.visuals.selection.bg_fill = PS_BLUE;
        cc.egui_ctx.set_style(style);

        let bridge = start_bridge(BridgeConfig {
            listen_addr: "127.0.0.1:3240".into(),
            gain: 2.0,
            auto_attach: true,
            restore_audio: true,
        });

        Self {
            bridge,
            tab: Tab::Controller,
            gain: 2.0,
            test_freq: 60.0,
            restore_audio: true,
            auto_attach: true,
            rgb: [0, 64, 255],
            player_leds: 0x04,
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

    fn set_notice(&mut self, col: Color32, msg: impl Into<String>) {
        self.notice = Some((col, msg.into()));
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

        // === Боковая панель навигации (адаптивная: сворачивается при узком окне) ===
        let wide = ctx.screen_rect().width() >= 720.0;
        if wide {
            egui::SidePanel::left("sidebar")
                .exact_width(210.0)
                .resizable(false)
                .frame(egui::Frame::none().fill(BG_SIDEBAR).inner_margin(14.0).stroke(Stroke::new(1.0, BORDER)))
                .show(ctx, |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("DualSense").size(20.0).strong().color(Color32::WHITE));
                        ui.label(RichText::new("BT → Virtual USB Bridge").size(11.5).color(PS_BLUE));
                        ui.add_space(16.0);

                        nav_btn(ui, &mut self.tab, Tab::Controller, "Контроллер");
                        nav_btn(ui, &mut self.tab, Tab::Haptics, "Haptics и Звук");
                        nav_btn(ui, &mut self.tab, Tab::LightsTriggers, "Свет и Курки");
                        nav_btn(ui, &mut self.tab, Tab::Settings, "Настройки");

                        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                            ui.label(RichText::new("v0.1 • Rust").small().color(TEXT_MUTED));
                            ui.add_space(6.0);
                            egui::Frame::none()
                                .fill(BG_INSET)
                                .rounding(Rounding::same(8.0))
                                .inner_margin(10.0)
                                .stroke(Stroke::new(1.0, BORDER))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    status_dot(ui, snap.bt_connected, "Bluetooth", if snap.bt_connected { "Активен" } else { "Поиск..." });
                                    status_dot(ui, snap.usb_attached, "Виртуальный USB", if snap.usb_attached { "Подключён" } else { "Отключён" });
                                    if snap.bt_connected {
                                        let chg = if snap.input.battery_charging { " (зарядка)" } else { "" };
                                        let bcol = if snap.input.battery_percent <= 15 { RED_ERR } else { TEXT_MUTED };
                                        ui.label(RichText::new(format!("Батарея: {}%{chg}", snap.input.battery_percent)).small().color(bcol));
                                    }
                                });
                        });
                    });
                });
        }

        // === Верхняя панель (быстрые действия + навигация в узком окне) ===
        egui::TopBottomPanel::top("topbar")
            .frame(egui::Frame::none().fill(BG_SIDEBAR).inner_margin(egui::Margin::symmetric(16.0, 10.0)).stroke(Stroke::new(1.0, BORDER)))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if !wide {
                        for (t, name) in [
                            (Tab::Controller, "Контроллер"),
                            (Tab::Haptics, "Haptics"),
                            (Tab::LightsTriggers, "Свет/Курки"),
                            (Tab::Settings, "Настройки"),
                        ] {
                            ui.selectable_value(&mut self.tab, t, name);
                        }
                        ui.separator();
                    } else {
                        let title = match self.tab {
                            Tab::Controller => "Монитор контроллера",
                            Tab::Haptics => "HD-Haptics и аудио",
                            Tab::LightsTriggers => "Подсветка и адаптивные курки",
                            Tab::Settings => "Настройки, драйверы и HidHide",
                        };
                        ui.label(RichText::new(title).size(16.0).strong().color(Color32::WHITE));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if snap.usb_attached {
                            if ui.button("Отключить USB").clicked() {
                                let _ = self.bridge.detach_usb();
                            }
                        } else if accent_button(ui, "Подключить USB").clicked() {
                            if let Err(e) = self.bridge.attach_usb() {
                                self.set_notice(RED_ERR, format!("Ошибка USB attach: {e}"));
                            }
                        }
                        if ui.button("Вернуть звук Windows").clicked() {
                            match self.bridge.restore_default_audio() {
                                Ok(msg) => self.set_notice(GREEN_OK, msg),
                                Err(e) => self.set_notice(AMBER_WARN, format!("Звук: {e}")),
                            }
                        }
                    });
                });

                let mut clear_notice = false;
                if let Some((col, msg)) = &self.notice {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.colored_label(*col, msg);
                        if ui.small_button("✕").clicked() {
                            clear_notice = true;
                        }
                    });
                }
                if clear_notice {
                    self.notice = None;
                }
                if let Some(err) = &snap.last_error {
                    ui.colored_label(AMBER_WARN, format!("Внимание: {err}"));
                }
            });

        // === Основное содержимое ===
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG_APP).inner_margin(16.0))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                    Tab::Controller => self.ui_controller(ui, &snap),
                    Tab::Haptics => self.ui_haptics(ui, &snap),
                    Tab::LightsTriggers => self.ui_lights_triggers(ui),
                    Tab::Settings => self.ui_settings(ui, &snap),
                });
            });
    }
}

impl DsApp {
    fn ui_controller(&self, ui: &mut egui::Ui, snap: &BridgeSnapshot) {
        let w = ui.available_width();
        let two_cols = w >= 720.0;

        // Верхняя сводка (4 карточки в ряд или 2x2)
        let kpi_cols = if w >= 680.0 { 4 } else { 2 };
        egui::Grid::new("kpi_grid")
            .num_columns(kpi_cols)
            .spacing([10.0, 10.0])
            .show(ui, |ui| {
                let col_w = ((w - 10.0 * (kpi_cols as f32 - 1.0)) / kpi_cols as f32).max(140.0);
                kpi_card(
                    ui,
                    col_w,
                    "Bluetooth",
                    if snap.bt_connected { "Подключён" } else { "Не найден" },
                    if snap.bt_connected { GREEN_OK } else { AMBER_WARN },
                );
                kpi_card(
                    ui,
                    col_w,
                    "Виртуальный USB",
                    if snap.usb_attached { "Активен (054C:0CE6)" } else { "Отключён" },
                    if snap.usb_attached { GREEN_OK } else { TEXT_MUTED },
                );
                let bat_txt = if snap.bt_connected {
                    format!(
                        "{}%{}",
                        snap.input.battery_percent,
                        if snap.input.battery_charging { " ⚡" } else { "" }
                    )
                } else {
                    "—".into()
                };
                kpi_card(
                    ui,
                    col_w,
                    "Заряд батареи",
                    &bat_txt,
                    if snap.input.battery_percent <= 15 && snap.bt_connected { RED_ERR } else { Color32::WHITE },
                );
                kpi_card(
                    ui,
                    col_w,
                    "Пакетов (вход / 0x32)",
                    &format!("{} / {}", snap.input_packets, snap.haptic_packets),
                    PS_BLUE,
                );
                if kpi_cols == 2 {
                    ui.end_row();
                }
            });

        ui.add_space(12.0);

        if two_cols {
            ui.columns(2, |cols| {
                self.card_sticks_triggers(&mut cols[0], snap);
                cols[0].add_space(12.0);
                self.card_buttons(&mut cols[0], snap);

                self.card_touchpad(&mut cols[1], snap);
                cols[1].add_space(12.0);
                self.card_sensors(&mut cols[1], snap);
            });
        } else {
            self.card_sticks_triggers(ui, snap);
            ui.add_space(12.0);
            self.card_buttons(ui, snap);
            ui.add_space(12.0);
            self.card_touchpad(ui, snap);
            ui.add_space(12.0);
            self.card_sensors(ui, snap);
        }
    }

    fn card_sticks_triggers(&self, ui: &mut egui::Ui, snap: &BridgeSnapshot) {
        card(ui, "Стики и аналоговые курки", |ui| {
            // Фиксированные колонки: позиция кружков никогда не смещается от ширины цифр!
            egui::Grid::new("sticks_fixed_grid")
                .num_columns(2)
                .min_col_width(156.0)
                .max_col_width(176.0)
                .spacing([16.0, 8.0])
                .show(ui, |ui| {
                    draw_stick_fixed(ui, "Левый (L)", snap.input.lx, snap.input.ly, snap.input.l3());
                    draw_stick_fixed(ui, "Правый (R)", snap.input.rx, snap.input.ry, snap.input.r3());
                    ui.end_row();

                    draw_trigger_bar(ui, "Курок L2", snap.input.l2);
                    draw_trigger_bar(ui, "Курок R2", snap.input.r2);
                    ui.end_row();
                });
        });
    }

    fn card_buttons(&self, ui: &mut egui::Ui, snap: &BridgeSnapshot) {
        let i = &snap.input;
        card(ui, "Кнопки", |ui| {
            ui.horizontal(|ui| {
                // Векторные символы PlayStation (никогда не превращаются в квадратики!)
                ps_symbol_btn(ui, PsSymbol::Cross, i.cross());
                ps_symbol_btn(ui, PsSymbol::Circle, i.circle());
                ps_symbol_btn(ui, PsSymbol::Square, i.square());
                ps_symbol_btn(ui, PsSymbol::Triangle, i.triangle());
                ui.add_space(8.0);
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
                fixed_pill(ui, &format!("D-Pad {dpad_txt}"), 76.0, i.dpad() <= 7);
            });
            ui.add_space(8.0);
            egui::Grid::new("btns_grid")
                .num_columns(4)
                .spacing([8.0, 8.0])
                .show(ui, |ui| {
                    fixed_pill(ui, "L1", 68.0, i.l1());
                    fixed_pill(ui, "R1", 68.0, i.r1());
                    fixed_pill(ui, "L3", 68.0, i.l3());
                    fixed_pill(ui, "R3", 68.0, i.r3());
                    ui.end_row();
                    fixed_pill(ui, "Create", 68.0, i.create());
                    fixed_pill(ui, "Options", 68.0, i.options());
                    fixed_pill(ui, "PS", 68.0, i.ps());
                    fixed_pill(ui, "Touch", 68.0, i.touchpad());
                    ui.end_row();
                    fixed_pill(ui, "Mute", 68.0, i.mute());
                });
        });
    }

    fn card_touchpad(&self, ui: &mut egui::Ui, snap: &BridgeSnapshot) {
        card(ui, "Тачпад (1920 × 1080)", |ui| {
            let w = ui.available_width().clamp(200.0, 340.0);
            let h = w * (1080.0 / 1920.0) * 0.85;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
            let p = ui.painter_at(rect);
            p.rect(rect, Rounding::same(8.0), BG_INSET, Stroke::new(1.0, BORDER));
            for (idx, t) in snap.input.touch.iter().enumerate() {
                if t.active {
                    let px = rect.left() + (t.x as f32 / 1920.0) * rect.width();
                    let py = rect.top() + (t.y as f32 / 1080.0) * rect.height();
                    let col = if idx == 0 { PS_BLUE } else { GREEN_OK };
                    p.circle_filled(Pos2::new(px, py), 8.0, col);
                }
            }
            ui.add_space(6.0);
            let t0 = snap.input.touch[0];
            let t1 = snap.input.touch[1];
            ui.label(
                RichText::new(format!(
                    "Палец 1: {}   |   Палец 2: {}",
                    if t0.active { format!("{:4}, {:4}", t0.x, t0.y) } else { "не активен".into() },
                    if t1.active { format!("{:4}, {:4}", t1.x, t1.y) } else { "не активен".into() },
                ))
                .monospace()
                .small()
                .color(TEXT_MUTED),
            );
        });
    }

    fn card_sensors(&self, ui: &mut egui::Ui, snap: &BridgeSnapshot) {
        let i = &snap.input;
        card(ui, "Гироскоп и акселерометр", |ui| {
            egui::Grid::new("sensors_grid")
                .num_columns(4)
                .spacing([14.0, 6.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Датчик").small().color(TEXT_MUTED));
                    ui.label(RichText::new("X").small().color(TEXT_MUTED));
                    ui.label(RichText::new("Y").small().color(TEXT_MUTED));
                    ui.label(RichText::new("Z").small().color(TEXT_MUTED));
                    ui.end_row();

                    ui.label("Гироскоп");
                    for v in i.gyro {
                        ui.label(RichText::new(format!("{v:6}")).monospace());
                    }
                    ui.end_row();

                    ui.label("Акселерометр");
                    for v in i.accel {
                        ui.label(RichText::new(format!("{v:6}")).monospace());
                    }
                    ui.end_row();
                });
        });
    }

    fn ui_haptics(&mut self, ui: &mut egui::Ui, snap: &BridgeSnapshot) {
        card(ui, "Уровень HD-Haptics в реальном времени", |ui| {
            ui.label(RichText::new("Показывает поток тактильной отдачи (каналы 3–4 USB → BT отчёт 0x32).").small().color(TEXT_MUTED));
            ui.add_space(8.0);
            egui::Grid::new("haptic_bars")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Левый актуатор (L):");
                    ui.add(
                        egui::ProgressBar::new(snap.level_l)
                            .desired_width(280.0)
                            .text(format!("{:3}%", (snap.level_l * 100.0) as u8)),
                    );
                    ui.end_row();

                    ui.label("Правый актуатор (R):");
                    ui.add(
                        egui::ProgressBar::new(snap.level_r)
                            .desired_width(280.0)
                            .text(format!("{:3}%", (snap.level_r * 100.0) as u8)),
                    );
                    ui.end_row();
                });

            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add(egui::Slider::new(&mut self.gain, 0.2..=4.0).text("Усиление")).changed() {
                    self.bridge.set_gain(self.gain);
                }
                for (name, val) in [("1.0x", 1.0), ("2.0x", 2.0), ("3.0x", 3.0)] {
                    if ui.button(name).clicked() {
                        self.gain = val;
                        self.bridge.set_gain(val);
                    }
                }
            });
        });

        ui.add_space(12.0);

        card(ui, "Тест тактильной отдачи и звук Windows", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::Slider::new(&mut self.test_freq, 30.0..=160.0).text("Частота (Гц)"));
                if accent_button(ui, "Тест вибрации (2 сек)").clicked() {
                    self.bridge.trigger_test_haptics(self.test_freq, 120.0, 2.0);
                }
            });
            ui.separator();
            if ui
                .checkbox(&mut self.restore_audio, "Автоматически возвращать звук Windows на наушники/колонки после подключения")
                .changed()
            {
                self.bridge.set_restore_audio(self.restore_audio);
            }
            ui.label(
                RichText::new("Игры с поддержкой DualSense сами находят устройство «DualSense Wireless Controller» по имени, даже если основным звуком Windows выбраны наушники.")
                    .small()
                    .color(TEXT_MUTED),
            );
            ui.add_space(4.0);
            if ui.button("Вернуть звук Windows сейчас").clicked() {
                match self.bridge.restore_default_audio() {
                    Ok(msg) => self.set_notice(GREEN_OK, msg),
                    Err(e) => self.set_notice(AMBER_WARN, format!("Звук: {e}")),
                }
            }
        });
    }

    fn ui_lights_triggers(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        card(ui, "Лайтбар и индикатор игроков", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Цвет:");
                if ui.color_edit_button_srgb(&mut self.rgb).changed() {
                    changed = true;
                }
                for (name, c) in [
                    ("Синий PS5", [0, 64, 255]),
                    ("Красный", [255, 0, 0]),
                    ("Зелёный", [0, 220, 60]),
                    ("Фиолетовый", [160, 0, 255]),
                    ("Белый", [220, 220, 255]),
                    ("Выкл", [0, 0, 0]),
                ] {
                    if ui.button(name).clicked() {
                        self.rgb = c;
                        changed = true;
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Светодиоды игроков (1–5):");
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
            ui.add_space(6.0);
            if accent_button(ui, "Применить свет").clicked() {
                changed = true;
            }
        });

        ui.add_space(12.0);

        let w = ui.available_width();
        if w >= 680.0 {
            ui.columns(2, |cols| {
                card(&mut cols[0], "Левый курок (L2)", |ui| {
                    changed |= trigger_controls(ui, &mut self.left_trig);
                });
                card(&mut cols[1], "Правый курок (R2)", |ui| {
                    changed |= trigger_controls(ui, &mut self.right_trig);
                });
            });
        } else {
            card(ui, "Левый курок (L2)", |ui| {
                changed |= trigger_controls(ui, &mut self.left_trig);
            });
            ui.add_space(12.0);
            card(ui, "Правый курок (R2)", |ui| {
                changed |= trigger_controls(ui, &mut self.right_trig);
            });
        }

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if accent_button(ui, "Применить курки").clicked() {
                changed = true;
            }
            if ui.button("Сбросить оба курка").clicked() {
                self.left_trig.mode = TrigMode::Off;
                self.right_trig.mode = TrigMode::Off;
                changed = true;
            }
        });

        if changed {
            self.apply_output();
        }
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui, snap: &BridgeSnapshot) {
        card(ui, "Виртуальный USB (usbip-win2)", |ui| {
            ui.label(format!("Статус моста: {}", snap.status_text));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if snap.usb_attached {
                    if ui.button("Отключить виртуальный USB").clicked() {
                        let _ = self.bridge.detach_usb();
                    }
                } else if accent_button(ui, "Подключить виртуальный USB").clicked() {
                    if let Err(e) = self.bridge.attach_usb() {
                        self.set_notice(RED_ERR, format!("Ошибка USB attach: {e}"));
                    }
                }
            });
            ui.checkbox(&mut self.auto_attach, "Автоподключение при запуске приложения");
        });

        ui.add_space(12.0);

        card(ui, "HidHide — скрытие физического Bluetooth-контроллера", |ui| {
            ui.label("Чтобы игры видели только виртуальный проводной DualSense и не было двойного ввода, скройте физический Bluetooth-пад через HidHide.");
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if accent_button(ui, "Автонастройка HidHide (1 клик)").clicked() {
                    match autoconfig_hidhide() {
                        Ok(msg) => self.set_notice(GREEN_OK, msg),
                        Err(e) => self.set_notice(RED_ERR, format!("HidHide: {e}")),
                    }
                }
                if ui.button("Открыть HidHide GUI").clicked() {
                    // Закрываем фоновые CLI, чтобы не конфликтовали за control device
                    let cmd = "Stop-Process -Name HidHideCLI -Force -ErrorAction SilentlyContinue; Start-Process 'C:\\Program Files\\Nefarius Software Solutions\\HidHide\\x64\\HidHideClient.exe' -Verb RunAs";
                    let _ = std::process::Command::new("powershell")
                        .args(["-NoProfile", "-Command", cmd])
                        .spawn();
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new("Если при открытии HidHide возникает ошибка доступа к control device, убедитесь, что закрыты другие окна HidHide/CLI, или перезагрузите ПК после установки драйвера.")
                    .small()
                    .color(TEXT_MUTED),
            );
        });

        ui.add_space(12.0);

        card(ui, "Совместимость с играми (Steam Input и др.)", |ui| {
            ui.label("1. В Steam откройте свойства игры → Контроллер → выберите «Отключить систему ввода Steam» (Disable Steam Input).");
            ui.label("2. Поддерживаются нативные игры (Returnal, Ratchet & Clank, Spider-Man, Cyberpunk 2077, Horizon Forbidden West, Helldivers 2 и др.).");
            ui.add_space(6.0);
            ui.label(
                RichText::new("Протокол BT HD-haptics основан на открытом исследовании SAxense (https://apps.sdore.me/SAxense).")
                    .small()
                    .color(TEXT_MUTED),
            );
        });
    }
}

fn autoconfig_hidhide() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe.to_string_lossy().to_string();
    let bt = ds_bt::find_dualsense(true).map_err(|_| "BT DualSense сейчас не подключён — сначала включите геймпад".to_string())?;

    // Преобразуем device path вида \\?\hid#{00001124-...}_vid&0002054c_pid&0ce6#9&...#{guid} в PnP Instance ID
    let raw = bt.path.trim_start_matches(r"\\?\");
    let parts: Vec<&str> = raw.split('#').collect();
    if parts.len() < 3 {
        return Err(format!("Неожиданный путь HID: {}", bt.path));
    }
    let instance_id = format!("{}\\{}\\{}", parts[0].to_uppercase(), parts[1].to_uppercase(), parts[2].to_uppercase());

    let cli = r"C:\Program Files\Nefarius Software Solutions\HidHide\x64\HidHideCLI.exe";
    let ps = format!(
        "Stop-Process -Name HidHideCLI,HidHideClient -Force -ErrorAction SilentlyContinue; \
         $p = Start-Process -FilePath '{}' -ArgumentList '--app-reg', '\"{}\"', '--dev-hide', '\"{}\"', '--cloak-on' -Verb RunAs -Wait -PassThru; \
         exit $p.ExitCode",
        cli, exe_str, instance_id
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("HidHideCLI вернул ошибку (возможно, нужен UAC или перезагрузка)"));
    }
    Ok(format!("HidHide настроен: скрыт {instance_id}, разрешён ds-ui"))
}

fn nav_btn(ui: &mut egui::Ui, cur: &mut Tab, target: Tab, label: &str) {
    let active = *cur == target;
    let fill = if active { PS_BLUE_SOFT } else { Color32::TRANSPARENT };
    let stroke = if active { Stroke::new(1.0, PS_BLUE) } else { Stroke::NONE };
    let txt_col = if active { Color32::WHITE } else { TEXT_MUTED };

    let btn = egui::Button::new(RichText::new(label).size(14.0).color(txt_col).strong())
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(7.0))
        .min_size(Vec2::new(ui.available_width(), 36.0));
    if ui.add(btn).clicked() {
        *cur = target;
    }
}

fn accent_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).color(Color32::WHITE).strong())
        .fill(PS_BLUE)
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(6.0));
    ui.add(btn)
}

fn status_dot(ui: &mut egui::Ui, ok: bool, label: &str, state: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.5, if ok { GREEN_OK } else { AMBER_WARN });
        ui.label(RichText::new(format!("{label}: {state}")).small().color(Color32::LIGHT_GRAY));
    });
}

fn kpi_card(ui: &mut egui::Ui, width: f32, title: &str, value: &str, val_col: Color32) {
    egui::Frame::none()
        .fill(BG_CARD)
        .rounding(Rounding::same(10.0))
        .inner_margin(12.0)
        .stroke(Stroke::new(1.0, BORDER))
        .show(ui, |ui| {
            ui.set_min_width(width - 26.0);
            ui.set_max_width(width - 26.0);
            ui.label(RichText::new(title).small().color(TEXT_MUTED));
            ui.add_space(2.0);
            ui.label(RichText::new(value).size(15.0).strong().color(val_col));
        });
}

fn card(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none()
        .fill(BG_CARD)
        .rounding(Rounding::same(10.0))
        .inner_margin(14.0)
        .stroke(Stroke::new(1.0, BORDER))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(15.0).strong().color(Color32::WHITE));
            ui.add_space(8.0);
            body(ui);
        });
}

fn draw_stick_fixed(ui: &mut egui::Ui, label: &str, x: u8, y: u8, clicked: bool) {
    ui.vertical(|ui| {
        ui.label(
            RichText::new(format!("{label}: {x:3}, {y:3}"))
                .font(FontId::monospace(12.5))
                .color(Color32::LIGHT_GRAY),
        );
        ui.add_space(4.0);
        let size = 104.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        let p = ui.painter_at(rect);
        let c = rect.center();
        let r = size * 0.44;
        p.circle(
            c,
            r,
            BG_INSET,
            Stroke::new(1.5, if clicked { GREEN_OK } else { BORDER }),
        );
        p.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], Stroke::new(1.0, Color32::from_rgb(42, 47, 58)));
        p.line_segment([Pos2::new(c.x, c.y - r), Pos2::new(c.x, c.y + r)], Stroke::new(1.0, Color32::from_rgb(42, 47, 58)));
        let nx = (x as f32 - 128.0) / 128.0;
        let ny = (y as f32 - 128.0) / 128.0;
        let dot = Pos2::new(c.x + nx * r * 0.85, c.y + ny * r * 0.85);
        p.circle_filled(dot, 7.5, if clicked { GREEN_OK } else { PS_BLUE });
    });
}

fn draw_trigger_bar(ui: &mut egui::Ui, label: &str, val: u8) {
    ui.vertical(|ui| {
        ui.label(
            RichText::new(format!("{label}: {val:3} ({:3}%)", (val as u16 * 100 / 255)))
                .font(FontId::monospace(12.0))
                .color(TEXT_MUTED),
        );
        ui.add(egui::ProgressBar::new(val as f32 / 255.0).desired_width(140.0));
    });
}

#[derive(Clone, Copy)]
enum PsSymbol {
    Cross,
    Circle,
    Square,
    Triangle,
}

fn ps_symbol_btn(ui: &mut egui::Ui, sym: PsSymbol, pressed: bool) {
    let size = 34.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter_at(rect);
    let c = rect.center();
    let (bg, col) = if pressed {
        (PS_BLUE, Color32::WHITE)
    } else {
        (BG_INSET, match sym {
            PsSymbol::Cross => Color32::from_rgb(125, 165, 255),
            PsSymbol::Circle => Color32::from_rgb(245, 110, 110),
            PsSymbol::Square => Color32::from_rgb(225, 130, 215),
            PsSymbol::Triangle => Color32::from_rgb(90, 215, 155),
        })
    };
    p.circle(c, 15.5, bg, Stroke::new(1.0, if pressed { PS_BLUE } else { BORDER }));
    let r = 6.0;
    let stroke = Stroke::new(2.0, col);
    match sym {
        PsSymbol::Cross => {
            p.line_segment([Pos2::new(c.x - r, c.y - r), Pos2::new(c.x + r, c.y + r)], stroke);
            p.line_segment([Pos2::new(c.x + r, c.y - r), Pos2::new(c.x - r, c.y + r)], stroke);
        }
        PsSymbol::Circle => {
            p.circle_stroke(c, r, stroke);
        }
        PsSymbol::Square => {
            p.rect_stroke(egui::Rect::from_center_size(c, Vec2::splat(r * 1.9)), Rounding::same(1.0), stroke);
        }
        PsSymbol::Triangle => {
            let pts = vec![
                Pos2::new(c.x, c.y - r * 1.05),
                Pos2::new(c.x + r, c.y + r * 0.85),
                Pos2::new(c.x - r, c.y + r * 0.85),
            ];
            p.add(egui::Shape::closed_line(pts, stroke));
        }
    }
}

fn fixed_pill(ui: &mut egui::Ui, text: &str, width: f32, pressed: bool) {
    let bg = if pressed { PS_BLUE } else { BG_INSET };
    let fg = if pressed { Color32::WHITE } else { TEXT_MUTED };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect(rect, Rounding::same(6.0), bg, Stroke::new(1.0, if pressed { PS_BLUE } else { BORDER }));
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::proportional(12.5),
        fg,
    );
}

fn trigger_controls(ui: &mut egui::Ui, cfg: &mut TrigCfg) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for m in [TrigMode::Off, TrigMode::Rigid, TrigMode::Pulse] {
            if ui.selectable_value(&mut cfg.mode, m, m.label()).changed() {
                changed = true;
            }
        }
    });
    if cfg.mode != TrigMode::Off {
        ui.add_space(4.0);
        changed |= ui.add(egui::Slider::new(&mut cfg.start, 0..=9).text("Позиция начала (0–9)")).changed();
        changed |= ui.add(egui::Slider::new(&mut cfg.force, 0..=255).text("Сила сопротивления")).changed();
        if cfg.mode == TrigMode::Pulse {
            changed |= ui.add(egui::Slider::new(&mut cfg.freq, 1..=60).text("Частота пульсации")).changed();
        }
    } else {
        ui.label(RichText::new("Курок работает как обычная линейная кнопка.").small().color(TEXT_MUTED));
    }
    changed
}

fn main() -> eframe::Result<()> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1020.0, 700.0])
            .with_min_inner_size([540.0, 480.0])
            .with_title("DualSense BT Bridge"),
        ..Default::default()
    };
    eframe::run_native(
        "DualSense BT Bridge",
        opts,
        Box::new(|cc| Ok(Box::new(DsApp::new(cc)))),
    )
}
