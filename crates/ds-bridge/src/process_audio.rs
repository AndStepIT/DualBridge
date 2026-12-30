//! WASAPI process loopback. Persist the executable path, never a reusable PID.
use anyhow::{ensure, Context, Result};
use std::mem::{size_of, ManuallyDrop};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;
use windows::core::{implement, Interface, HRESULT, PROPVARIANT, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VT_BLOB;

struct Session {
    path: PathBuf,
    pid: u32,
    active: bool,
}

fn select_pid(target: &Path, sessions: &[Session]) -> Option<u32> {
    let target = target.to_string_lossy().to_lowercase();
    sessions
        .iter()
        .filter(|s| s.path.to_string_lossy().to_lowercase() == target)
        .max_by_key(|s| s.active)
        .map(|s| s.pid)
}

pub(super) struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl Process {
    fn path(&self) -> Result<PathBuf> {
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                self.0,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut len,
            )?;
        }
        Ok(String::from_utf16(&path[..len as usize])?.into())
    }

    pub fn running(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }
}

fn session_info(control: IAudioSessionControl) -> Result<Session> {
    unsafe {
        let pid = control.cast::<IAudioSessionControl2>()?.GetProcessId()?;
        ensure!(pid != 0 && pid != std::process::id(), "Системный сеанс");
        let process = Process(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
        Ok(Session {
            pid,
            path: process.path()?,
            active: control.GetState()? == AudioSessionStateActive,
        })
    }
}

fn sessions() -> Result<Vec<Session>> {
    let mut result = Vec::new();
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let outputs = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..outputs.GetCount()? {
            // Endpoints and sessions can disappear during enumeration.
            let Ok(sessions) = outputs
                .Item(i)
                .and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
                .and_then(|m| m.GetSessionEnumerator())
            else {
                continue;
            };
            for j in 0..sessions.GetCount().unwrap_or_default() {
                if let Some(s) = sessions
                    .GetSession(j)
                    .ok()
                    .and_then(|c| session_info(c).ok())
                {
                    result.push(s);
                }
            }
        }
    }
    Ok(result)
}

/// Run on a background thread so enumerating endpoints never stalls rendering or capture.
pub fn audio_apps() -> Result<Vec<PathBuf>> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let found = sessions();
    unsafe { CoUninitialize() };
    let mut paths: Vec<_> = found?.into_iter().map(|s| s.path).collect();
    paths.sort_by_cached_key(|path| {
        (
            path.file_name().unwrap_or_default().to_ascii_lowercase(),
            path.clone(),
        )
    });
    paths.dedup();
    Ok(paths)
}

/// Only signal readiness in the COM callback. Retrieve and use the audio client
/// on the capture thread, without passing raw COM pointers between threads.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activation {
    done: mpsc::Sender<()>,
    // Keep the borrowed blob alive if the caller times out before Windows
    // releases the callback.
    _params: Box<AUDIOCLIENT_ACTIVATION_PARAMS>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for Activation_Impl {
    fn ActivateCompleted(
        &self,
        _: Option<&IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let _ = self.done.send(());
        Ok(())
    }
}

pub(super) fn open(target: &Path) -> Result<Option<(Process, IAudioClient)>> {
    let Some(pid) = select_pid(target, &sessions()?) else {
        return Ok(None);
    };
    unsafe {
        let process = Process(OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )?);
        // Check the path again on the handle we retain for the entire capture.
        if process.path()?.to_string_lossy().to_lowercase()
            != target.to_string_lossy().to_lowercase()
        {
            return Ok(None);
        }
        let mut params = Box::new(AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        });
        // VT_BLOB borrows the parameters owned by the completion handler.
        // PropVariantClear would try to CoTaskMemFree that borrowed pointer.
        let mut raw = *PROPVARIANT::new().as_raw();
        raw.Anonymous.Anonymous.vt = VT_BLOB.0;
        let blob = &mut raw.Anonymous.Anonymous.Anonymous.blob;
        blob.cbSize = size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32;
        blob.pBlobData = std::ptr::addr_of_mut!(*params).cast();
        let variant = ManuallyDrop::new(PROPVARIANT::from_raw(raw));
        let (tx, rx) = mpsc::channel();
        let handler: IActivateAudioInterfaceCompletionHandler = Activation {
            done: tx,
            _params: params,
        }
        .into();
        let op = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*variant),
            &handler,
        )
        .context("Захват приложения требует Windows 10 сборки 20348 или новее")?;
        rx.recv_timeout(Duration::from_secs(5))
            .context("Windows не ответила на запрос звука игры")?;
        let mut hr = HRESULT::default();
        let mut obj = None;
        op.GetActivateResult(&mut hr, &mut obj)?;
        hr.ok()
            .context("Windows не разрешила захват звука приложения")?;
        let client = obj
            .context("Нет аудиоклиента приложения")?
            .cast::<IAudioClient>()?;
        Ok(Some((process, client)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_game_never_matches_another_folder_or_launcher() {
        let target = Path::new(r"C:\Games\GTA5_Enhanced.exe");
        let apps = [
            Session {
                path: r"D:\Games\GTA5_Enhanced.exe".into(),
                pid: 3,
                active: true,
            },
            Session {
                path: r"C:\Games\GTA5_Enhanced_BE.exe".into(),
                pid: 5,
                active: true,
            },
        ];
        assert_eq!(select_pid(target, &apps), None);
        assert_eq!(select_pid(target, &[]), None);
    }

    #[test]
    fn resolves_the_active_session_again_on_game_restart() {
        let path = PathBuf::from(r"C:\Игры\GTA5_Enhanced.exe");
        let target = Path::new(r"c:\игры\GTA5_enhanced.EXE");
        let mut apps = vec![Session {
            path: path.clone(),
            pid: 21,
            active: false,
        }];
        assert_eq!(select_pid(target, &apps), Some(21));
        apps.push(Session {
            path,
            pid: 47,
            active: true,
        });
        assert_eq!(select_pid(target, &apps), Some(47));
    }
}
