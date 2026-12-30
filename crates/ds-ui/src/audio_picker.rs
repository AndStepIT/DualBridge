use super::{caption, egui, AMBER};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use windows_sys::Win32::UI::Controls::Dialogs::*;

type Apps = Result<Vec<PathBuf>, String>;

#[derive(Default)]
pub(super) struct AudioPicker {
    pending: Option<Receiver<Apps>>,
    apps: Option<Apps>,
}

fn label(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

impl AudioPicker {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        frame: &eframe::Frame,
        target: &mut Option<PathBuf>,
    ) -> Result<bool, String> {
        let previous = target.clone();
        let all = "Весь звук Windows";
        ui.horizontal_wrapped(|ui| -> Result<(), String> {
            ui.label("Источник");
            let width = (ui.available_width() - 150.).clamp(170., 340.);
            let combo = egui::ComboBox::from_id_salt("haptic_source")
                .width(width)
                .height(196.)
                .truncate()
                .selected_text(target.as_deref().map(label).unwrap_or_else(|| all.into()))
                .show_ui(ui, |ui| {
                    // egui remembers the popup's first layout. Reserve the rows
                    // before the asynchronous list replaces the loading label.
                    ui.set_min_height(196.);
                    ui.spacing_mut().item_spacing.y = 5.;
                    if self.pending.is_none() && self.apps.is_none() {
                        let (tx, rx) = mpsc::channel();
                        let ctx = ui.ctx().clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(ds_bridge::audio_apps().map_err(|e| e.to_string()));
                            ctx.request_repaint();
                        });
                        self.pending = Some(rx);
                    }
                    if let Some(Ok(result)) = self.pending.as_ref().map(Receiver::try_recv) {
                        self.apps = Some(result);
                        self.pending = None;
                    }
                    ui.selectable_value(target, None, all);
                    if let Some(selected) = previous.as_ref() {
                        ui.selectable_value(target, Some(selected.clone()), label(selected))
                            .on_hover_text(selected.display().to_string());
                    }
                    ui.separator();
                    match &self.apps {
                        None => caption(ui, "Поиск приложений…"),
                        Some(Err(message)) => {
                            ui.colored_label(AMBER, message);
                        }
                        Some(Ok(paths)) if paths.iter().all(|p| Some(p) == previous.as_ref()) => {
                            caption(ui, "Запустите игру или нажмите «Выбрать EXE…»")
                        }
                        Some(Ok(paths)) => {
                            caption(ui, "Приложения со звуком");
                            for path in paths.iter().filter(|p| Some(*p) != previous.as_ref()) {
                                ui.selectable_value(target, Some(path.clone()), label(path))
                                    .on_hover_text(path.display().to_string());
                            }
                        }
                    }
                });
            if combo.inner.is_none() {
                self.apps = None;
                self.pending = None;
            }
            if let Some(path) = target.as_ref() {
                combo.response.on_hover_text(path.display().to_string());
            }
            if ui.button("Выбрать EXE…").clicked() {
                if let Some(path) = browse(frame, target.as_deref())? {
                    *target = Some(path);
                }
            }
            Ok(())
        })
        .inner?;
        Ok(previous != *target)
    }
}

fn browse(frame: &eframe::Frame, current: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let owner = match frame.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(w)) => w.hwnd.get() as *mut _,
        _ => return Err("Не удалось открыть окно выбора игры".into()),
    };
    let mut buffer = vec![0u16; 32768];
    let filter: Vec<_> = "Приложения (*.exe)\0*.exe\0\0".encode_utf16().collect();
    let title: Vec<_> = "Выберите исполняемый файл игры\0".encode_utf16().collect();
    let folder = current
        .and_then(Path::parent)
        .map(Path::to_owned)
        .or_else(|| std::env::var_os("ProgramFiles").map(PathBuf::from));
    let initial: Vec<_> = folder
        .as_ref()
        .map(|p| p.to_string_lossy())
        .unwrap_or_default()
        .encode_utf16()
        .chain([0])
        .collect();
    let mut options = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: title.as_ptr(),
        lpstrInitialDir: initial.as_ptr(),
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    // The modal dialog borrows these buffers for the duration of this call only.
    unsafe {
        if GetOpenFileNameW(&mut options) == 0 {
            let code = CommDlgExtendedError();
            return if code == 0 {
                Ok(None)
            } else {
                Err(format!("Ошибка выбора файла ({code})"))
            };
        }
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let path = PathBuf::from(String::from_utf16_lossy(&buffer[..len]));
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return Err("Выберите файл с расширением .exe".into());
    }
    Ok(Some(path))
}
