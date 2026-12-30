use super::*;
use controller_view::{axes, demo, neutral, pressed, Appearance};
use ds_proto::input::InputState;
use egui::{Painter, Pos2, Sense, Vec2};

impl DsApp {
    pub fn dashboard(
        &mut self,
        ui: &mut egui::Ui,
        frame: &mut eframe::Frame,
        snap: &BridgeSnapshot,
    ) {
        let area = ui.available_rect_before_wrap();
        let short = area.height() < 500.;
        let small = area.width() < 690.;
        let bar_height = if short { 97. } else { 120. };
        let bar = area.with_min_y(area.bottom() - bar_height);
        let stage = area.with_max_y(bar.top() - if short { 10. } else { 16. });
        let p = ui.painter().clone();
        p.rect(
            stage,
            16.,
            Color32::from_rgb(26, 22, 38),
            Stroke::new(1.0_f32, BORDER),
        );
        let header = stage.shrink2(vec2(
            if small { 14. } else { 20. },
            if short { 8. } else { 15. },
        ));
        let y = header.top() + 16.;
        let model_area = stage
            .shrink2(vec2(12., 0.))
            .with_min_y(y + 16.)
            .with_max_y(stage.bottom() - if short { 29. } else { 43. });
        let w = model_area.width().min(model_area.height() * 1.60);
        let scene = Rect::from_center_size(model_area.center(), vec2(w, model_area.height()));
        let bg = ui.painter_at(stage.shrink(4.));
        radial(
            &bg,
            scene.center(),
            scene.size() * vec2(0.69, 0.65),
            Color32::from_rgb(81, 53, 126),
            Color32::from_rgb(26, 22, 38),
        );
        p.text(
            pos2(header.left(), y),
            Align2::LEFT_CENTER,
            "Корпус",
            bold(13.5),
            MUTED,
        );
        for (i, (name, color)) in ShellTheme::ALL.into_iter().enumerate() {
            let r = Rect::from_center_size(
                pos2(header.left() + 73. + i as f32 * 30., y),
                Vec2::splat(27.),
            );
            if swatch(ui, r, name, color, self.shell_theme.0 == i) {
                self.shell_theme = ShellTheme(i);
            }
        }
        let reset = Rect::from_center_size(pos2(header.right() - 17., y), vec2(34., 32.));
        if action(ui, reset, Icon::Reset, "", false, true)
            .on_hover_text("Сбросить ракурс · двойной щелчок по модели")
            .clicked()
        {
            self.model.reset();
        }
        let playing = self.demo.is_some();
        let btn = Rect::from_center_size(pos2(reset.left() - 52., y), vec2(86., 32.));
        if action(
            ui,
            btn,
            if playing { Icon::Stop } else { Icon::Play },
            if playing { "Стоп" } else { "Демо" },
            playing,
            true,
        )
        .on_hover_text("Показать пример нажатий без подключения геймпада")
        .clicked()
        {
            self.demo = if playing { None } else { Some(Instant::now()) };
            ui.ctx().request_repaint();
        }
        let live = snap.bt_connected && snap.input_packets > 0;
        let input = if let Some(start) = self.demo {
            demo(start.elapsed().as_secs_f32())
        } else if live {
            snap.input
        } else {
            neutral()
        };
        let has_input = live || self.demo.is_some();
        if model_area.height() > 5. {
            let [yaw, pitch] = self.model.angles;
            let shadow_alpha =
                (125. * (1. - pitch.abs() * 1.8 - yaw.sin().abs() * 0.9)).max(0.) as u8;
            if shadow_alpha > 0 {
                for side in [-1., 1.] {
                    let x = 0.306 * side * yaw.cos() - 0.09 * yaw.sin();
                    let shadow = pos2(
                        scene.center().x + w * x,
                        scene.bottom() - scene.height() * 0.039,
                    );
                    radial(
                        &bg,
                        shadow,
                        vec2(w * 0.154, w * 0.021),
                        Color32::from_black_alpha(shadow_alpha),
                        Color32::TRANSPARENT,
                    );
                }
            }
            self.model.draw(
                ui,
                frame,
                scene,
                &input,
                Appearance {
                    theme: self.shell_theme,
                    light: self.rgb,
                    leds: self.player_leds,
                    haptics: if live && self.demo.is_none() {
                        [snap.level_l, snap.level_r]
                    } else {
                        [0.; 2]
                    },
                },
            );
            let c = pos2(
                stage.center().x,
                stage.bottom() - if short { 17. } else { 25. },
            );
            let held = pressed(&input);
            if held.is_empty() {
                icon(&p, Icon::Rotate, c - vec2(131., 0.), 18., MUTED);
                p.text(
                    c + vec2(13., 0.),
                    Align2::CENTER_CENTER,
                    "Перетащите, чтобы повернуть модель",
                    FontId::proportional(13.),
                    MUTED,
                );
            } else {
                let text = p.layout(held, bold(14.), LAVENDER, stage.width() - 28.);
                p.galley(c - text.size() * 0.5, text, LAVENDER);
            }
        }
        telemetry(
            ui,
            bar,
            &input,
            has_input,
            [self.left_trig.mode, self.right_trig.mode],
        );
    }
}

// One interpolated mesh rather than overlapping translucent disks.
fn radial(p: &Painter, c: Pos2, radius: Vec2, inner: Color32, outer: Color32) {
    let mut m = egui::Mesh::default();
    m.colored_vertex(c, inner);
    const N: u32 = 48;
    for (j, t) in [0.35, 0.67, 1.].into_iter().enumerate() {
        let k = t * t * (3. - 2. * t);
        let color = Color32::from_rgba_premultiplied(
            egui::lerp(inner.r() as f32..=outer.r() as f32, k) as u8,
            egui::lerp(inner.g() as f32..=outer.g() as f32, k) as u8,
            egui::lerp(inner.b() as f32..=outer.b() as f32, k) as u8,
            egui::lerp(inner.a() as f32..=outer.a() as f32, k) as u8,
        );
        let start = 1 + j as u32 * N;
        for i in 0..N {
            m.colored_vertex(
                c + Vec2::angled(std::f32::consts::TAU * i as f32 / N as f32) * radius * t,
                color,
            );
            let a = start + i;
            let b = start + (i + 1) % N;
            if j == 0 {
                m.add_triangle(0, a, b);
            } else {
                m.add_triangle(a - N, a, b);
                m.add_triangle(a - N, b, b - N);
            }
        }
    }
    p.add(egui::Shape::mesh(m));
}

fn telemetry(ui: &mut egui::Ui, r: Rect, i: &InputState, live: bool, modes: [TrigMode; 2]) {
    let p = ui.painter();
    p.rect(r, 14., PANEL, Stroke::new(1.0_f32, BORDER));
    let small = r.width() < 705.;
    let widths = if small {
        [0., 0.22, 0.44, 0.70, 1.]
    } else {
        [0., 0.226, 0.452, 0.706, 1.]
    };
    let pad = if small { 10. } else { 18. };
    let top = r.top() + if r.height() < 105. { 17. } else { 24. };
    let y = top + if r.height() < 105. { 41. } else { 49. };
    for (idx, title) in ["Левый стик", "Правый стик", "Курки", "Сенсоры"]
        .into_iter()
        .enumerate()
    {
        let x = r.left() + r.width() * widths[idx];
        if idx > 0 {
            p.vline(x, r.shrink(19.).y_range(), Stroke::new(1.0_f32, TRACK));
        }
        let left = x + pad;
        let right = r.left() + r.width() * widths[idx + 1] - pad;
        p.text(
            pos2(left, top),
            Align2::LEFT_CENTER,
            title,
            bold(if small { 13. } else { 14. }),
            WHITE,
        );
        let font = FontId::proportional(if small { 11.5 } else { 13. });
        let value_font = FontId::monospace(if small { 10.5 } else { 12. });
        match idx {
            0 | 1 => {
                let (x, y_axis, click) = if idx == 0 {
                    (i.lx, i.ly, i.l3())
                } else {
                    (i.rx, i.ry, i.r3())
                };
                let radius = if small { 16. } else { 23. };
                let center = pos2(left + radius, y);
                p.circle(
                    center,
                    radius,
                    CANVAS,
                    Stroke::new(1.30_f32, if click { LAVENDER } else { TRACK }),
                );
                p.hline(
                    center.x - radius..=center.x + radius,
                    y,
                    Stroke::new(1.0_f32, TRACK),
                );
                p.vline(
                    center.x,
                    y - radius..=y + radius,
                    Stroke::new(1.0_f32, TRACK),
                );
                p.circle_filled(
                    center + axes(x, y_axis) * (radius - 4.),
                    4.,
                    if live { LAVENDER } else { MUTED },
                );
                for (offset, axis, v) in [(-11., "X", x), (11., "Y", y_axis)] {
                    p.text(
                        pos2(center.x + radius + if small { 9. } else { 16. }, y + offset),
                        Align2::LEFT_CENTER,
                        axis,
                        font.clone(),
                        MUTED,
                    );
                    p.text(
                        pos2(right.min(center.x + radius + 68.), y + offset),
                        Align2::RIGHT_CENTER,
                        if live { v.to_string() } else { "—".into() },
                        value_font.clone(),
                        if live { WHITE } else { MUTED },
                    );
                }
            }
            2 => {
                for (j, amount) in [i.l2, i.r2].into_iter().enumerate() {
                    let yy = y + if j == 0 { -11. } else { 11. };
                    let value = amount as f32 / 255.;
                    p.text(
                        pos2(left, yy),
                        Align2::LEFT_CENTER,
                        if j == 0 { "L2" } else { "R2" },
                        bold(12.5),
                        if modes[j] != TrigMode::Off {
                            AMBER
                        } else {
                            MUTED
                        },
                    );
                    let bar =
                        Rect::from_min_max(pos2(left + 24., yy - 3.), pos2(right - 39., yy + 3.));
                    meter(p, bar, value, LAVENDER);
                    p.text(
                        pos2(right, yy),
                        Align2::RIGHT_CENTER,
                        if live {
                            format!("{:.0}%", value * 100.)
                        } else {
                            "—".into()
                        },
                        value_font.clone(),
                        if live { WHITE } else { MUTED },
                    );
                }
            }
            _ => {
                let touch = i
                    .touch
                    .iter()
                    .find(|t| t.active)
                    .map(|t| format!("{}, {}", t.x, t.y))
                    .unwrap_or_else(|| "—".into());
                let [a, b, c] = i.gyro;
                let gyro = if live {
                    format!("{a} {b} {c}")
                } else {
                    "—".into()
                };
                for (offset, key, val) in [(-11., "Тачпад", touch), (11., "Гироскоп", gyro)]
                {
                    let label = p.text(
                        pos2(left, y + offset),
                        Align2::LEFT_CENTER,
                        key,
                        font.clone(),
                        MUTED,
                    );
                    let mut size = value_font.clone();
                    size.size = size
                        .size
                        .min((right - label.right() - 6.) / (val.chars().count() as f32 * 0.61));
                    if size.size < 9.5 {
                        p.text(
                            pos2(right, y + offset),
                            Align2::RIGHT_CENTER,
                            "•••",
                            font.clone(),
                            LAVENDER,
                        );
                        ui.interact(
                            Rect::from_min_max(
                                pos2(left, y + offset - 10.),
                                pos2(right, y + offset + 10.),
                            ),
                            ui.id().with(key),
                            Sense::hover(),
                        )
                        .on_hover_text(val);
                    } else {
                        p.text(
                            pos2(right, y + offset),
                            Align2::RIGHT_CENTER,
                            val,
                            size,
                            if live { WHITE } else { MUTED },
                        );
                    }
                }
            }
        }
    }
}
