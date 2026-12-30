use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Response, RichText, Sense,
    Stroke, Ui, Vec2,
};

pub const CANVAS: Color32 = Color32::from_rgb(17, 15, 23);
pub const RAIL: Color32 = Color32::from_rgb(24, 21, 33);
pub const PANEL: Color32 = Color32::from_rgb(30, 26, 42);
pub const TRACK: Color32 = Color32::from_rgb(63, 54, 82);
pub const BORDER: Color32 = Color32::from_rgb(51, 44, 66);
pub const ACTIVE: Color32 = Color32::from_rgb(61, 40, 96);
pub const LAVENDER: Color32 = Color32::from_rgb(196, 159, 255);
pub const ACCENT: Color32 = Color32::from_rgb(125, 64, 224);
pub const WHITE: Color32 = Color32::from_rgb(247, 244, 253);
pub const MUTED: Color32 = Color32::from_rgb(183, 174, 201);
pub const GREEN: Color32 = Color32::from_rgb(92, 221, 174);
pub const AMBER: Color32 = Color32::from_rgb(255, 195, 103);
pub const RED: Color32 = Color32::from_rgb(255, 128, 136);

pub fn configure(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    let regular = egui::FontFamily::Proportional;
    if let Ok(bytes) = std::fs::read(dir.join("segoeui.ttf")) {
        fonts
            .font_data
            .insert("segoe".into(), egui::FontData::from_owned(bytes));
        fonts
            .families
            .get_mut(&regular)
            .unwrap()
            .insert(0, "segoe".into());
    }
    if let Ok(bytes) = std::fs::read(dir.join("seguisym.ttf")) {
        fonts
            .font_data
            .insert("symbols".into(), egui::FontData::from_owned(bytes));
        fonts
            .families
            .get_mut(&regular)
            .unwrap()
            .push("symbols".into());
    }
    let mut family = fonts.families[&regular].clone();
    if let Ok(bytes) = std::fs::read(dir.join("seguisb.ttf")) {
        fonts
            .font_data
            .insert("semibold".into(), egui::FontData::from_owned(bytes));
        family.insert(0, "semibold".into());
    }
    fonts
        .families
        .insert(egui::FontFamily::Name("title".into()), family);
    ctx.set_fonts(fonts);
    ctx.set_visuals(egui::Visuals::dark());
    ctx.style_mut(|s| {
        s.spacing.item_spacing = vec2(10., 10.);
        s.spacing.button_padding = vec2(14., 8.);
        s.spacing.interact_size.y = 32.;
        s.spacing.slider_width = 155.;
        s.spacing.icon_width = 18.;
        s.text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(14.));
        s.text_styles.insert(egui::TextStyle::Button, bold(14.));
        s.visuals.override_text_color = Some(WHITE);
        s.visuals.panel_fill = CANVAS;
        s.visuals.window_fill = PANEL;
        s.visuals.extreme_bg_color = CANVAS;
        s.visuals.hyperlink_color = LAVENDER;
        s.visuals.selection.bg_fill = ACCENT;
        s.visuals.selection.stroke = Stroke::new(1.50_f32, LAVENDER);
        s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        let w = &mut s.visuals.widgets;
        for (v, bg, outline) in [
            (&mut w.inactive, Color32::from_rgb(43, 36, 58), TRACK),
            (&mut w.hovered, Color32::from_rgb(62, 49, 85), LAVENDER),
            (&mut w.active, ACTIVE, LAVENDER),
        ] {
            v.weak_bg_fill = bg;
            v.bg_fill = bg;
            v.bg_stroke = Stroke::new(1.0_f32, outline);
            v.fg_stroke = Stroke::new(1.50_f32, WHITE);
            v.rounding = egui::Rounding::same(8.);
            v.expansion = 0.;
        }
    });
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("title".into()))
}

pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.5).color(MUTED));
}

pub fn primary(ui: &mut Ui, label: &str) -> Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = ACCENT;
        w.hovered.weak_bg_fill = Color32::from_rgb(144, 82, 242);
        w.active.weak_bg_fill = Color32::from_rgb(102, 46, 188);
        w.inactive.bg_stroke = Stroke::NONE;
        ui.button(RichText::new(label).color(Color32::WHITE))
    })
    .inner
}

pub fn section(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    egui::Frame::none()
        .fill(PANEL)
        .rounding(14.)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(18.)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).font(bold(17.)));
            ui.add_space(3.);
            content(ui);
        });
}

pub fn meter(p: &Painter, rect: Rect, value: f32, color: Color32) {
    let radius = rect.height() / 2.;
    p.rect_filled(rect, radius, TRACK);
    if value > 0. {
        p.rect_filled(
            Rect::from_min_size(
                rect.min,
                vec2((rect.width() * value.clamp(0., 1.)).max(2.), rect.height()),
            ),
            radius,
            color,
        );
    }
}

pub fn swatch(ui: &mut Ui, rect: Rect, label: &str, color: [u8; 3], selected: bool) -> bool {
    let resp = ui
        .interact(rect, ui.id().with(label), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    let c = rect.center();
    let r = rect.height() * 0.32;
    if selected || resp.hovered() || resp.has_focus() {
        p.circle_stroke(
            c,
            r + 3.1,
            Stroke::new(
                1.70_f32,
                if selected || resp.has_focus() {
                    LAVENDER
                } else {
                    MUTED
                },
            ),
        );
    }
    p.circle(
        c,
        r,
        Color32::from_rgb(color[0], color[1], color[2]),
        Stroke::new(1.0_f32, Color32::from_white_alpha(55)),
    );
    if color == [0; 3] {
        p.line_segment(
            [c + vec2(-6., 6.), c + vec2(6., -6.)],
            Stroke::new(1.60_f32, MUTED),
        );
    }
    resp.on_hover_text(label).clicked()
}

#[derive(Clone, Copy)]
pub enum Icon {
    Pad,
    Wave,
    Light,
    Settings,
    Audio,
    Usb,
    Bluetooth,
    Play,
    Stop,
    Reset,
    Rotate,
}

pub fn icon(p: &Painter, kind: Icon, c: Pos2, size: f32, col: Color32) {
    let k = size / 24.;
    let pt = |x: f32, y: f32| c + vec2(x - 12., y - 12.) * k;
    let stroke = Stroke::new(1.8 * k, col);
    let path = |pts: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            pts.iter().map(|(x, y)| pt(*x, *y)).collect(),
            stroke,
        ));
    };
    match kind {
        Icon::Pad => {
            path(&[
                (3., 9.),
                (4., 6.5),
                (6., 5.2),
                (8., 5.2),
                (10., 6.),
                (14., 6.),
                (16., 5.2),
                (18., 5.2),
                (20., 6.5),
                (21., 9.),
                (22.5, 16.3),
                (22.2, 18.1),
                (21., 19.2),
                (19.2, 19.1),
                (15.6, 15.6),
                (8.4, 15.6),
                (4.8, 19.1),
                (3., 19.2),
                (1.8, 18.1),
                (1.5, 16.3),
                (3., 9.),
            ]);
            path(&[(5.5, 10.6), (9.8, 10.6)]);
            path(&[(7.65, 8.5), (7.65, 12.7)]);
            for (x, y) in [(15., 11.6), (17.6, 9.3)] {
                p.circle_filled(pt(x, y), 1.22 * k, col);
            }
        }
        Icon::Wave => {
            for (i, h) in [3., 7., 10., 5., 8., 3.].into_iter().enumerate() {
                let x = i as f32 * 3.8 + 2.5;
                path(&[(x, 12. - h), (x, 12. + h)]);
            }
        }
        Icon::Light => {
            p.circle_stroke(c, 4.7 * k, stroke);
            for j in 0..8 {
                let v = Vec2::angled(j as f32 * std::f32::consts::FRAC_PI_4) * k;
                p.line_segment([c + v * 8., c + v * 10.4], stroke);
            }
        }
        Icon::Settings => {
            for (y, x) in [(5., 8.), (12., 16.), (19., 10.)] {
                path(&[(2., y), (x - 2.5, y)]);
                path(&[(x + 2.5, y), (22., y)]);
                p.circle_stroke(pt(x, y), 2.5 * k, stroke);
            }
        }
        Icon::Audio => {
            path(&[
                (11., 4.),
                (5.5, 9.),
                (2., 9.),
                (2., 15.),
                (5.5, 15.),
                (11., 20.),
                (11., 4.),
            ]);
            path(&[(15., 8.), (16.5, 10.), (17., 12.), (16.5, 14.), (15., 16.)]);
            path(&[
                (18.5, 4.8),
                (21., 8.),
                (21.8, 12.),
                (21., 16.),
                (18.5, 19.2),
            ]);
        }
        Icon::Usb => {
            path(&[(12., 21.), (12., 3.), (9.5, 6.), (12., 3.), (14.5, 6.)]);
            path(&[(12., 17.), (6., 13.), (6., 10.)]);
            path(&[(12., 14.), (18., 10.), (18., 8.)]);
            p.circle_filled(pt(6., 9.), 1.8 * k, col);
            p.circle_filled(pt(12., 20.), 2. * k, col);
            p.rect_filled(
                Rect::from_center_size(pt(18., 7.), Vec2::splat(3.6 * k)),
                0.,
                col,
            );
        }
        Icon::Bluetooth => path(&[
            (5.5, 6.5),
            (17.5, 16.7),
            (11.5, 22.),
            (11.5, 2.),
            (17.5, 7.3),
            (5.5, 17.5),
        ]),
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![pt(6., 3.), pt(20., 12.), pt(6., 21.)],
                col,
                Stroke::NONE,
            ));
        }
        Icon::Stop => {
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(14. * k)), 2., col);
        }
        Icon::Reset | Icon::Rotate => {
            let flat = matches!(kind, Icon::Rotate);
            let d = if flat { 5. } else { 9. };
            let pts: Vec<_> = (0..=30)
                .map(|i| {
                    let a = 3.63 + i as f32 * 5.25 / 30.;
                    (12. + a.cos() * 9., 12. + a.sin() * d)
                })
                .collect();
            path(&pts);
            let (x, y) = pts[0];
            path(&[(x, y - 5.), (x, y), (x + 5., y)]);
            if flat {
                path(&[(12., 3.), (12., 10.)]);
                path(&[(12., 14.), (12., 21.)]);
            }
        }
    }
}

pub fn action(
    ui: &mut Ui,
    rect: Rect,
    kind: Icon,
    label: &str,
    active: bool,
    filled: bool,
) -> Response {
    let resp = ui
        .interact(
            rect,
            ui.next_auto_id().with((kind as u8, label)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    let hovered = resp.hovered() || resp.has_focus();
    let col = if active {
        LAVENDER
    } else if hovered || filled {
        WHITE
    } else {
        MUTED
    };
    let bg = if active {
        ACTIVE
    } else if hovered {
        BORDER
    } else if filled {
        Color32::from_rgb(42, 34, 57)
    } else {
        Color32::TRANSPARENT
    };
    let border = if resp.has_focus() {
        Stroke::new(1.50_f32, LAVENDER)
    } else if filled {
        Stroke::new(1.0_f32, TRACK)
    } else {
        Stroke::NONE
    };
    p.rect(rect, 9., bg, border);
    let x = if label.is_empty() {
        rect.center().x
    } else {
        rect.left() + if filled { 18. } else { 23. }
    };
    icon(
        p,
        kind,
        pos2(x, rect.center().y),
        if filled { 17. } else { 20. },
        col,
    );
    if !label.is_empty() {
        p.text(
            pos2(x + if filled { 15. } else { 23. }, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            bold(if filled { 13. } else { 14.5 }),
            col,
        );
    }
    resp
}
