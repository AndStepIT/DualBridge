#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio_picker;
mod controller_view;
mod dashboard;
mod preferences;
mod settings;
mod widgets;

use controller_view::{ControllerView, ShellTheme};
use ds_bridge::{start_bridge, BridgeConfig, BridgeHandle, BridgeSnapshot};
use ds_proto::{input::BatteryState, trigger::TriggerEffect, OutputState};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Stroke};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use widgets::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Controller,
    Haptics,
    LightsTriggers,
    System,
}

impl Tab {
    const ALL: [(Tab, &'static str); 4] = [
        (Tab::Controller, "Контроллер"),
        (Tab::Haptics, "Вибрация и звук"),
        (Tab::LightsTriggers, "Свет и курки"),
        (Tab::System, "Система"),
    ];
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
            TrigMode::Rigid => "Жёсткий",
            TrigMode::Pulse => "Пульсация",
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
    bridge: Option<Arc<BridgeHandle>>,
    tab: Tab,
    shell_theme: ShellTheme,
    model: ControllerView,
    logo: egui::TextureHandle,
    demo: Option<Instant>,
    watching: Arc<AtomicBool>,
    cfg: BridgeConfig,
    audio_picker: audio_picker::AudioPicker,
    test_freq: f32,
    rgb: [u8; 3],
    player_leds: u8,
    left_trig: TrigCfg,
    right_trig: TrigCfg,
    notice: Option<(Color32, String)>,
    preferences: Option<std::path::PathBuf>,
}

impl DsApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        #[cfg(windows)]
        set_taskbar_icon(cc);
        configure(&cc.egui_ctx);
        let icon = app_icon();
        let logo = cc.egui_ctx.load_texture(
            "bridge-logo",
            egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            ),
            egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
        );
        // Preview keeps the actual rendering path but opens no devices or ports.
        let preview = std::env::args().any(|arg| arg == "--preview");
        let preferences = std::env::var_os("LOCALAPPDATA").map(|dir| {
            std::path::PathBuf::from(dir)
                .join("DualSense Bridge")
                .join("preferences.txt")
        });
        let saved = preferences
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        let cfg = preferences::read(&saved);
        let bridge = (!preview).then(|| start_bridge(cfg.clone()));
        let watching = Arc::new(AtomicBool::new(true));
        if let Some(b) = &bridge {
            watch_input(Arc::downgrade(b), cc.egui_ctx.clone(), watching.clone());
        }
        Self {
            bridge,
            watching,
            tab: Tab::Controller,
            shell_theme: ShellTheme(0),
            model: ControllerView::default(),
            logo,
            demo: (preview && std::env::args().any(|arg| arg == "--demo")).then(Instant::now),
            cfg,
            audio_picker: Default::default(),
            test_freq: 60.0,
            rgb: [165, 40, 255],
            player_leds: 0x04,
            left_trig: TrigCfg::default(),
            right_trig: TrigCfg::default(),
            notice: None,
            preferences,
        }
    }

    fn save_preferences(&mut self) {
        if self.bridge.is_none() {
            return;
        }
        let result = self
            .preferences
            .as_ref()
            .ok_or_else(|| std::io::Error::other("LOCALAPPDATA недоступен"))
            .and_then(|path| {
                std::fs::create_dir_all(path.parent().unwrap())?;
                std::fs::write(path, preferences::encode(&self.cfg))
            });
        if let Err(e) = result {
            self.set_notice(RED, format!("Не удалось сохранить настройки. {e}"));
        }
    }

    fn toggle_usb(&mut self, attached: bool) {
        let Some(bridge) = &self.bridge else {
            return;
        };
        let result = if attached {
            bridge.detach_usb()
        } else {
            bridge.attach_usb()
        };
        if let Err(e) = result {
            self.set_notice(RED, format!("Ошибка виртуального USB. {e}"));
        }
    }

    fn restore_sound(&mut self) {
        if let Some(bridge) = &self.bridge {
            match bridge.restore_default_audio() {
                Ok(msg) => self.set_notice(GREEN, msg),
                Err(e) => self.set_notice(RED, format!("Не удалось вернуть звук. {e}")),
            }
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
        if let Some(bridge) = &self.bridge {
            bridge.send_output(&st);
        }
    }

    fn set_notice(&mut self, col: Color32, msg: impl Into<String>) {
        self.notice = Some((col, msg.into()));
    }
}

// Keep rendering and any locks inside egui out of the HID reader. This
// samples the latest state at most 60 times a second, even for 600+ Hz pads.
fn watch_input(
    bridge: std::sync::Weak<BridgeHandle>,
    ctx: egui::Context,
    visible: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let mut previous = None;
        while let Some(handle) = bridge.upgrade() {
            let enabled = visible.load(Ordering::Relaxed);
            let current = if enabled {
                handle.current_input()
            } else {
                None
            };
            drop(handle);
            if enabled && controller_view::visual_change(previous.as_ref(), current.as_ref()) {
                ctx.request_repaint();
            }
            previous = current;
            std::thread::sleep(Duration::from_millis(if current.is_some() {
                17
            } else {
                180
            }));
        }
    });
}

impl Drop for DsApp {
    fn drop(&mut self) {
        if let Some(bridge) = &self.bridge {
            bridge.stop();
        }
    }
}

impl eframe::App for DsApp {
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(gl) = gl {
            self.model.destroy(gl);
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let snap = self
            .bridge
            .as_ref()
            .map(|b| b.snapshot())
            .unwrap_or_default();
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        self.watching.store(
            !minimized && self.tab == Tab::Controller && self.demo.is_none(),
            Ordering::Relaxed,
        );
        if minimized {
            return;
        }
        let demo = self.demo.is_some() && self.tab == Tab::Controller;
        // Movement wakes the UI separately. Slow updates here keep battery,
        // gyro and connection labels current without a continuous render loop.
        let interval = if demo {
            16
        } else if !snap.bt_connected {
            600
        } else if (self.tab == Tab::Controller || self.tab == Tab::Haptics)
            && snap.level_l.max(snap.level_r) > 0.01
        {
            24
        } else if self.tab == Tab::Controller || self.tab == Tab::Haptics {
            150
        } else {
            400
        };
        if self.bridge.is_some() || demo {
            ctx.request_repaint_after(Duration::from_millis(interval));
        }
        let narrow = ctx.screen_rect().width() < 940.;
        egui::SidePanel::left("nav")
            .resizable(false)
            .exact_width(if narrow { 68. } else { 218. })
            .frame(egui::Frame::none().fill(RAIL))
            .show(ctx, |ui| self.sidebar(ui, narrow, &snap));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(CANVAS)
                    .inner_margin(egui::Margin::symmetric(
                        if narrow { 16. } else { 28. },
                        if narrow { 14. } else { 23. },
                    )),
            )
            .show(ctx, |ui| {
                self.header(ui, &snap);
                if let Some((col, msg)) = &self.notice {
                    let close = egui::Frame::none()
                        .fill(PANEL)
                        .rounding(8.)
                        .inner_margin(8.)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let close = ui.button("×").on_hover_text("Закрыть").clicked();
                                ui.add(egui::Label::new(RichText::new(msg).color(*col)).wrap());
                                close
                            })
                            .inner
                        })
                        .inner;
                    if close {
                        self.notice = None;
                    }
                }
                if let Some(err) = &snap.last_error {
                    ui.add(egui::Label::new(RichText::new(err).color(AMBER)).truncate())
                        .on_hover_text(err);
                }
                if self.tab == Tab::Controller {
                    self.dashboard(ui, frame, &snap);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt(self.tab as u8)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().min(990.));
                            match self.tab {
                                Tab::Haptics => self.ui_haptics(ui, &snap, frame),
                                Tab::LightsTriggers => self.ui_lights_triggers(ui),
                                Tab::System => self.ui_system(ui, &snap),
                                Tab::Controller => unreachable!(),
                            }
                        });
                }
            });
    }
}

impl DsApp {
    fn sidebar(&mut self, ui: &mut egui::Ui, narrow: bool, snap: &BridgeSnapshot) {
        let rect = ui.max_rect();
        let p = ui.painter().clone();
        p.vline(rect.right(), rect.y_range(), Stroke::new(1.0_f32, BORDER));
        let c = pos2(
            if narrow {
                rect.center().x
            } else {
                rect.left() + 42.
            },
            rect.top() + 45.,
        );
        p.image(
            self.logo.id(),
            Rect::from_center_size(c, vec2(44., 44.)),
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        if !narrow {
            p.text(
                c + vec2(32., -9.),
                Align2::LEFT_CENTER,
                "DualSense",
                bold(20.),
                WHITE,
            );
            p.text(
                c + vec2(33., 11.),
                Align2::LEFT_CENTER,
                "Bridge",
                FontId::proportional(13.5),
                MUTED,
            );
        }
        let pad = if narrow { 10. } else { 14. };
        let row = |y: f32, h: f32| {
            Rect::from_min_size(pos2(rect.left() + pad, y), vec2(rect.width() - 2. * pad, h))
        };
        for ((tab, title), kind) in
            Tab::ALL
                .into_iter()
                .zip([Icon::Pad, Icon::Wave, Icon::Light, Icon::Settings])
        {
            let r = row(rect.top() + 101. + tab as u8 as f32 * 52., 45.);
            let resp = action(
                ui,
                r,
                kind,
                if narrow { "" } else { title },
                tab == self.tab,
                false,
            );
            if resp.clicked() {
                self.tab = tab;
                self.demo = None;
                self.notice = None;
            }
            if narrow {
                resp.on_hover_text(title);
            }
        }
        let usb = if snap.usb_attached {
            "Отключить USB"
        } else {
            "Подключить USB"
        };
        let y = rect.bottom() - 65.;
        let tip = if self.bridge.is_none() {
            "Недоступно в режиме просмотра"
        } else {
            "Переключить звук Windows на колонки или наушники"
        };
        if action(
            ui,
            row(y, 42.),
            Icon::Audio,
            if narrow {
                ""
            } else {
                "Вернуть звук"
            },
            false,
            false,
        )
        .on_hover_text(tip)
        .clicked()
        {
            self.restore_sound();
        }
        let status = if snap.usb_attached { GREEN } else { MUTED };
        if narrow {
            if action(
                ui,
                row(y - 51., 42.),
                Icon::Usb,
                "",
                snap.usb_attached,
                true,
            )
            .on_hover_text(usb)
            .clicked()
            {
                self.toggle_usb(snap.usb_attached);
            }
        } else {
            let r = row(y - 117., 108.);
            p.rect(r, 12., PANEL, Stroke::new(1.0_f32, BORDER));
            icon(&p, Icon::Usb, r.min + vec2(23., 23.), 19., MUTED);
            p.text(
                r.min + vec2(41., 22.),
                Align2::LEFT_CENTER,
                "Виртуальный USB",
                bold(14.),
                WHITE,
            );
            p.circle_filled(r.min + vec2(23., 45.), 3.5, status);
            p.text(
                r.min + vec2(41., 44.),
                Align2::LEFT_CENTER,
                if snap.usb_attached {
                    "Подключён"
                } else {
                    "Отключён"
                },
                FontId::proportional(13.),
                status,
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(r.shrink2(vec2(12., 10.)).with_min_y(r.top() + 61.)),
            );
            if child
                .add_enabled(
                    self.bridge.is_some(),
                    egui::Button::new(usb).min_size(vec2(child.available_width(), 34.)),
                )
                .clicked()
            {
                self.toggle_usb(snap.usb_attached);
            }
        }
    }

    fn header(&self, ui: &mut egui::Ui, snap: &BridgeSnapshot) {
        let h = if ui.available_height() < 565. {
            55.
        } else {
            69.
        };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), egui::Sense::hover());
        let p = ui.painter();
        let compact = r.width() < 655.;
        let title = Tab::ALL[self.tab as usize].1;
        p.text(
            r.min,
            Align2::LEFT_TOP,
            title,
            bold(if compact { 23. } else { 27. }),
            WHITE,
        );
        let hint = match self.tab {
            Tab::Controller if self.demo.is_some() => {
                "Демо показывает пример ввода. Команды на геймпад не отправляются."
            }
            Tab::Controller if !snap.bt_connected => {
                "Нажмите PS, чтобы подключить геймпад по Bluetooth."
            }
            Tab::Controller => "Нажимайте кнопки и двигайте стики, чтобы проверить отклик.",
            Tab::Haptics => "Настройте силу вибрации и вывод звука Windows.",
            Tab::LightsTriggers => "Выберите цвет подсветки и настройте сопротивление L2 и R2.",
            Tab::System => "Управляйте подключением и совместимостью с играми.",
        };
        p.text(
            pos2(r.left(), r.top() + if compact { 34. } else { 40. }),
            Align2::LEFT_TOP,
            hint,
            FontId::proportional(if compact { 12.5 } else { 14. }),
            MUTED,
        );
        let i = &snap.input;
        let (text, col) = match i.battery_state {
            _ if !snap.bt_connected => ("—".to_string(), MUTED),
            BatteryState::Charging if compact => (format!("{}% +", i.battery_percent), GREEN),
            BatteryState::Charging => (format!("{}%  Зарядка", i.battery_percent), GREEN),
            BatteryState::Complete => ("100%".into(), GREEN),
            BatteryState::AbnormalVoltage => ("Напряжение".into(), RED),
            BatteryState::AbnormalTemperature => ("Перегрев".into(), RED),
            BatteryState::ChargingError => ("Ошибка зарядки".into(), RED),
            _ => (
                format!(
                    "{}%{}",
                    i.battery_percent,
                    if i.usb_power { " USB" } else { "" }
                ),
                if i.battery_percent <= 15 { RED } else { WHITE },
            ),
        };
        let y = r.top() + 18.;
        let t = p.text(
            pos2(r.right(), y),
            Align2::RIGHT_CENTER,
            text,
            bold(13.),
            col,
        );
        let bat = Rect::from_center_size(pos2(t.left() - 22., y), vec2(21., 11.));
        p.rect_stroke(bat, 2.5, Stroke::new(1.450_f32, col));
        p.rect_filled(
            Rect::from_center_size(pos2(bat.right() + 2.3, y), vec2(2., 5.)),
            1.,
            col,
        );
        if snap.bt_connected {
            let inner = bat.shrink(2.35);
            p.rect_filled(
                Rect::from_min_size(
                    inner.min,
                    vec2(
                        inner.width() * i.battery_percent as f32 / 100.,
                        inner.height(),
                    ),
                ),
                1.,
                col,
            );
        }
        let (state, col) = if snap.bt_connected {
            ("Подключён", GREEN)
        } else {
            ("Поиск геймпада", AMBER)
        };
        let x = bat.left() - 18.;
        let w = if snap.bt_connected { 132. } else { 154. };
        let badge = Rect::from_center_size(pos2(x - w / 2., y), vec2(w, 32.));
        p.rect_filled(badge, 16., col.gamma_multiply(0.10));
        icon(
            p,
            Icon::Bluetooth,
            badge.left_center() + vec2(19., 0.),
            17.,
            col,
        );
        p.text(
            badge.left_center() + vec2(34., -0.5),
            Align2::LEFT_CENTER,
            state,
            bold(13.),
            col,
        );
    }
}

// winit sets ICON_SMALL from ViewportBuilder. Windows also needs ICON_BIG
// for the taskbar and Alt+Tab. Resource 1 contains all nine icon sizes.
#[cfg(windows)]
fn set_taskbar_icon(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        LoadIconW, SendMessageW, ICON_BIG, ICON_SMALL, WM_GETICON, WM_SETICON,
    };
    let Ok(handle) = cc.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(window) = handle.as_raw() else {
        return;
    };
    let Some(module) = window.hinstance else {
        return;
    };
    let hwnd = window.hwnd.get() as *mut _;
    // SAFETY: the window and executable are alive for the creation callback.
    // LoadIconW returns a shared handle which is owned by Windows.
    unsafe {
        let icon = LoadIconW(module.get() as *mut _, std::ptr::without_provenance(1));
        debug_assert!(!icon.is_null());
        debug_assert_ne!(SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0), 0);
        if !icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icon as isize);
            debug_assert_eq!(
                SendMessageW(hwnd, WM_GETICON, ICON_BIG as usize, 0),
                icon as isize
            );
        }
    }
}

fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/bridge.png"))
        .expect("built-in application icon")
}

fn main() -> eframe::Result<()> {
    if ds_bridge::run_guard_if_requested() {
        return Ok(());
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120., 760.])
            .with_min_inner_size([640.0, 520.0])
            .with_icon(app_icon())
            .with_title("DualSense Bridge"),
        ..Default::default()
    };
    eframe::run_native(
        "DualSense Bridge",
        opts,
        Box::new(|cc| Ok(Box::new(DsApp::new(cc)))),
    )
}
