//! Hide only the BT interface whose handles the bridge already holds. A small
//! child owns the change and reverts it on pipe EOF, even if the UI crashes.
use super::Shared;
use anyhow::{bail, ensure, Context, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::Duration;

const CLI: &str = r"C:\Program Files\Nefarius Software Solutions\HidHide\x64\HidHideCLI.exe";
const GUARD: &str = "--guard-bluetooth";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn instance(path: &str) -> Option<String> {
    let path = path.to_ascii_uppercase();
    let mut parts = path.strip_prefix(r"\\?\HID#")?.split('#');
    let device = parts.next()?;
    let serial = parts.next()?;
    let pid = device.strip_prefix("{00001124-0000-1000-8000-00805F9B34FB}_VID&0002054C_PID&")?;
    if !matches!(pid, "0CE6" | "0DF2")
        || serial.is_empty()
        || !serial.bytes().all(|b| b.is_ascii_hexdigit() || b == b'&')
    {
        return None;
    }
    Some(format!(r"HID\{device}\{serial}"))
}

#[derive(Debug, PartialEq)]
enum Plan {
    AlreadyHidden,
    Hide,
    EnableAndHide,
}

fn plan(state: &str, id: &str) -> Result<Plan> {
    ensure!(
        state.lines().any(|l| l == "--inv-off"),
        "Проверьте режим инверсии HidHide"
    );
    let mut devices = state.lines().filter_map(|l| l.strip_prefix("--dev-hide "));
    if state.lines().any(|l| l == "--cloak-on") {
        if devices.any(|d| d.trim_matches('"').eq_ignore_ascii_case(id)) {
            return Ok(Plan::AlreadyHidden);
        }
        return Ok(Plan::Hide);
    }
    ensure!(
        state.lines().any(|l| l == "--cloak-off") && devices.next().is_none(),
        "Включите HidHide вручную, чтобы проверить ранее скрытые устройства"
    );
    Ok(Plan::EnableAndHide)
}

fn cli(args: &[&str]) -> Result<String> {
    let out = Command::new(CLI)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .context("Не удалось запустить HidHideCLI. Проверьте установку HidHide")?;
    ensure!(
        out.status.success(),
        "HidHide занят или недоступен. Закройте окно HidHide"
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn guard(path: &str) -> Result<()> {
    let id = instance(path).context("Не удалось определить Bluetooth-интерфейс")?;
    let state = cli(&["--cloak-state", "--inv-state", "--dev-list"])?;
    let action = plan(&state, &id)?;
    let mut hide = vec!["--dev-hide", &id];
    let mut restore = vec!["--dev-unhide", &id];
    if action == Plan::EnableAndHide {
        hide.push("--cloak-on");
        restore.push("--cloak-off");
    }
    if action != Plan::AlreadyHidden {
        cli(&hide)?;
    }
    // Do not return early on a broken pipe. The parent may have exited
    // between starting the guard and receiving its acknowledgement.
    let status = if action == Plan::AlreadyHidden {
        "existing"
    } else {
        "hidden"
    };
    if writeln!(std::io::stdout(), "{status}").is_ok() {
        let _ = std::io::stdin().read(&mut [0]);
    }
    if action != Plan::AlreadyHidden {
        for _ in 0..10 {
            if cli(&restore).is_ok() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        cli(&restore)?;
    }
    Ok(())
}

/// Both executables enter this path before opening the UI, USB/IP or HID.
pub fn run_guard_if_requested() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(GUARD)) {
        return false;
    }
    if let Some(path) = args.next() {
        if let Err(e) = guard(&path.to_string_lossy()) {
            let _ = writeln!(std::io::stdout(), "{e}");
            std::process::exit(1);
        }
    }
    true
}

struct Session(Child);

impl Session {
    fn start(path: &str) -> Result<(Self, String)> {
        let mut child = Session(
            Command::new(std::env::current_exe()?)
                .args([GUARD, path])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let mut status = String::new();
        BufReader::new(child.0.stdout.take().unwrap()).read_line(&mut status)?;
        let label = match status.trim() {
            "hidden" => "Bluetooth скрыт до отключения виртуального USB",
            "existing" => "Bluetooth уже скрыт в HidHide",
            "" => bail!("Не удалось запустить помощник HidHide"),
            msg => bail!("{msg}"),
        };
        Ok((child, label.into()))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

fn should_hide(enabled: bool, connecting: bool, attached: bool) -> bool {
    enabled && (connecting || attached)
}

fn registered(apps: &str, exe: &str) -> bool {
    apps.lines()
        .filter_map(|s| s.strip_prefix("--app-reg "))
        .any(|s| s.trim_matches('"').eq_ignore_ascii_case(exe))
}

fn hidden_path(
    enabled: bool,
    current: Option<String>,
    previous: &Option<String>,
    can_reopen: bool,
) -> Option<String> {
    if !enabled {
        return None;
    }
    // Keep an already hidden pad hidden across a radio drop, so a game
    // cannot open the Bluetooth interface first when the pad returns.
    // A portable copy outside HidHide's allowlist must release it to reopen.
    if current.is_none() && can_reopen {
        return previous.clone();
    }
    current
}

pub(super) fn watch(sh: &Shared) {
    let mut session: Option<Session> = None;
    let mut previous = None;
    let mut can_reopen = false;
    while sh.running.load(Ordering::Relaxed) {
        let enabled = should_hide(
            sh.hide_bt.load(Ordering::Relaxed),
            sh.usb_connecting.load(Ordering::Acquire),
            sh.usb_attached.load(Ordering::Acquire),
        );
        let current = sh.pad.lock().unwrap().as_ref().map(|pad| pad.path.clone());
        let path = hidden_path(enabled, current, &previous, can_reopen);
        if path != previous {
            drop(session.take());
            let status = match &path {
                None => None,
                Some(path) => Some(
                    Session::start(path)
                        .map(|(guard, label)| {
                            session = Some(guard);
                            label
                        })
                        .map_err(|e| e.to_string()),
                ),
            };
            *sh.hide_status.lock().unwrap() = status;
            can_reopen = session.is_some()
                && std::env::current_exe().is_ok_and(|exe| {
                    cli(&["--app-list"]).is_ok_and(|apps| registered(&apps, &exe.to_string_lossy()))
                });
            previous = path;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_can_reuse_a_hidden_pad_only_from_the_registered_exe() {
        let apps = "--app-reg \"C:\\DualSense\\target\\release\\ds-ui.exe\"\r\n";
        assert!(registered(apps, r"C:\DualSense\target\release\DS-UI.exe"));
        assert!(!registered(apps, r"C:\Other\ds-ui.exe"));
        assert!(!registered("", r"C:\DualSense\target\release\ds-ui.exe"));
        let old = Some(String::from("bt-one"));
        assert_eq!(hidden_path(true, None, &old, true), old);
        assert_eq!(hidden_path(false, None, &old, true), None);
        assert_eq!(hidden_path(true, None, &old, false), None);
        let new = Some(String::from("bt-two"));
        assert_eq!(hidden_path(true, new.clone(), &old, true), new);
    }

    #[test]
    fn bluetooth_is_hidden_before_usb_enumeration_and_released_on_failure() {
        assert!(should_hide(true, true, false));
        assert!(should_hide(true, false, true));
        assert!(!should_hide(true, false, false));
        assert!(!should_hide(false, true, true));
    }

    const BT: &str =
        r"HID\{00001124-0000-1000-8000-00805F9B34FB}_VID&0002054C_PID&0CE6\9&A12&1&0000";

    #[test]
    fn only_the_physical_dualsense_can_be_hidden() {
        let path = r"\\?\hid#{00001124-0000-1000-8000-00805f9b34fb}_vid&0002054c_pid&0ce6#9&a12&1&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(instance(path).as_deref(), Some(BT));
        assert!(instance(&path.replace("0ce6", "0df2")).is_some());
        assert!(instance(&path.replace("054c", "0001")).is_none());
        assert!(instance(r"\\?\hid#vid_054c&pid_0ce6&mi_03#4&123&0&0000#{abc}").is_none());
    }

    #[test]
    fn restore_only_changes_owned_by_this_session() {
        let on = "--cloak-on\r\n--inv-off\r\n";
        assert_eq!(plan(on, BT).unwrap(), Plan::Hide);
        assert_eq!(
            plan(&format!("{on}--dev-hide \"{BT}\""), BT).unwrap(),
            Plan::AlreadyHidden
        );
        let off = "--cloak-off\n--inv-off\n";
        assert_eq!(plan(off, BT).unwrap(), Plan::EnableAndHide);
        assert!(plan(&format!("{off}--dev-hide \"other\""), BT).is_err());
        assert!(plan("--inv-on\n--cloak-on", BT).is_err());
        assert!(plan("", BT).is_err());
    }
}
