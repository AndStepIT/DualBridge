//! Keep the bridge's 1 ms timer request effective while a pad is connected,
//! even when the game covers the UI. No persistent or system policy changes.
use std::mem::size_of_val;
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessInformation, ProcessPowerThrottling, SetProcessInformation,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    PROCESS_POWER_THROTTLING_STATE,
};

pub(super) struct PadTiming {
    period: bool,
    previous: Option<PROCESS_POWER_THROTTLING_STATE>,
}

fn set_policy(policy: &PROCESS_POWER_THROTTLING_STATE) -> windows::core::Result<()> {
    unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            std::ptr::from_ref(policy).cast(),
            size_of_val(policy) as u32,
        )
    }
}

impl PadTiming {
    pub fn acquire() -> Self {
        let period = unsafe { timeBeginPeriod(1) == 0 };
        let mut policy = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..Default::default()
        };
        let mut previous = None;
        // Older Windows versions may lack this flag. In that case keep
        // the ordinary timer request and let the bridge run as before.
        if period
            && unsafe {
                GetProcessInformation(
                    GetCurrentProcess(),
                    ProcessPowerThrottling,
                    std::ptr::from_mut(&mut policy).cast(),
                    size_of_val(&policy) as u32,
                )
            }
            .is_ok()
        {
            let saved = policy;
            policy.ControlMask |= PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
            policy.StateMask &= !PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
            if policy != saved && set_policy(&policy).is_ok() {
                previous = Some(saved);
            }
        }
        Self { period, previous }
    }
}

impl Drop for PadTiming {
    fn drop(&mut self) {
        if let Some(policy) = &self.previous {
            let _ = set_policy(policy);
        }
        if self.period {
            unsafe { timeEndPeriod(1) };
        }
    }
}
