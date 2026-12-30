mod model;
mod render;

use ds_proto::input::InputState;
use eframe::egui::{self, Color32, Rect, Vec2};
use glam::{vec2, vec3, Mat4, Vec3};
use std::f32::consts::TAU;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ShellTheme(pub usize);

impl ShellTheme {
    pub const ALL: [(&'static str, [u8; 3]); 5] = [
        ("Классический белый", [236, 240, 250]),
        ("Midnight Black", [56, 61, 73]),
        ("Cosmic Red", [202, 44, 77]),
        ("Starlight Blue", [64, 164, 246]),
        ("Galactic Purple", [142, 91, 225]),
    ];
}

#[repr(u8)]
#[derive(Clone, Copy)]
enum Part {
    // Index zero is the non-moving body in the packed mesh.
    Triangle = 1,
    Circle,
    Cross,
    Square,
    Up,
    Right,
    Down,
    Left,
    L1,
    R1,
    L2,
    R2,
    L3,
    R3,
    Home,
    Mute,
    Create,
    Options,
    Touch,
    Finger1,
    Finger2,
}
const COUNT: usize = Part::Finger2 as usize + 1;

const VIOLET: [f32; 3] = [0.59, 0.27, 1.];
const MINT: [f32; 3] = [0., 0.78, 0.56];

fn buttons(i: &InputState) -> [(Part, bool, &'static str); 19] {
    use Part::*;
    let d = i.dpad();
    [
        (Triangle, i.triangle(), "△"),
        (Circle, i.circle(), "○"),
        (Cross, i.cross(), "×"),
        (Square, i.square(), "□"),
        (Up, matches!(d, 7 | 0 | 1), "↑"),
        (Right, matches!(d, 1..=3), "→"),
        (Down, matches!(d, 3..=5), "↓"),
        (Left, matches!(d, 5..=7), "←"),
        (L1, i.l1(), "L1"),
        (R1, i.r1(), "R1"),
        (L2, i.l2 > 0 || i.buttons[1] & 4 != 0, "L2"),
        (R2, i.r2 > 0 || i.buttons[1] & 8 != 0, "R2"),
        (L3, i.l3(), "L3"),
        (R3, i.r3(), "R3"),
        (Home, i.ps(), "PS"),
        (Mute, i.mute(), "Микрофон"),
        (Create, i.create(), "Create"),
        (Options, i.options(), "Options"),
        (Touch, i.touchpad(), "Тачпад"),
    ]
}

pub fn pressed(i: &InputState) -> String {
    let down = buttons(i)
        .into_iter()
        .filter_map(|(_, active, name)| active.then_some(name))
        .collect::<Vec<_>>();
    down.join(if down.len() > 8 { "  " } else { "   +   " })
}

pub fn axes(x: u8, y: u8) -> Vec2 {
    let v = Vec2::new(x as f32 - 127.5, y as f32 - 127.5) / 127.5;
    let len = v.length();
    // Reject centre jitter only for the model. Readouts keep the raw values.
    if len < 0.035 {
        Vec2::ZERO
    } else {
        v / len.max(1.)
    }
}

pub fn visual_change(a: Option<&InputState>, b: Option<&InputState>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            a.buttons[..3] != b.buttons[..3]
                || a.l2 != b.l2
                || a.r2 != b.r2
                || axes(a.lx, a.ly) != axes(b.lx, b.ly)
                || axes(a.rx, a.ry) != axes(b.rx, b.ry)
                || a.touch
                    .iter()
                    .zip(b.touch)
                    .any(|(l, r)| l.active != r.active || (l.active && (l.x, l.y) != (r.x, r.y)))
        }
        (None, None) => false,
        _ => true,
    }
}

fn pivot(center: Vec3, rotation: Mat4) -> Mat4 {
    Mat4::from_translation(center) * rotation * Mat4::from_translation(-center)
}

#[derive(PartialEq)]
struct Pose {
    joints: [[f32; 16]; COUNT],
    highlights: [[f32; 4]; COUNT],
    haptics: [u8; 2],
    shell: [u8; 3],
    light: [u8; 3],
    leds: u8,
    angles: [f32; 2],
}

impl Pose {
    fn new(input: &InputState, style: Appearance, angles: [f32; 2]) -> Self {
        use Part::*;
        let mut pose = Self {
            joints: [Mat4::IDENTITY.to_cols_array(); COUNT],
            highlights: [[0.; 4]; COUNT],
            haptics: style.haptics.map(|v| (v * 32.).clamp(0., 32.) as u8),
            shell: ShellTheme::ALL[style.theme.0].1,
            light: style.light,
            leds: style.leds,
            angles,
        };
        for (part, down, _) in buttons(input) {
            let mut color = match part {
                Triangle => MINT,
                Circle => [1., 0.19, 0.24],
                Square => [0.88, 0.24, 0.72],
                Mute => [1., 0.48, 0.04],
                _ => VIOLET,
            };
            let mut intensity = if down { 1. } else { 0. };
            let depth = if down { 1. } else { 0. };
            let transform = match part {
                L3 | R3 => {
                    let (x, y, side) = if matches!(part, L3) {
                        (input.lx, input.ly, -1.)
                    } else {
                        (input.rx, input.ry, 1.)
                    };
                    let v = axes(x, y);
                    let axis = vec3(-v.y, v.x, 0.);
                    let tilt = if axis.length_squared() > 0. {
                        Mat4::from_axis_angle(axis.normalize(), 0.255 * v.length())
                    } else {
                        Mat4::IDENTITY
                    };
                    // The stick pivots about the centre of its spherical base.
                    pivot(vec3(side * 136.59, 325.55, 7.), tilt)
                        * Mat4::from_translation(-Vec3::Z * depth * 8.)
                }
                L1 | R1 => Mat4::from_translation(Vec3::Y * depth * 9.),
                L2 | R2 => {
                    let value = if matches!(part, L2) {
                        input.l2
                    } else {
                        input.r2
                    } as f32
                        / 255.;
                    intensity = if down { 0.32 + 0.68 * value } else { 0. };
                    pivot(vec3(0., 67., -41.), Mat4::from_rotation_x(value * 0.36))
                }
                Touch => {
                    intensity *= 0.72;
                    color = [0.65, 0.40, 1.];
                    Mat4::from_translation(-Vec3::Z * depth * 6.)
                }
                Mute | Home => Mat4::from_translation(-Vec3::Z * depth * 4.),
                _ => Mat4::from_translation(-Vec3::Z * depth * 5.),
            };
            pose.joints[part as usize] = transform.to_cols_array();
            pose.highlights[part as usize] = [color[0], color[1], color[2], intensity];
        }
        for (idx, part) in [Finger1, Finger2].into_iter().enumerate() {
            let t = input.touch[idx];
            let u = (t.x as f32 / 1920.).clamp(0., 1.) - 0.5;
            let v = (t.y as f32 / 1080.).clamp(0., 1.) - 0.5;
            let pos = if t.active {
                vec3(
                    u * (278. - 38. * v),
                    148. + v * 129.,
                    if input.touchpad() { 81. } else { 87. },
                )
            } else {
                vec3(0., 0., -1800.)
            };
            pose.joints[part as usize] = Mat4::from_translation(pos).to_cols_array();
            pose.highlights[part as usize] = if idx == 0 {
                [0.51, 0.16, 1., 1.]
            } else {
                [0.02, 0.85, 0.56, 1.]
            };
        }
        pose
    }
}

#[derive(Clone, Copy)]
pub struct Appearance {
    pub theme: ShellTheme,
    pub light: [u8; 3],
    pub leds: u8,
    pub haptics: [f32; 2],
}

const FRONT: [f32; 2] = [0., -0.14];
pub struct ControllerView {
    pub(super) angles: [f32; 2],
    renderer: Option<Result<render::Renderer, String>>,
}

impl Default for ControllerView {
    fn default() -> Self {
        Self {
            angles: FRONT,
            renderer: None,
        }
    }
}

impl ControllerView {
    pub fn reset(&mut self) {
        self.angles = FRONT;
    }

    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        frame: &mut eframe::Frame,
        rect: Rect,
        input: &InputState,
        style: Appearance,
    ) {
        let response = ui
            .interact(rect, ui.id().with("orbit"), egui::Sense::click_and_drag())
            .on_hover_and_drag_cursor(egui::CursorIcon::Grab);
        if response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let d = response.drag_delta() * 4.1 / rect.width();
            self.angles[0] = (self.angles[0] + d.x) % TAU;
            self.angles[1] = (self.angles[1] - d.y).clamp(-1.48, 1.48);
        }
        if response.double_clicked() {
            self.reset();
        }
        let pose = Pose::new(input, style, self.angles);
        let renderer = self
            .renderer
            .get_or_insert_with(|| render::Renderer::new(frame));
        if let Ok(r) = renderer {
            let size = rect.size() * ui.ctx().pixels_per_point();
            match r.draw(frame.gl().unwrap(), pose, vec2(size.x, size.y)) {
                Ok(id) => {
                    ui.painter().image(
                        id,
                        rect,
                        Rect::from_min_max(egui::pos2(0., 1.), egui::pos2(1., 0.)),
                        Color32::WHITE,
                    );
                    return;
                }
                Err(message) => {
                    r.destroy(frame.gl().unwrap());
                    *renderer = Err(message);
                }
            }
        }
        if let Err(message) = renderer {
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect.shrink(30.)), |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(rect.height() * 0.32);
                    ui.heading("Не удалось открыть 3D-вид");
                    ui.label("Проверьте драйвер видеокарты и поддержку OpenGL 3.3.");
                    ui.small(message.as_str());
                });
            });
        }
    }

    pub fn destroy(&mut self, gl: &eframe::glow::Context) {
        if let Some(Ok(mut r)) = self.renderer.take() {
            r.destroy(gl);
        }
    }
}

pub fn neutral() -> InputState {
    InputState {
        lx: 128,
        ly: 128,
        rx: 128,
        ry: 128,
        buttons: [8, 0, 0, 0],
        ..Default::default()
    }
}

// Only feeds the monitor. No reports are sent to Bluetooth or virtual USB.
pub fn demo(seconds: f32) -> InputState {
    let t = seconds * 2.15;
    let axis = |v: f32| (127.5 + v * 124.) as u8;
    let mut i = InputState {
        lx: axis(t.cos()),
        ly: axis(t.sin()),
        rx: axis((t * 1.35).sin()),
        ry: axis((t * 1.35).cos()),
        l2: (t.sin().max(0.) * 255.) as u8,
        r2: ((-t.sin()).max(0.) * 255.) as u8,
        gyro: [(t.cos() * 160.) as i16, (t.sin() * 180.) as i16, 75],
        ..neutral()
    };
    let step = (seconds * 2.) as u32 % 16;
    match step {
        0..=3 => i.buttons[0] |= 1 << (4 + step),
        4..=7 => i.buttons[0] = ((step - 4) * 2 + 1) as u8,
        8..=11 => i.buttons[1] |= [1, 2, 64, 128][step as usize - 8],
        12..=14 => {
            i.touch[0].active = true;
            i.touch[0].x = (960. + t.cos() * 780.) as u16;
            i.touch[0].y = (540. + t.sin() * 440.) as u16;
            if step == 14 {
                i.buttons[2] = 2;
            }
        }
        _ => i.buttons[2] = 1,
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;
    use ds_proto::input::{parse_0x31, TouchPoint};

    fn pose(input: &InputState) -> Pose {
        Pose::new(
            input,
            Appearance {
                theme: ShellTheme(0),
                light: [165, 40, 255],
                leds: 4,
                haptics: [0.; 2],
            },
            FRONT,
        )
    }

    fn transform(pose: &Pose, part: Part, point: Vec3) -> Vec3 {
        Mat4::from_cols_array(&pose.joints[part as usize]).transform_point3(point)
    }

    #[test]
    fn center_noise_and_gyro_do_not_invalidate_render() {
        let i = neutral();
        let jitter = InputState {
            lx: 128,
            ly: 125,
            rx: 129,
            ry: 130,
            gyro: [7, 16, -4],
            ..i
        };
        assert!(!visual_change(Some(&i), Some(&jitter)));
        assert!(pose(&i) == pose(&jitter));
        assert!(visual_change(Some(&jitter), None));
        assert!(pressed(&i).is_empty());
    }

    #[test]
    fn both_sticks_tilt_in_report_direction_and_click_independently() {
        let i = InputState {
            lx: 255,
            ly: 0,
            rx: 0,
            ry: 255,
            ..neutral()
        };
        let moved = pose(&i);
        let left = vec3(-138., 325., 140.);
        let right = vec3(138., 325., 140.);
        let a = transform(&moved, Part::L3, left);
        let b = transform(&moved, Part::R3, right);
        assert!(a.x > left.x + 20. && a.y < left.y - 20.);
        assert!(b.x < right.x - 20. && b.y > right.y + 20.);
        let clicked = pose(&InputState {
            buttons: [8, 64, 0, 0],
            ..i
        });
        assert!(transform(&clicked, Part::L3, left).z < a.z - 6.);
        assert_eq!(transform(&clicked, Part::R3, right), b);
        assert!(axes(0, 0).length() <= 1.);
    }

    #[test]
    fn stick_skirts_stay_under_the_bezels_at_full_tilt() {
        let mesh = model::Mesh::load().unwrap();
        let moved = pose(&InputState {
            lx: 255,
            rx: 0,
            buttons: [8, 0xc0, 0, 0],
            ..neutral()
        });
        for (part, side) in [(Part::L3, -1.), (Part::R3, 1.)] {
            let center = vec2(side * 136.59, 325.55);
            let mut skirt = 0;
            for v in mesh.vertices().as_chunks::<{ model::STRIDE }>().0 {
                if v[20] != part as u8 {
                    continue;
                }
                let coord =
                    |k: usize| i16::from_le_bytes([v[k], v[k + 1]]) as f32 * (430. / 32767.);
                let point = vec3(coord(0), 325. - coord(2), coord(4) - 42.);
                if point.z < 65. {
                    // The aperture has radius 50.8. The entire moving edge
                    // must remain hidden behind the fixed ring, even on click.
                    let edge = transform(&moved, part, point);
                    assert!(edge.truncate().distance(center) > 51.);
                    skirt += 1;
                }
            }
            assert!(skirt >= 32);
        }
    }

    #[test]
    fn bt_report_maps_diagonals_face_keys_and_system_buttons() {
        use Part::*;
        let mut r = [0_u8; 78];
        r[0] = 0x31;
        r[2..6].fill(128);
        r[9] = 0b0010_0111;
        r[10] = 0b0011_0011;
        r[11] = 0b0000_0111;
        r[34] = 0x80;
        r[38] = 0x80;
        let i = parse_0x31(&r).unwrap();
        let p = pose(&i);
        for id in [Up, Left, Cross, L1, R1, Create, Options, Home, Mute, Touch] {
            assert_ne!(p.joints[id as usize], Mat4::IDENTITY.to_cols_array());
            assert!(p.highlights[id as usize][3] > 0.);
        }
        for id in [Down, Right, Circle, Square, Triangle, L2, R2] {
            assert_eq!(p.highlights[id as usize][3], 0.);
        }
        for d in 0..=8 {
            let count = buttons(&InputState {
                buttons: [d, 0, 0, 0],
                ..neutral()
            })
            .into_iter()
            .filter(|(_, active, _)| *active)
            .count();
            assert_eq!(count, if d == 8 { 0 } else { 1 + (d % 2) as usize });
        }
    }

    #[test]
    fn analog_triggers_rotate_around_hinge() {
        let p = pose(&InputState {
            l2: 127,
            r2: 255,
            ..neutral()
        });
        let hinge = vec3(0., 67., -41.);
        let tip = vec3(0., 39., -124.);
        assert!((transform(&p, Part::R2, hinge) - hinge).length() < 0.001);
        let half = transform(&p, Part::L2, tip);
        let full = transform(&p, Part::R2, tip);
        assert!(half.y > tip.y + 12. && full.y > half.y + 12.);
    }

    #[test]
    fn two_contacts_follow_touchpad_click() {
        let mut i = neutral();
        i.touch = [
            TouchPoint {
                active: true,
                id: 0,
                x: 0,
                y: 0,
            },
            TouchPoint {
                active: true,
                id: 1,
                x: 1920,
                y: 1080,
            },
        ];
        let normal = pose(&i);
        i.buttons[2] = 2;
        let pushed = pose(&i);
        let first = transform(&pushed, Part::Finger1, Vec3::ZERO);
        let last = transform(&pushed, Part::Finger2, Vec3::ZERO);
        assert!(first.x < 0. && last.x > 0. && first.y < last.y);
        assert_eq!(
            first.z,
            transform(&normal, Part::Finger1, Vec3::ZERO).z - 6.
        );
    }
}
