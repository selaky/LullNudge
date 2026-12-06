use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, SYSTEMTIME},
        System::{Registry::*, SystemInformation::GetLocalTime},
    },
    core::w,
};

const SETTINGS_KEY: *const u16 = w!("Software\\LullNudge");
const ENABLED_VALUE: *const u16 = w!("BedtimeEnabled");
const MINUTES_VALUE: *const u16 = w!("BedtimeMinutes");
// The old value stored a scheduled timestamp, not a civil day.
const SKIPPED_VALUE: *const u16 = w!("BedtimeSkippedNightDay");
const NIGHT_CUTOFF_SECS: i64 = 5 * 3600;

pub const DEFAULT_BEDTIME_MINUTES: u32 = 23 * 60;
pub const STEP_MINUTES: i32 = 15;
pub const WINDDOWN_SECS: i64 = 30 * 60;
pub const LAST_CALL_SECS: i64 = 5 * 60;
pub const NIGHT_WINDOW_AFTER_SECS: i64 = 6 * 3600;
pub const FIRST_SNOOZE_SECS: u64 = 10 * 60;
pub const REPEAT_SNOOZE_SECS: u64 = 5 * 60;
pub const HOLD_CONFIRM_SECS: f32 = 1.5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LocalClock {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl LocalClock {
    pub fn now() -> Self {
        let mut st = SYSTEMTIME::default();
        unsafe {
            GetLocalTime(&mut st);
        }
        Self {
            year: st.wYear as i32,
            month: st.wMonth as u32,
            day: st.wDay as u32,
            hour: st.wHour as u32,
            minute: st.wMinute as u32,
            second: st.wSecond as u32,
        }
    }

    pub fn time_of_day_secs(self) -> i64 {
        self.hour as i64 * 3600 + self.minute as i64 * 60 + self.second as i64
    }

    /// Days since 1970-01-01 (Howard Hinnant's civil calendar formula).
    pub fn civil_days(self) -> i64 {
        let y = self.year as i64 - if self.month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let m = self.month as i64;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + self.day as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    pub fn format_hm(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BedtimePhase {
    Off,
    Daytime,
    WindDown { remaining_secs: u64 },
    LastCall { remaining_secs: u64 },
    PastBedtime { overdue_secs: u64 },
}

impl BedtimePhase {
    pub fn is_past(self) -> bool {
        matches!(self, Self::PastBedtime { .. })
    }

    pub fn is_winddown(self) -> bool {
        matches!(self, Self::WindDown { .. })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BedtimeSnapshot {
    pub phase: BedtimePhase,
    pub night_id: i64,
    pub clock: LocalClock,
    pub in_evening_window: bool,
    pub skipped_tonight: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BedtimeConfig {
    pub enabled: bool,
    pub minutes: u32,
    pub skipped_night: Option<i64>,
}

impl Default for BedtimeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            minutes: DEFAULT_BEDTIME_MINUTES,
            skipped_night: None,
        }
    }
}

impl BedtimeConfig {
    pub fn format_time(self) -> String {
        let mins = self.minutes % 1440;
        format!("{:02}:{:02}", mins / 60, mins % 60)
    }

    pub fn step_minutes(&mut self, delta: i32) {
        let current = (self.minutes % 1440) as i32;
        let next = (current + delta).rem_euclid(1440);
        self.minutes = next as u32;
    }

    pub fn evaluate(self, clock: LocalClock) -> BedtimeSnapshot {
        let bedtime_secs = (self.minutes % 1440) as i64 * 60;
        let now_secs = clock.time_of_day_secs();
        let mut delta = now_secs - bedtime_secs;
        if delta >= NIGHT_WINDOW_AFTER_SECS {
            delta -= 86_400;
        } else if delta < NIGHT_WINDOW_AFTER_SECS - 86_400 {
            delta += 86_400;
        }
        let before_cutoff = now_secs < NIGHT_CUTOFF_SECS;
        let night_id = clock.civil_days() - i64::from(before_cutoff);
        // After rollover, do not revive the previous cycle's overdue reminder.
        let in_evening_window = delta >= -WINDDOWN_SECS
            && (before_cutoff || now_secs - delta >= NIGHT_CUTOFF_SECS);
        let skipped_tonight = self.skipped_night == Some(night_id);

        let phase = if !self.enabled || skipped_tonight {
            BedtimePhase::Off
        } else if !in_evening_window {
            BedtimePhase::Daytime
        } else if delta < -LAST_CALL_SECS {
            BedtimePhase::WindDown {
                remaining_secs: (-delta) as u64,
            }
        } else if delta < 0 {
            BedtimePhase::LastCall {
                remaining_secs: (-delta) as u64,
            }
        } else {
            BedtimePhase::PastBedtime {
                overdue_secs: delta as u64,
            }
        };

        BedtimeSnapshot {
            phase,
            night_id,
            clock,
            in_evening_window,
            skipped_tonight,
        }
    }

    pub fn load() -> Self {
        let mut cfg = Self::default();
        if let Some(v) = read_reg_u32(ENABLED_VALUE) {
            cfg.enabled = v != 0;
        }
        if let Some(v) = read_reg_u32(MINUTES_VALUE) {
            if v < 1440 {
                cfg.minutes = v;
            }
        }
        cfg.skipped_night = read_reg_u64(SKIPPED_VALUE)
            .and_then(|v| i64::try_from(v).ok())
            .filter(|&day| day != 0);
        cfg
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
                "保存就寝设置失败：{}",
                std::io::Error::from_raw_os_error(status as i32)
            ));
        }

        let enabled = u32::from(self.enabled);
        let minutes = self.minutes % 1440;
        let skipped = self.skipped_night.map(|n| n as u64).unwrap_or(0);

        let write_result = unsafe {
            let s1 = RegSetValueExW(
                key,
                ENABLED_VALUE,
                0,
                REG_DWORD,
                (&enabled as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let s2 = RegSetValueExW(
                key,
                MINUTES_VALUE,
                0,
                REG_DWORD,
                (&minutes as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let s3 = RegSetValueExW(
                key,
                SKIPPED_VALUE,
                0,
                REG_QWORD,
                (&skipped as *const u64).cast(),
                std::mem::size_of::<u64>() as u32,
            );
            RegCloseKey(key);
            if s1 != ERROR_SUCCESS {
                s1
            } else if s2 != ERROR_SUCCESS {
                s2
            } else {
                s3
            }
        };

        if write_result != ERROR_SUCCESS {
            return Err(format!(
                "保存就寝设置失败：{}",
                std::io::Error::from_raw_os_error(write_result as i32)
            ));
        }
        Ok(())
    }
}

pub fn snooze_duration_secs(snooze_count: u32) -> u64 {
    if snooze_count == 0 {
        FIRST_SNOOZE_SECS
    } else {
        REPEAT_SNOOZE_SECS
    }
}

/// Smoothly maps overdue seconds past bedtime into nightfall veil strength [0.0..=1.0].
pub fn veil_intensity(overdue_secs: u64) -> f32 {
    let mins = overdue_secs as f32 / 60.0;
    if mins <= 0.0 {
        return 0.16;
    }
    // Gentle onset in first 10 min, steady deepening over 10..45 min, capping at 1.0
    let t = (mins / 45.0).clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - t).powf(1.35);
    (0.16 + 0.84 * eased).clamp(0.0, 1.0)
}

pub fn format_overdue_duration(overdue_secs: u64) -> String {
    let total_mins = overdue_secs / 60;
    if total_mins == 0 {
        return "刚刚".to_owned();
    }
    let hours = total_mins / 60;
    let mins = total_mins % 60;
    if hours > 0 {
        format!("{hours} 小时 {mins:02} 分")
    } else {
        format!("{mins} 分钟")
    }
}

fn read_reg_u32(name: *const u16) -> Option<u32> {
    let mut value = 0u32;
    let mut bytes = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            SETTINGS_KEY,
            name,
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut bytes,
        )
    };
    if status == ERROR_FILE_NOT_FOUND || status != ERROR_SUCCESS {
        None
    } else {
        Some(value)
    }
}

fn read_reg_u64(name: *const u16) -> Option<u64> {
    let mut value = 0u64;
    let mut bytes = std::mem::size_of::<u64>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            SETTINGS_KEY,
            name,
            RRF_RT_REG_QWORD,
            null_mut(),
            (&mut value as *mut u64).cast(),
            &mut bytes,
        )
    };
    if status == ERROR_SUCCESS && bytes == std::mem::size_of::<u64>() as u32 {
        Some(value)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clk(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> LocalClock {
        LocalClock {
            year,
            month,
            day,
            hour,
            minute,
            second,
        }
    }

    #[test]
    fn bedtime_windows_and_cross_midnight_night_id() {
        let cfg = BedtimeConfig {
            enabled: true,
            minutes: 23 * 60,
            skipped_night: None,
        };

        // Daytime before wind-down
        let day = cfg.evaluate(clk(2026, 12, 4, 22, 29, 59));
        assert_eq!(day.phase, BedtimePhase::Daytime);
        assert!(!day.in_evening_window);

        // Wind-down starts 30 min prior
        let wd = cfg.evaluate(clk(2026, 12, 4, 22, 30, 0));
        assert_eq!(wd.phase, BedtimePhase::WindDown { remaining_secs: 1800 });
        assert!(wd.in_evening_window);

        // Last call starts 5 min prior
        let lc = cfg.evaluate(clk(2026, 12, 4, 22, 55, 0));
        assert_eq!(lc.phase, BedtimePhase::LastCall { remaining_secs: 300 });
        assert_eq!(lc.night_id, wd.night_id);

        // Past bedtime at 23:00 and after midnight 00:45 belong to the SAME night
        let at_bed = cfg.evaluate(clk(2026, 12, 4, 23, 0, 0));
        assert_eq!(at_bed.phase, BedtimePhase::PastBedtime { overdue_secs: 0 });
        assert_eq!(at_bed.night_id, wd.night_id);

        let late = cfg.evaluate(clk(2026, 12, 5, 0, 45, 0));
        assert_eq!(
            late.phase,
            BedtimePhase::PastBedtime {
                overdue_secs: 105 * 60
            }
        );
        assert_eq!(late.night_id, wd.night_id);

        // 05:00 starts the next night cycle and ends the default schedule's overdue window
        let morning = cfg.evaluate(clk(2026, 12, 5, 5, 0, 0));
        assert_eq!(morning.phase, BedtimePhase::Daytime);
        assert_ne!(morning.night_id, wd.night_id);
    }

    #[test]
    fn changing_bedtime_on_the_same_evening_keeps_night_id_and_skip() {
        let mut cfg = BedtimeConfig::default();
        let evening = clk(2026, 12, 4, 23, 10, 0);
        let night_id = cfg.evaluate(evening).night_id;
        cfg.skipped_night = Some(night_id);

        cfg.step_minutes(45); // 23:45, before wind-down
        let later = cfg.evaluate(evening);
        assert_eq!(later.night_id, night_id);
        assert!(later.skipped_tonight);
        assert_eq!(later.phase, BedtimePhase::Off);
        assert!(!later.in_evening_window);

        cfg.step_minutes(-60); // 22:45, past bedtime
        let earlier = cfg.evaluate(evening);
        assert_eq!(earlier.night_id, night_id);
        assert!(earlier.skipped_tonight);
        assert_eq!(earlier.phase, BedtimePhase::Off);
        assert!(earlier.in_evening_window);
    }

    #[test]
    fn changing_bedtime_after_midnight_keeps_the_same_night_until_cutoff() {
        let mut cfg = BedtimeConfig::default();
        let night_id = cfg.evaluate(clk(2026, 12, 31, 23, 10, 0)).night_id;
        cfg.skipped_night = Some(night_id);

        cfg.step_minutes(90); // 00:30
        let early = cfg.evaluate(clk(2027, 1, 1, 4, 59, 59));
        assert_eq!(early.night_id, night_id);
        assert!(early.skipped_tonight);

        let morning = cfg.evaluate(clk(2027, 1, 1, 5, 0, 0));
        assert_eq!(morning.night_id, night_id + 1);
        assert!(!morning.skipped_tonight);
        assert_eq!(morning.phase, BedtimePhase::Daytime);
        assert!(!morning.in_evening_window);
    }

    #[test]
    fn skip_tonight_applies_only_to_current_night_and_resets_next_day() {
        let mut cfg = BedtimeConfig {
            enabled: true,
            minutes: 23 * 60,
            skipped_night: None,
        };
        let snap_2310 = cfg.evaluate(clk(2026, 12, 4, 23, 10, 0));
        cfg.skipped_night = Some(snap_2310.night_id);

        // Still skipped across midnight
        let after_mid = cfg.evaluate(clk(2026, 12, 5, 1, 0, 0));
        assert_eq!(after_mid.phase, BedtimePhase::Off);
        assert!(after_mid.in_evening_window);
        assert!(after_mid.skipped_tonight);

        // Automatically active again the next evening
        let next_night = cfg.evaluate(clk(2026, 12, 5, 22, 56, 0));
        assert_eq!(
            next_night.phase,
            BedtimePhase::LastCall {
                remaining_secs: 240
            }
        );
        assert!(!next_night.skipped_tonight);
    }

    #[test]
    fn post_midnight_bedtime_wraps_cleanly() {
        let cfg = BedtimeConfig {
            enabled: true,
            minutes: 30, // 00:30
            skipped_night: None,
        };
        let before = cfg.evaluate(clk(2026, 12, 4, 23, 59, 0));
        assert_eq!(before.phase, BedtimePhase::Daytime);

        let wd = cfg.evaluate(clk(2026, 12, 5, 0, 0, 0));
        assert_eq!(wd.phase, BedtimePhase::WindDown { remaining_secs: 1800 });

        let past = cfg.evaluate(clk(2026, 12, 5, 1, 0, 0));
        assert_eq!(past.phase, BedtimePhase::PastBedtime { overdue_secs: 1800 });
        assert_eq!(past.night_id, wd.night_id);
    }

    #[test]
    fn stepper_snooze_and_veil_ramp_behave_as_expected() {
        let mut cfg = BedtimeConfig::default();
        assert_eq!(cfg.format_time(), "23:00");
        cfg.step_minutes(15);
        assert_eq!(cfg.format_time(), "23:15");
        cfg.step_minutes(45);
        assert_eq!(cfg.format_time(), "00:00");
        cfg.step_minutes(-15);
        assert_eq!(cfg.format_time(), "23:45");

        assert_eq!(snooze_duration_secs(0), 600);
        assert_eq!(snooze_duration_secs(1), 300);
        assert_eq!(snooze_duration_secs(5), 300);

        let v0 = veil_intensity(0);
        let v15 = veil_intensity(15 * 60);
        let v45 = veil_intensity(45 * 60);
        assert!(v0 > 0.1 && v0 < v15 && v15 < v45 && v45 <= 1.0);
    }
}
