use std::ptr::{null, null_mut};
use windows::Win32::{
    Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK},
    Media::Audio::{
        Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    },
    System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::*,
    },
    core::w,
};

const SETTINGS_KEY: *const u16 = w!("Software\\LullNudge");
const MODE_VALUE: *const u16 = w!("ReminderMode");

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u32)]
pub enum ReminderMode {
    #[default]
    Auto = 0,
    Sound = 1,
    SilentVisual = 2,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EffectiveMode {
    Sound,
    SilentVisual,
}

impl ReminderMode {
    pub fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Auto),
            1 => Some(Self::Sound),
            2 => Some(Self::SilentVisual),
            _ => None,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Sound,
            Self::Sound => Self::SilentVisual,
            Self::SilentVisual => Self::Auto,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Auto => Self::SilentVisual,
            Self::Sound => Self::Auto,
            Self::SilentVisual => Self::Sound,
        }
    }

    pub fn resolve(self, system_muted: bool) -> EffectiveMode {
        match self {
            Self::Auto => {
                if system_muted {
                    EffectiveMode::SilentVisual
                } else {
                    EffectiveMode::Sound
                }
            }
            Self::Sound => EffectiveMode::Sound,
            Self::SilentVisual => EffectiveMode::SilentVisual,
        }
    }

    pub fn load() -> Self {
        let mut value = 0u32;
        let mut bytes = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                SETTINGS_KEY,
                MODE_VALUE,
                RRF_RT_REG_DWORD,
                null_mut(),
                (&mut value as *mut u32).cast(),
                &mut bytes,
            )
        };
        if status == ERROR_FILE_NOT_FOUND || status != ERROR_SUCCESS {
            return Self::default();
        }
        Self::from_u32(value).unwrap_or_default()
    }

    pub fn save(self) -> Result<(), String> {
        let mut key = null_mut();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                SETTINGS_KEY,
                0,
                null(),
                0,
                KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!(
                "保存提醒模式失败：{}",
                std::io::Error::from_raw_os_error(status as i32)
            ));
        }
        let value = self as u32;
        let status = unsafe {
            let status = RegSetValueExW(
                key,
                MODE_VALUE,
                0,
                REG_DWORD,
                (&value as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            RegCloseKey(key);
            status
        };
        if status != ERROR_SUCCESS {
            return Err(format!(
                "保存提醒模式失败：{}",
                std::io::Error::from_raw_os_error(status as i32)
            ));
        }
        Ok(())
    }
}

/// Checks whether the default Windows audio output endpoint is muted or effectively silent.
/// If no default playback device is available, treats audio as muted so visual cues take over.
pub fn is_system_muted() -> bool {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let initialized = hr == S_OK || hr == S_FALSE;
        if !initialized && hr != RPC_E_CHANGED_MODE {
            return false;
        }
        let muted = query_default_endpoint_muted().unwrap_or(true);
        if initialized {
            CoUninitialize();
        }
        muted
    }
}

unsafe fn query_default_endpoint_muted() -> windows::core::Result<bool> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        if volume.GetMute()?.as_bool() {
            return Ok(true);
        }
        let scalar = volume.GetMasterVolumeLevelScalar()?;
        Ok(scalar <= 0.005)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminder_mode_resolves_and_cycles() {
        assert_eq!(ReminderMode::Auto.resolve(false), EffectiveMode::Sound);
        assert_eq!(ReminderMode::Auto.resolve(true), EffectiveMode::SilentVisual);
        assert_eq!(ReminderMode::Sound.resolve(true), EffectiveMode::Sound);
        assert_eq!(
            ReminderMode::SilentVisual.resolve(false),
            EffectiveMode::SilentVisual
        );
        assert_eq!(ReminderMode::Auto.next(), ReminderMode::Sound);
        assert_eq!(ReminderMode::Sound.next(), ReminderMode::SilentVisual);
        assert_eq!(ReminderMode::SilentVisual.next(), ReminderMode::Auto);
        assert_eq!(ReminderMode::Auto.prev(), ReminderMode::SilentVisual);
    }
}
