#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, Color32, RichText, Rounding, Sense, Stroke, Vec2};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const USBIP_INSTALLER: &[u8] = include_bytes!("../assets/USBip-x64.exe");
const HIDHIDE_INSTALLER: &[u8] = include_bytes!("../assets/HidHide-x64.exe");
const DS_UI_EXE: &[u8] = include_bytes!("../../../target/release/ds-ui.exe");

const USBIP_EXE_PATH: &str = r"C:\Program Files\USBip\usbip.exe";
const HIDHIDE_CLI_PATH: &str = r"C:\Program Files\Nefarius Software Solutions\HidHide\x64\HidHideCLI.exe";
const INSTALL_DIR: &str = r"C:\Program Files\DualSense Bridge";
const INSTALLED_APP_PATH: &str = r"C:\Program Files\DualSense Bridge\ds-ui.exe";

const PS_BLUE: Color32 = Color32::from_rgb(0, 118, 245);
const BG_CANVAS: Color32 = Color32::from_rgb(10, 12, 17);
const BG_SURFACE: Color32 = Color32::from_rgb(19, 23, 32);
const BG_INSET: Color32 = Color32::from_rgb(14, 17, 23);
const BORDER: Color32 = Color32::from_rgb(34, 40, 54);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(238, 242, 248);
const TEXT_MUTED: Color32 = Color32::from_rgb(138, 148, 168);
const GREEN_OK: Color32 = Color32::from_rgb(52, 208, 122);
const AMBER_WARN: Color32 = Color32::from_rgb(245, 173, 52);
const RED_ERR: Color32 = Color32::from_rgb(238, 86, 86);

#[derive(Clone, Copy, PartialEq, Eq)]
enum StepState {
    Pending,
    SkippedAlreadyInstalled,
    Running,
    Done,
    DoneRebootRecommended,
    Failed,
}

impl StepState {
    fn badge(self) -> (&'static str, Color32) {
        match self {
            StepState::Pending => ("Ожидает", TEXT_MUTED),
            StepState::SkippedAlreadyInstalled => ("Уже установлен", GREEN_OK),
            StepState::Running => ("Установка...", PS_BLUE),
            StepState::Done => ("Готово", GREEN_OK),
            StepState::DoneRebootRecommended => ("Готово (нужен ребут)", AMBER_WARN),
            StepState::Failed => ("Ошибка", RED_ERR),
        }
    }
}

#[derive(Clone)]
struct InstallProgress {
    running: bool,
    finished: bool,
    needs_reboot: bool,
    usbip: StepState,
    hidhide: StepState,
    app: StepState,
    shortcuts: StepState,
    status_line: String,
    error: Option<String>,
}

impl InstallProgress {
    fn detect_initial() -> Self {
        let has_usbip = Path::new(USBIP_EXE_PATH).exists();
        let has_hidhide = Path::new(HIDHIDE_CLI_PATH).exists();
        Self {
            running: false,
            finished: false,
            needs_reboot: false,
            usbip: if has_usbip {
                StepState::SkippedAlreadyInstalled
            } else {
                StepState::Pending
            },
            hidhide: if has_hidhide {
                StepState::SkippedAlreadyInstalled
            } else {
                StepState::Pending
            },
            app: StepState::Pending,
            shortcuts: StepState::Pending,
            status_line: "Готово к установке DualSense Bridge и необходимых драйверов.".into(),
            error: None,
        }
    }
}

struct SetupApp {
    state: Arc<Mutex<InstallProgress>>,
    install_usbip: bool,
    install_hidhide: bool,
    create_desktop_shortcut: bool,
}

impl SetupApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(10.0, 8.0);
        style.spacing.button_padding = Vec2::new(14.0, 8.0);
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BG_CANVAS;
        style.visuals.window_fill = BG_SURFACE;
        style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(28, 33, 45);
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        style.visuals.widgets.inactive.rounding = Rounding::same(8.0);
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(38, 45, 62);
        style.visuals.widgets.hovered.rounding = Rounding::same(8.0);
        style.visuals.selection.bg_fill = PS_BLUE;
        cc.egui_ctx.set_style(style);

        let initial = InstallProgress::detect_initial();
        let need_usbip = initial.usbip == StepState::Pending;
        let need_hidhide = initial.hidhide == StepState::Pending;

        Self {
            state: Arc::new(Mutex::new(initial)),
            install_usbip: need_usbip,
            install_hidhide: need_hidhide,
            create_desktop_shortcut: true,
        }
    }

    fn start_install(&self) {
        let state = self.state.clone();
        let do_usbip = self.install_usbip;
        let do_hidhide = self.install_hidhide;
        let do_desktop = self.create_desktop_shortcut;

        {
            let mut s = state.lock().unwrap();
            if s.running {
                return;
            }
            s.running = true;
            s.finished = false;
            s.error = None;
            s.needs_reboot = false;
            s.status_line = "Подготовка временных файлов...".into();
        }

        std::thread::spawn(move || {
            let res = run_install_pipeline(&state, do_usbip, do_hidhide, do_desktop);
            let mut s = state.lock().unwrap();
            s.running = false;
            match res {
                Ok(()) => {
                    s.finished = true;
                    s.status_line = if s.needs_reboot {
                        "Установка завершена! Перезагрузите ПК для активации драйвера HidHide.".into()
                    } else {
                        "Установка полностью завершена!".into()
                    };
                }
                Err(e) => {
                    s.error = Some(e);
                    s.status_line = "Установка прервана с ошибкой.".into();
                }
            }
        });
    }
}

impl eframe::App for SetupApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(80));
        let snap = self.state.lock().unwrap().clone();

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG_CANVAS).inner_margin(22.0))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("DualSense Bridge")
                        .size(22.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("Автономный установщик (приложение + драйверы)")
                        .size(13.0)
                        .color(PS_BLUE),
                );

                ui.add_space(16.0);

                egui::Frame::none()
                    .fill(BG_SURFACE)
                    .rounding(Rounding::same(12.0))
                    .inner_margin(16.0)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("Компоненты установки")
                                .size(14.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(10.0);

                        component_row(
                            ui,
                            &mut self.install_usbip,
                            !snap.running && !snap.finished,
                            "Виртуальный USB (usbip-win2 v0.9.8.1)",
                            "Обязателен для эмуляции проводного DualSense",
                            snap.usbip,
                        );
                        ui.add_space(8.0);

                        component_row(
                            ui,
                            &mut self.install_hidhide,
                            !snap.running && !snap.finished,
                            "HidHide (v1.5.230)",
                            "Скрывает Bluetooth-пад от игр (без двойного ввода)",
                            snap.hidhide,
                        );
                        ui.add_space(8.0);

                        let mut always_true = true;
                        component_row(
                            ui,
                            &mut always_true,
                            false,
                            "DualSense Bridge (ds-ui.exe)",
                            INSTALL_DIR,
                            snap.app,
                        );
                        ui.add_space(8.0);

                        component_row(
                            ui,
                            &mut self.create_desktop_shortcut,
                            !snap.running && !snap.finished,
                            "Ярлыки (Рабочий стол и меню «Пуск»)",
                            "Быстрый запуск приложения",
                            snap.shortcuts,
                        );
                    });

                ui.add_space(14.0);

                // Строка статуса
                egui::Frame::none()
                    .fill(BG_INSET)
                    .rounding(Rounding::same(8.0))
                    .inner_margin(10.0)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if let Some(err) = &snap.error {
                            ui.colored_label(RED_ERR, format!("Ошибка: {err}"));
                        } else if snap.needs_reboot && snap.finished {
                            ui.colored_label(AMBER_WARN, &snap.status_line);
                        } else if snap.finished {
                            ui.colored_label(GREEN_OK, &snap.status_line);
                        } else {
                            ui.label(RichText::new(&snap.status_line).color(TEXT_MUTED));
                        }
                    });

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        if snap.finished {
                            let launch = egui::Button::new(
                                RichText::new("Запустить DualSense Bridge")
                                    .color(Color32::WHITE)
                                    .strong(),
                            )
                            .fill(PS_BLUE)
                            .stroke(Stroke::NONE)
                            .rounding(Rounding::same(8.0));
                            if ui.add(launch).clicked() {
                                let _ = Command::new(INSTALLED_APP_PATH).spawn();
                                std::process::exit(0);
                            }
                            if ui.button("Закрыть").clicked() {
                                std::process::exit(0);
                            }
                        } else {
                            ui.add_enabled_ui(!snap.running, |ui| {
                                let btn = egui::Button::new(
                                    RichText::new(if snap.running {
                                        "Идёт установка..."
                                    } else {
                                        "Установить всё"
                                    })
                                    .color(Color32::WHITE)
                                    .strong(),
                                )
                                .fill(PS_BLUE)
                                .stroke(Stroke::NONE)
                                .rounding(Rounding::same(8.0));
                                if ui.add(btn).clicked() {
                                    self.start_install();
                                }
                            });
                        }
                    });
                });
            });
    }
}

fn component_row(
    ui: &mut egui::Ui,
    checked: &mut bool,
    editable: bool,
    title: &str,
    desc: &str,
    state: StepState,
) {
    ui.horizontal(|ui| {
        ui.add_enabled_ui(editable, |ui| {
            ui.checkbox(checked, "");
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(title).strong().color(TEXT_PRIMARY));
            ui.label(RichText::new(desc).size(11.5).color(TEXT_MUTED));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (txt, col) = state.badge();
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 3.8, col);
            ui.label(RichText::new(txt).size(12.0).color(col));
        });
    });
}

fn run_install_pipeline(
    state: &Arc<Mutex<InstallProgress>>,
    do_usbip: bool,
    do_hidhide: bool,
    do_desktop: bool,
) -> Result<(), String> {
    let tmp_dir = std::env::temp_dir().join("dualsense_bridge_setup");
    std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("temp dir: {e}"))?;

    // 1. usbip-win2 (Inno Setup)
    if do_usbip {
        {
            let mut s = state.lock().unwrap();
            s.usbip = StepState::Running;
            s.status_line = "Установка драйвера usbip-win2...".into();
        }
        let installer = tmp_dir.join("USBip-x64.exe");
        std::fs::write(&installer, USBIP_INSTALLER).map_err(|e| format!("запись usbip: {e}"))?;
        let status = Command::new(&installer)
            .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .status()
            .map_err(|e| format!("запуск usbip: {e}"))?;
        let _ = std::fs::remove_file(&installer);

        if !status.success() {
            state.lock().unwrap().usbip = StepState::Failed;
            return Err(format!("usbip-win2 завершился с кодом {}", status));
        }
        state.lock().unwrap().usbip = StepState::Done;
    }

    // 2. HidHide
    if do_hidhide {
        {
            let mut s = state.lock().unwrap();
            s.hidhide = StepState::Running;
            s.status_line = "Установка драйвера HidHide...".into();
        }
        let installer = tmp_dir.join("HidHide-x64.exe");
        std::fs::write(&installer, HIDHIDE_INSTALLER).map_err(|e| format!("запись HidHide: {e}"))?;

        let code = run_hidhide_installer(&installer)?;
        let _ = std::fs::remove_file(&installer);

        let mut s = state.lock().unwrap();
        if code == 3010 {
            s.needs_reboot = true;
            s.hidhide = StepState::DoneRebootRecommended;
        } else {
            s.hidhide = StepState::Done;
        }
    }

    // 3. Копирование ds-ui.exe в Program Files
    {
        let mut s = state.lock().unwrap();
        s.app = StepState::Running;
        s.status_line = "Копирование DualSense Bridge...".into();
    }
    // Killing all ds-ui processes also kills the helper restoring HidHide.
    // Let Windows protect a running installation and leave portable copies alone.
    std::fs::create_dir_all(INSTALL_DIR).map_err(|e| format!("создание папки {INSTALL_DIR}: {e}"))?;
    std::fs::write(INSTALLED_APP_PATH, DS_UI_EXE)
        .map_err(|e| format!("Закройте DualSense Bridge и повторите установку. Не удалось записать {INSTALLED_APP_PATH}: {e}"))?;
    state.lock().unwrap().app = StepState::Done;

    // 4. Ярлыки
    {
        let mut s = state.lock().unwrap();
        s.shortcuts = StepState::Running;
        s.status_line = "Создание ярлыков...".into();
    }
    create_shortcuts(do_desktop)?;
    state.lock().unwrap().shortcuts = StepState::Done;

    let _ = std::fs::remove_dir_all(&tmp_dir);
    Ok(())
}

fn run_hidhide_installer(path: &PathBuf) -> Result<i32, String> {
    for args in [
        &["/quiet", "/norestart"][..],
        &["/exenoui", "/qn", "/norestart"][..],
        &[][..],
    ] {
        let st = Command::new(path)
            .args(args)
            .status()
            .map_err(|e| format!("запуск HidHide: {e}"))?;
        let code = st.code().unwrap_or(-1);
        if code == 0 || code == 3010 {
            return Ok(code);
        }
    }
    Err("Не удалось установить HidHide".into())
}

fn create_shortcuts(desktop: bool) -> Result<(), String> {
    let mut targets = vec![r"$env:ProgramData\Microsoft\Windows\Start Menu\Programs\DualSense Bridge.lnk".to_string()];
    if desktop {
        targets.push(r"$env:PUBLIC\Desktop\DualSense Bridge.lnk".to_string());
    }

    let mut script = String::from("$ws = New-Object -ComObject WScript.Shell;\n");
    for lnk in targets {
        script.push_str(&format!(
            "$s = $ws.CreateShortcut(\"{lnk}\");\n\
             $s.TargetPath = \"{INSTALLED_APP_PATH}\";\n\
             $s.WorkingDirectory = \"{INSTALL_DIR}\";\n\
             $s.Description = \"DualSense BT -> Virtual USB Bridge\";\n\
             $s.Save();\n"
        ));
    }

    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("создание ярлыков: {e}"))?;
    if !out.status.success() {
        return Err("PowerShell не смог создать ярлыки".into());
    }
    Ok(())
}

fn is_elevated() -> bool {
    Command::new("net")
        .arg("session")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn relaunch_as_admin() {
    if let Ok(exe) = std::env::current_exe() {
        let exe_str = exe.to_string_lossy().replace('\'', "''");
        let cmd = format!("Start-Process -FilePath '{exe_str}' -Verb RunAs");
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-Command", &cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

fn main() -> eframe::Result<()> {
    if !is_elevated() {
        relaunch_as_admin();
        return Ok(());
    }

    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([540.0, 460.0])
            .with_resizable(false)
            .with_title("DualSense Bridge — Установка"),
        ..Default::default()
    };
    eframe::run_native(
        "DualSense Bridge Setup",
        opts,
        Box::new(|cc| Ok(Box::new(SetupApp::new(cc)))),
    )
}
