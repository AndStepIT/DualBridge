use super::*;
use egui::{Sense, Ui, Vec2};

impl DsApp {
    pub fn ui_haptics(&mut self, ui: &mut Ui, snap: &BridgeSnapshot, frame: &eframe::Frame) {
        section(ui, "Тактильная отдача", |ui| {
            if ui
                .checkbox(&mut self.cfg.audio_haptics, "Вибрация по звуку Windows")
                .changed()
            {
                if let Some(b) = &self.bridge {
                    b.set_audio_haptics(self.cfg.audio_haptics);
                }
                self.save_preferences();
            }
            if self.cfg.audio_haptics {
                match self.audio_picker.show(ui, frame, &mut self.cfg.audio_app) {
                    Ok(true) => {
                        if let Some(b) = &self.bridge {
                            b.set_audio_app(self.cfg.audio_app.clone());
                        }
                        self.save_preferences();
                    }
                    Err(e) => self.set_notice(AMBER, e),
                    Ok(false) => {}
                }
                if self.cfg.audio_app.is_none() {
                    caption(ui, "Для вибрации только от игры выберите её в списке или укажите EXE самой игры.");
                }
                let (color, source) = match &snap.audio_status {
                    _ if !snap.bt_connected => (MUTED, "Ожидание геймпада по Bluetooth".into()),
                    _ if snap.native_active => (GREEN, "Активна HD-отдача игры".into()),
                    Some(Err(e)) => (AMBER, e.clone()),
                    _ if self.cfg.mix_rumble && snap.mixed => {
                        (GREEN, "Вибрация игры + звук".into())
                    }
                    _ if snap.game_rumble => (GREEN, "Обычная вибрация игры".into()),
                    Some(Ok(name)) => (LAVENDER, name.clone()),
                    None => (MUTED, "Подключение к звуку Windows…".into()),
                };
                ui.label(RichText::new(source).color(color));
                let (changed, save) =
                    strength_slider(ui, "Шаги и удары", &mut self.cfg.impact_strength, 0);
                if changed {
                    if let Some(b) = &self.bridge {
                        b.set_impact_strength(self.cfg.impact_strength);
                    }
                }
                if save {
                    self.save_preferences();
                }
                caption(
                    ui,
                    "Короткие звуки дают отдельный толчок. При 0 % остаётся только отдача от баса.",
                );
                ui.add_space(4.);
                let toggle = ui.checkbox(
                    &mut self.cfg.mix_rumble,
                    "Смешивать вибрацию игры со звуком",
                );
                let mut changed = toggle.changed();
                let mut save = changed;
                if self.cfg.mix_rumble {
                    let (adjusted, commit) = strength_slider(
                        ui,
                        "Сила вибрации игры",
                        &mut self.cfg.rumble_strength,
                        50,
                    );
                    changed |= adjusted;
                    save |= commit;
                } else {
                    caption(ui, "Вибрация игры передаётся напрямую. В паузах плавно возвращается отдача по звуку.");
                }
                if changed {
                    if let Some(b) = &self.bridge {
                        b.set_rumble_mix(self.cfg.mix_rumble, self.cfg.rumble_strength);
                    }
                }
                if save {
                    self.save_preferences();
                }
            } else {
                caption(ui, "Бас и короткие удары создают вибрацию в рукоятках. Можно выбрать одну игру или весь звук Windows.");
            }
            for (title, v) in [("Левая", snap.level_l), ("Правая", snap.level_r)] {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 18.), Sense::hover());
                let p = ui.painter();
                p.text(
                    r.left_center(),
                    Align2::LEFT_CENTER,
                    title,
                    FontId::proportional(14.),
                    WHITE,
                );
                meter(
                    p,
                    Rect::from_min_max(
                        pos2(r.left() + 78., r.center().y - 4.),
                        pos2(r.right() - 63., r.center().y + 4.),
                    ),
                    v,
                    LAVENDER,
                );
                p.text(
                    r.right_center(),
                    Align2::RIGHT_CENTER,
                    format!("{:.0}%", v.clamp(0., 1.) * 100.),
                    bold(14.),
                    MUTED,
                );
            }
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                ui.label(if self.cfg.audio_haptics {
                    "Усиление звука"
                } else {
                    "Усиление"
                });
                let slider = ui.add(
                    egui::Slider::new(&mut self.cfg.gain, 0.2..=4.0)
                        .fixed_decimals(1)
                        .suffix("×"),
                );
                let mut changed = slider.changed();
                for val in [1., 2., 3.] {
                    if ui
                        .selectable_label((self.cfg.gain - val).abs() < 0.05, format!("{val}×"))
                        .clicked()
                    {
                        self.cfg.gain = val;
                        changed = true;
                    }
                }
                if changed {
                    if let Some(b) = &self.bridge {
                        b.set_gain(self.cfg.gain);
                    }
                }
                if slider.drag_stopped() || (changed && !slider.dragged()) {
                    self.save_preferences();
                }
            });
        });
        section(ui, "Проверка вибрации", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Частота");
                ui.add(
                    egui::Slider::new(&mut self.test_freq, 30.0..=160.0)
                        .integer()
                        .suffix(" Гц"),
                );
                ui.add_enabled_ui(snap.bt_connected, |ui| {
                    if primary(ui, "Проверить · 2 с").clicked() {
                        if let Some(b) = &self.bridge {
                            b.trigger_test_haptics(self.test_freq, 120., 2.);
                        }
                    }
                });
            });
            if !snap.bt_connected {
                caption(ui, "Для проверки подключите геймпад по Bluetooth.");
            }
        });
        section(ui, "Звук Windows", |ui| {
            if ui
                .checkbox(
                    &mut self.cfg.restore_audio,
                    "Автоматически возвращать звук на колонки или наушники",
                )
                .changed()
            {
                if let Some(b) = &self.bridge {
                    b.set_restore_audio(self.cfg.restore_audio);
                }
                self.save_preferences();
            }
            caption(ui,"При подключении виртуального USB Windows может переключить звук на геймпад. Возврат звука сохраняет тактильную отдачу в совместимых играх.");
            if ui
                .add_enabled(
                    self.bridge.is_some(),
                    egui::Button::new("Вернуть звук сейчас"),
                )
                .clicked()
            {
                self.restore_sound();
            }
        });
    }

    pub fn ui_lights_triggers(&mut self, ui: &mut Ui) {
        let mut changed = false;
        section(ui, "Подсветка", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Цвет");
                for (name, c) in [
                    ("Синий", [0, 102, 255]),
                    ("Красный", [255, 32, 48]),
                    ("Зелёный", [0, 220, 90]),
                    ("Фиолетовый", [165, 40, 255]),
                    ("Белый", [225, 232, 255]),
                    ("Выключить", [0, 0, 0]),
                ] {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(30.), Sense::hover());
                    if swatch(ui, r, name, c, self.rgb == c) {
                        self.rgb = c;
                        changed = true;
                    }
                }
                ui.separator();
                changed |= ui
                    .color_edit_button_srgb(&mut self.rgb)
                    .on_hover_text("Свой цвет")
                    .changed();
                ui.label(
                    RichText::new(format!(
                        "#{:02X}{:02X}{:02X}",
                        self.rgb[0], self.rgb[1], self.rgb[2]
                    ))
                    .color(MUTED),
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Индикаторы игрока");
                for bit in 0..5u8 {
                    let on = self.player_leds & (1 << bit) != 0;
                    let button =
                        egui::Button::new(RichText::new("●").color(if on { WHITE } else { MUTED }))
                            .selected(on)
                            .min_size(vec2(38., 32.));
                    if ui
                        .add(button)
                        .on_hover_text(format!("Индикатор {}", bit + 1))
                        .clicked()
                    {
                        self.player_leds ^= 1 << bit;
                        changed = true;
                    }
                }
            });
        });
        let mut trigger = |ui: &mut Ui, title: &str, cfg: &mut TrigCfg| {
            section(ui, title, |ui| {
                changed |= trigger_controls(ui, cfg);
            });
        };
        if ui.available_width() >= 686. {
            ui.columns(2, |cols| {
                trigger(&mut cols[0], "Левый курок · L2", &mut self.left_trig);
                trigger(&mut cols[1], "Правый курок · R2", &mut self.right_trig);
            });
        } else {
            trigger(ui, "Левый курок · L2", &mut self.left_trig);
            trigger(ui, "Правый курок · R2", &mut self.right_trig);
        }
        ui.add_space(3.);
        ui.horizontal_wrapped(|ui| {
            if primary(ui, "Применить к геймпаду").clicked() {
                changed = true;
                if !self
                    .bridge
                    .as_ref()
                    .is_some_and(|b| b.snapshot().bt_connected)
                {
                    self.set_notice(AMBER, "Подключите геймпад и нажмите «Применить» ещё раз.");
                }
            }
            if ui.button("Скопировать L2 → R2").clicked() {
                self.right_trig = self.left_trig;
                changed = true;
            }
            if ui.button("Сбросить курки").clicked() {
                self.left_trig = TrigCfg::default();
                self.right_trig = TrigCfg::default();
                changed = true;
            }
        });
        caption(ui,"При подключённом геймпаде изменения применяются сразу. После переподключения отправьте их повторно кнопкой «Применить».");
        if changed {
            self.apply_output();
        }
    }

    pub fn ui_system(&mut self, ui: &mut Ui, snap: &BridgeSnapshot) {
        section(ui, "Виртуальный USB", |ui| {
            caption(ui,"Игры видят подключённый по Bluetooth геймпад как проводной DualSense. Для этого нужен драйвер USBip.");
            ui.label(if self.bridge.is_none() {
                "Режим просмотра без доступа к устройствам"
            } else {
                &snap.status_text
            });
            ui.horizontal_wrapped(|ui| {
                let title = if snap.usb_attached {
                    "Отключить USB"
                } else {
                    "Подключить USB"
                };
                if ui
                    .add_enabled(self.bridge.is_some(), egui::Button::new(title))
                    .clicked()
                {
                    self.toggle_usb(snap.usb_attached);
                }
                if ui
                    .checkbox(&mut self.cfg.auto_attach, "Подключать при запуске")
                    .changed()
                {
                    self.save_preferences();
                }
            });
        });
        section(ui, "Двойной ввод", |ui| {
            if ui
                .checkbox(
                    &mut self.cfg.hide_bt,
                    "Скрывать Bluetooth-геймпад, пока подключён виртуальный USB",
                )
                .changed()
            {
                if let Some(b) = &self.bridge {
                    b.set_hide_bt(self.cfg.hide_bt);
                }
                self.save_preferences();
            }
            caption(ui, "HidHide оставляет для игр один контроллер. Запускайте игру после подключения USB. При отключении моста прежняя видимость вернётся.");
            if self.cfg.hide_bt {
                match &snap.hide_status {
                    Some(Ok(message)) => {
                        ui.colored_label(GREEN, message);
                    }
                    Some(Err(message)) => {
                        ui.colored_label(AMBER, message);
                    }
                    None => {}
                }
            }
            ui.add_enabled_ui(self.bridge.is_some(),|ui|{
                ui.horizontal_wrapped(|ui|{
                    if ui.button("Открыть HidHide").clicked(){
                        let cmd = "Start-Process 'C:\\Program Files\\Nefarius Software Solutions\\HidHide\\x64\\HidHideClient.exe' -Verb RunAs";
                        if let Err(e)=std::process::Command::new("powershell").args(["-NoProfile","-Command",cmd]).spawn(){
                            self.set_notice(RED,format!("Не удалось открыть HidHide. {e}"));
                        }
                    }
                });
            });
        });
        section(ui, "Совместимость с играми", |ui| {
            ui.label("Для игр с поддержкой DualSense откройте свойства игры в Steam → Контроллер → Отключить систему ввода Steam.");
            caption(ui,"Например, Returnal, Ratchet & Clank, Spider-Man, Cyberpunk 2077, Horizon Forbidden West и Helldivers 2.");
            caption(
                ui,
                "Протокол HD Haptics по Bluetooth основан на открытом исследовании SAxense.",
            );
        });
        section(ui, "3D-модель", |ui| {
            ui.horizontal_wrapped(|ui|{
                ui.hyperlink_to("PlayStation 5 DualSense · AHarmlessPotato","https://sketchfab.com/3d-models/playstation-5-dualsense-878c1f882808477ab81c2fe86d5a3936");
                ui.hyperlink_to("Подготовка деталей · maabra","https://github.com/maabra/dualsense-customizer");
                ui.hyperlink_to("CC BY 4.0","https://creativecommons.org/licenses/by/4.0/");
            });
            caption(ui,"Для DualSense Bridge мы оптимизировали сетку, рассчитали затенение, настроили материалы и добавили анимацию элементов управления.");
        });
    }
}

fn strength_slider(ui: &mut Ui, label: &str, value: &mut u8, min: u8) -> (bool, bool) {
    ui.horizontal_wrapped(|ui| {
        ui.add_sized([155., 24.], egui::Label::new(label));
        let slider = ui.add(egui::Slider::new(value, min..=200).suffix(" %"));
        if ui
            .button("100 %")
            .on_hover_text("Вернуть исходную силу")
            .clicked()
        {
            *value = 100;
            return (true, true);
        }
        (
            slider.changed(),
            slider.drag_stopped() || (slider.changed() && !slider.dragged()),
        )
    })
    .inner
}

fn trigger_controls(ui: &mut Ui, cfg: &mut TrigCfg) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 9.;
        for mode in [TrigMode::Off, TrigMode::Rigid, TrigMode::Pulse] {
            changed |= ui
                .selectable_value(&mut cfg.mode, mode, mode.label())
                .changed();
        }
    });
    if cfg.mode == TrigMode::Off {
        caption(ui, "Свободный ход без сопротивления.");
    } else {
        for (label, v, range) in [
            ("Начало", &mut cfg.start, 0..=9),
            ("Сила", &mut cfg.force, 0..=255),
            ("Частота", &mut cfg.freq, 1..=60),
        ] {
            if label == "Частота" && cfg.mode != TrigMode::Pulse {
                continue;
            }
            ui.horizontal(|ui| {
                ui.add_sized([67., 24.], egui::Label::new(label));
                ui.spacing_mut().slider_width = (ui.available_width() - 64.).clamp(90., 235.);
                changed |= ui.add(egui::Slider::new(v, range)).changed();
            });
        }
    }
    changed
}
