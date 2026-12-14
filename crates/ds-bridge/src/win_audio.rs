//! Сохранение и восстановление устройства воспроизведения Windows по умолчанию.
//! Нужен, чтобы при появлении виртуального USB DualSense звук Windows не улетал на геймпад.

use anyhow::{anyhow, Result};
use std::ffi::c_void;
use windows::core::{GUID, HRESULT, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

/// Возвращает `(id, friendly_name)` текущего default render endpoint.
pub fn get_default_render_device() -> Result<(String, String)> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let id = dev.GetId()?.to_string()?;
        let store = dev.OpenPropertyStore(STGM_READ)?;
        let pv = store.GetValue(&PKEY_Device_FriendlyName)?;
        let name = PropVariantToStringAlloc(&pv)?.to_string()?;
        Ok((id, name))
    }
}

/// Находит первый активный render endpoint, не являющийся DualSense (fallback для восстановления).
pub fn find_non_dualsense_render() -> Result<(String, String)> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let col = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let n = col.GetCount()?;
        for i in 0..n {
            let dev = col.Item(i)?;
            let store = dev.OpenPropertyStore(STGM_READ)?;
            let pv = store.GetValue(&PKEY_Device_FriendlyName)?;
            let name = PropVariantToStringAlloc(&pv)?.to_string()?;
            if !name.contains("DualSense") {
                let id = dev.GetId()?.to_string()?;
                return Ok((id, name));
            }
        }
        Err(anyhow!("Другое аудиоустройство не найдено"))
    }
}

/// Устанавливает устройство воспроизведения по умолчанию для всех ролей (Console, Multimedia, Communications).
pub fn set_default_render_device(id: &str) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let unk: windows::core::IUnknown =
            CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)?;
        let mut raw: *mut c_void = std::ptr::null_mut();
        let hr = windows::core::Interface::query(&unk, &IID_IPOLICY_CONFIG, &mut raw);
        if hr.is_err() || raw.is_null() {
            return Err(anyhow!("IPolicyConfig query: {hr:?}"));
        }

        type SetDefaultFn = unsafe extern "system" fn(*mut c_void, PCWSTR, u32) -> HRESULT;
        type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;

        let vtable = *(raw as *const *const usize);
        let set_default: SetDefaultFn = std::mem::transmute(*vtable.add(13));
        let release: ReleaseFn = std::mem::transmute(*vtable.add(2));

        let wid: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        let mut last_hr = HRESULT(0);
        for role in [0u32, 1, 2] {
            let hr = set_default(raw, PCWSTR(wid.as_ptr()), role);
            if hr.is_err() {
                last_hr = hr;
            }
        }
        release(raw);
        if last_hr.is_err() {
            return Err(anyhow!("SetDefaultEndpoint: {last_hr:?}"));
        }
        Ok(())
    }
}
