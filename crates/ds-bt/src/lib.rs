//! Windows HID-транспорт для DualSense (USB и Bluetooth).

use anyhow::{anyhow, bail, Context, Result};
use std::ffi::c_void;
use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;

#[derive(Debug, Clone)]
pub struct HidInfo {
    pub path: String,
    pub vid: u16,
    pub pid: u16,
    pub is_bt: bool,
    pub input_len: u16,
    pub output_len: u16,
    pub feature_len: u16,
    pub usage_page: u16,
    pub usage: u16,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_handle(path: &str, write: bool) -> Result<HANDLE> {
    let w = wide(path);
    let access = if write {
        (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0
    } else {
        0
    };
    unsafe {
        let h = CreateFileW(
            PCWSTR(w.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )?;
        Ok(h)
    }
}

fn query(handle: HANDLE) -> Option<(u16, u16, HIDP_CAPS)> {
    unsafe {
        let mut attr = HIDD_ATTRIBUTES {
            Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
            ..Default::default()
        };
        if !HidD_GetAttributes(handle, &mut attr).as_bool() {
            return None;
        }
        let mut pp = PHIDP_PREPARSED_DATA::default();
        if !HidD_GetPreparsedData(handle, &mut pp).as_bool() {
            return None;
        }
        let mut caps = HIDP_CAPS::default();
        let st = HidP_GetCaps(pp, &mut caps);
        let _ = HidD_FreePreparsedData(pp);
        if st != HIDP_STATUS_SUCCESS {
            return None;
        }
        Some((attr.VendorID, attr.ProductID, caps))
    }
}

/// Список всех HID-интерфейсов в системе (с фильтром по VID, если задан).
pub fn enumerate(vid_filter: Option<u16>) -> Result<Vec<HidInfo>> {
    let mut out = Vec::new();
    unsafe {
        let guid = HidD_GetHidGuid();
        let hdev = SetupDiGetClassDevsW(
            Some(&guid),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )?;
        let mut idx = 0u32;
        loop {
            let mut ifd = SP_DEVICE_INTERFACE_DATA {
                cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInterfaces(hdev, None, &guid, idx, &mut ifd).is_err() {
                break;
            }
            idx += 1;

            let mut required = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(hdev, &ifd, None, 0, Some(&mut required), None);
            if required == 0 {
                continue;
            }
            let mut buf = vec![0u8; required as usize];
            let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(hdev, &ifd, Some(detail), required, None, None).is_err() {
                continue;
            }
            let path_ptr = (*detail).DevicePath.as_ptr();
            let mut len = 0;
            while *path_ptr.add(len) != 0 {
                len += 1;
            }
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(path_ptr, len));

            let dbg = std::env::var_os("DSCTL_DEBUG").is_some();
            let h = match open_handle(&path, false) {
                Ok(h) => h,
                Err(e) => {
                    if dbg {
                        eprintln!("open fail {path}: {e}");
                    }
                    continue;
                }
            };
            let q = query(h);
            if dbg {
                eprintln!("{path} -> {:?}", q.as_ref().map(|x| (x.0, x.1)));
            }
            if let Some((vid, pid, caps)) = q {
                if vid_filter.map_or(true, |f| f == vid) {
                    let lower = path.to_ascii_lowercase();
                    out.push(HidInfo {
                        is_bt: lower.contains("bthenum") || lower.contains("{00001124"),
                        path,
                        vid,
                        pid,
                        input_len: caps.InputReportByteLength,
                        output_len: caps.OutputReportByteLength,
                        feature_len: caps.FeatureReportByteLength,
                        usage_page: caps.UsagePage,
                        usage: caps.Usage,
                    });
                }
            }
            let _ = CloseHandle(h);
        }
        let _ = SetupDiDestroyDeviceInfoList(hdev);
    }
    Ok(out)
}

/// Найти DualSense, по умолчанию Bluetooth-экземпляр.
pub fn find_dualsense(bt: bool) -> Result<HidInfo> {
    enumerate(Some(ds_proto::VID_SONY))?
        .into_iter()
        .find(|d| {
            (d.pid == ds_proto::PID_DUALSENSE || d.pid == ds_proto::PID_DUALSENSE_EDGE)
                && d.is_bt == bt
                && d.usage_page == 1
        })
        .ok_or_else(|| anyhow!("DualSense ({}) не найден", if bt { "Bluetooth" } else { "USB" }))
}

/// Описание одного HID-поля из preparsed data.
#[derive(Debug, Clone)]
pub struct FieldCaps {
    pub kind: &'static str,
    pub report_id: u8,
    pub usage_page: u16,
    pub usage: u16,
    pub bit_size: u16,
    pub count: u16,
    pub is_button: bool,
}

/// Собирает список полей Input/Output/Feature из preparsed data (для сверки с эталонным дескриптором).
pub fn field_caps(path: &str) -> Result<Vec<FieldCaps>> {
    let h = open_handle(path, false)?;
    let mut out = Vec::new();
    unsafe {
        let mut pp = PHIDP_PREPARSED_DATA::default();
        if !HidD_GetPreparsedData(h, &mut pp).as_bool() {
            bail!("HidD_GetPreparsedData");
        }
        let mut caps = HIDP_CAPS::default();
        let _ = HidP_GetCaps(pp, &mut caps);
        for (kind, rt) in [("input", HidP_Input), ("output", HidP_Output), ("feature", HidP_Feature)] {
            let nv = match rt {
                HidP_Input => caps.NumberInputValueCaps,
                HidP_Output => caps.NumberOutputValueCaps,
                _ => caps.NumberFeatureValueCaps,
            };
            if nv > 0 {
                let mut n = nv;
                let mut v = vec![HIDP_VALUE_CAPS::default(); nv as usize];
                if HidP_GetValueCaps(rt, v.as_mut_ptr(), &mut n, pp) == HIDP_STATUS_SUCCESS {
                    for c in v.iter().take(n as usize) {
                        let usage = if c.IsRange.as_bool() { c.Anonymous.Range.UsageMin } else { c.Anonymous.NotRange.Usage };
                        out.push(FieldCaps {
                            kind,
                            report_id: c.ReportID,
                            usage_page: c.UsagePage,
                            usage,
                            bit_size: c.BitSize,
                            count: c.ReportCount,
                            is_button: false,
                        });
                    }
                }
            }
            let nb = match rt {
                HidP_Input => caps.NumberInputButtonCaps,
                HidP_Output => caps.NumberOutputButtonCaps,
                _ => caps.NumberFeatureButtonCaps,
            };
            if nb > 0 {
                let mut n = nb;
                let mut v = vec![HIDP_BUTTON_CAPS::default(); nb as usize];
                if HidP_GetButtonCaps(rt, v.as_mut_ptr(), &mut n, pp) == HIDP_STATUS_SUCCESS {
                    for c in v.iter().take(n as usize) {
                        let usage = if c.IsRange.as_bool() { c.Anonymous.Range.UsageMin } else { c.Anonymous.NotRange.Usage };
                        out.push(FieldCaps {
                            kind,
                            report_id: c.ReportID,
                            usage_page: c.UsagePage,
                            usage,
                            bit_size: 1,
                            count: 0,
                            is_button: true,
                        });
                    }
                }
            }
        }
        let _ = HidD_FreePreparsedData(pp);
        let _ = CloseHandle(h);
    }
    Ok(out)
}

pub struct HidDevice {
    handle: HANDLE,
    pub info: HidInfo,
}

// Хэндл HID можно безопасно передавать между потоками; одновременные вызовы
// сериализуются ядром (синхронный файл), поэтому для параллелизма открывайте несколько хэндлов.
unsafe impl Send for HidDevice {}
unsafe impl Sync for HidDevice {}

impl Drop for HidDevice {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

impl HidDevice {
    pub fn open(info: &HidInfo) -> Result<Self> {
        let handle = open_handle(&info.path, true).context("не удалось открыть HID-устройство")?;
        Ok(Self { handle, info: info.clone() })
    }

    /// HidD_GetFeature; `id` — Report ID, возвращает буфер длиной `len` (с ID в [0]).
    pub fn get_feature(&self, id: u8, len: usize) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; len];
        buf[0] = id;
        let ok = unsafe { HidD_GetFeature(self.handle, buf.as_mut_ptr() as *mut c_void, len as u32) };
        if !ok.as_bool() {
            bail!("HidD_GetFeature(0x{id:02X}, {len}) не удался: {}", std::io::Error::last_os_error());
        }
        Ok(buf)
    }

    /// HidD_SetFeature.
    pub fn set_feature(&self, data: &[u8]) -> Result<()> {
        let ok = unsafe { HidD_SetFeature(self.handle, data.as_ptr() as *const c_void, data.len() as u32) };
        if !ok.as_bool() {
            bail!("HidD_SetFeature({} байт) не удался: {}", data.len(), std::io::Error::last_os_error());
        }
        Ok(())
    }

    /// WriteFile (interrupt-канал). Буфер дополняется нулями до `pad_to`, если задан.
    pub fn write(&self, data: &[u8], pad_to: Option<usize>) -> Result<usize> {
        let mut v = data.to_vec();
        if let Some(n) = pad_to {
            if v.len() < n {
                v.resize(n, 0);
            }
        }
        let mut written = 0u32;
        unsafe {
            WriteFile(self.handle, Some(&v), Some(&mut written), None)
                .map_err(|e| anyhow!("WriteFile({} байт) не удался: {e}", v.len()))?;
        }
        Ok(written as usize)
    }

    /// HidD_SetOutputReport (control-канал).
    pub fn set_output_report(&self, data: &[u8]) -> Result<()> {
        let ok = unsafe { HidD_SetOutputReport(self.handle, data.as_ptr() as *const c_void, data.len() as u32) };
        if !ok.as_bool() {
            bail!("HidD_SetOutputReport({} байт) не удался: {}", data.len(), std::io::Error::last_os_error());
        }
        Ok(())
    }

    /// Пытается получить сырой HID report descriptor (IOCTL_HID_GET_REPORT_DESCRIPTOR).
    pub fn report_descriptor(&self) -> Result<Vec<u8>> {
        use windows::Win32::System::IO::DeviceIoControl;
        const IOCTL_HID_GET_REPORT_DESCRIPTOR: u32 = 0x000B_0007;
        let mut buf = vec![0u8; 8192];
        let mut n = 0u32;
        unsafe {
            DeviceIoControl(
                self.handle,
                IOCTL_HID_GET_REPORT_DESCRIPTOR,
                None,
                0,
                Some(buf.as_mut_ptr() as *mut c_void),
                buf.len() as u32,
                Some(&mut n),
                None,
            )
            .map_err(|e| anyhow!("IOCTL_HID_GET_REPORT_DESCRIPTOR: {e}"))?;
        }
        buf.truncate(n as usize);
        Ok(buf)
    }

    /// Блокирующее чтение одного входного отчёта.
    pub fn read(&self, buf: &mut [u8]) -> Result<usize> {
        let mut n = 0u32;
        unsafe {
            ReadFile(self.handle, Some(buf), Some(&mut n), None).map_err(|e| anyhow!("ReadFile: {e}"))?;
        }
        Ok(n as usize)
    }
}
