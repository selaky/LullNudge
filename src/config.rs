use crate::{
    audio::VisualCueMode,
    bedtime::BedtimeConfig,
    model::{BONUS, WORK},
    presence::{AwayMode, PresenceConfig},
};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Mutex,
};
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};

// Recovery belongs to the file, not the settings value (which can be reset to defaults).
static NEEDS_BACKUP: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct AppConfig {
    pub focus: FocusConfig,
    pub cues: CueConfig,
    pub bedtime: BedtimeConfig,
    pub presence: PresenceConfig,
    pub dock: DockConfig,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FocusConfig {
    pub work_mins: u32,
    pub bonus_mins: u32,
    pub short_rest_secs: u32,
    pub long_rest_mins: u32,
    pub long_rest_interval: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FocusPreset {
    #[default]
    Classic,
    Rule202020,
    Pomodoro,
    DeepWork,
}

impl FocusPreset {
    pub const ALL: [Self; 4] = [
        Self::Classic,
        Self::Rule202020,
        Self::Pomodoro,
        Self::DeepWork,
    ];

    pub fn config(self) -> FocusConfig {
        let (work_mins, bonus_mins, short_rest_secs, long_rest_mins, long_rest_interval) =
            match self {
                Self::Classic => ((WORK / 60) as u32, (BONUS / 60) as u32, 30, 10, 3),
                Self::Rule202020 => (20, 2, 20, 5, 3),
                Self::Pomodoro => (25, 3, 300, 15, 4),
                Self::DeepWork => (45, 5, 120, 15, 3),
            };
        FocusConfig {
            work_mins,
            bonus_mins,
            short_rest_secs,
            long_rest_mins,
            long_rest_interval,
        }
    }
}

impl Default for FocusConfig {
    fn default() -> Self {
        FocusPreset::Classic.config()
    }
}

impl FocusConfig {
    pub fn matching_preset(self) -> Option<FocusPreset> {
        FocusPreset::ALL
            .into_iter()
            .find(|preset| preset.config() == self)
    }

    pub fn normalize(&mut self) {
        self.work_mins = self.work_mins.clamp(5, 120);
        self.bonus_mins = self
            .bonus_mins
            .min(15)
            .min(self.work_mins.saturating_sub(1));
        self.short_rest_secs = self.short_rest_secs.clamp(10, 600);
        self.long_rest_mins = self.long_rest_mins.clamp(1, 60);
        self.long_rest_interval = self.long_rest_interval.clamp(1, 8);
    }

    pub fn work_secs(self) -> u64 {
        u64::from(self.work_mins) * 60
    }

    pub fn bonus_secs(self) -> u64 {
        u64::from(self.bonus_mins) * 60
    }

    pub fn golden_start_secs(self) -> u64 {
        self.work_secs().saturating_sub(self.bonus_secs())
    }

    pub fn limit_secs(self) -> u64 {
        self.work_secs() + self.bonus_secs()
    }

    pub fn golden_finale_secs(self) -> u64 {
        (self.limit_secs() - self.golden_start_secs()).min(60)
    }

    pub fn golden_finale_start_secs(self) -> u64 {
        self.limit_secs().saturating_sub(self.golden_finale_secs())
    }

    pub fn golden_final_30_start_secs(self) -> u64 {
        self.limit_secs()
            .saturating_sub(self.golden_finale_secs().min(30))
    }

    pub fn overdue_stage2_secs(self) -> u64 {
        self.limit_secs() + 7 * 60
    }

    pub fn overdue_stage3_secs(self) -> u64 {
        self.limit_secs() + 17 * 60
    }

    pub fn is_double_bonus(self, worked: u64) -> bool {
        self.bonus_mins > 0 && worked.abs_diff(self.work_secs()) <= self.bonus_secs()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CueConfig {
    pub visual_cue_mode: VisualCueMode,
    pub sound_enabled: bool,
    pub sound_volume: u8,
}

impl Default for CueConfig {
    fn default() -> Self {
        Self {
            visual_cue_mode: VisualCueMode::Auto,
            sound_enabled: true,
            sound_volume: 100,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DockConfig {
    pub edge: u32,
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub offset: u32,
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            edge: 1,
            anchor_x: 0,
            anchor_y: 0,
            offset: 5000,
        }
    }
}

impl AppConfig {
    pub fn normalize(&mut self) {
        self.focus.normalize();
        self.cues.sound_volume = self.cues.sound_volume.min(100);
        self.bedtime.minutes %= 1440;
        self.bedtime.first_snooze_mins = self.bedtime.first_snooze_mins.clamp(1, 60);
        self.bedtime.repeat_snooze_mins = self.bedtime.repeat_snooze_mins.clamp(1, 60);
        self.presence.idle_pause_mins = self.presence.idle_pause_mins.clamp(1, 30);
        self.presence.cycle_reset_mins = self
            .presence
            .cycle_reset_mins
            .clamp(self.presence.idle_pause_mins, 60);
        if self.dock.edge > 3 {
            self.dock.edge = DockConfig::default().edge;
        }
        self.dock.offset = self.dock.offset.min(10000);
    }

    pub fn default_path() -> Result<PathBuf, String> {
        let local = env::var_os("LOCALAPPDATA")
            .filter(|dir| !dir.is_empty())
            .ok_or("LOCALAPPDATA is not set")?;
        Ok(PathBuf::from(local).join("LullNudge").join("config.ini"))
    }

    pub fn load() -> Self {
        Self::default_path()
            .map(|path| Self::load_from_path(&path))
            .unwrap_or_default()
    }

    pub fn load_from_path(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(_) => {
                NEEDS_BACKUP.lock().unwrap().insert(path.to_owned());
                Self::default()
            }
        }
    }

    fn parse(text: &str) -> Self {
        fn assign<T: std::str::FromStr>(field: &mut T, value: &str) {
            if let Ok(parsed) = value.parse() {
                *field = parsed;
            }
        }

        let mut cfg = Self::default();
        let Self {
            focus,
            cues,
            bedtime,
            presence,
            dock,
        } = &mut cfg;
        let mut section = "";
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.split(['#', ';']).next().unwrap_or_default().trim();
            if line.starts_with('[') {
                section = line;
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match (section, key.trim()) {
                ("[focus]", "work_mins") => assign(&mut focus.work_mins, value),
                ("[focus]", "bonus_mins") => assign(&mut focus.bonus_mins, value),
                ("[focus]", "short_rest_secs") => assign(&mut focus.short_rest_secs, value),
                ("[focus]", "long_rest_mins") => assign(&mut focus.long_rest_mins, value),
                ("[focus]", "long_rest_interval") => assign(&mut focus.long_rest_interval, value),
                ("[cues]", "visual_cue_mode") => {
                    cues.visual_cue_mode = match value {
                        "auto" => VisualCueMode::Auto,
                        "standard" => VisualCueMode::Standard,
                        "enhanced" => VisualCueMode::Enhanced,
                        _ => value
                            .parse()
                            .ok()
                            .and_then(VisualCueMode::from_u32)
                            .unwrap_or(cues.visual_cue_mode),
                    }
                }
                ("[cues]", "sound_enabled") => assign(&mut cues.sound_enabled, value),
                ("[cues]", "sound_volume") => assign(&mut cues.sound_volume, value),
                ("[bedtime]", "enabled") => assign(&mut bedtime.enabled, value),
                ("[bedtime]", "minutes") => assign(&mut bedtime.minutes, value),
                ("[bedtime]", "skipped_night") => {
                    if let Ok(day) = value.parse() {
                        bedtime.skipped_night = Some(day);
                    }
                }
                ("[bedtime]", "veil_enabled") => assign(&mut bedtime.veil_enabled, value),
                ("[bedtime]", "first_snooze_mins") => assign(&mut bedtime.first_snooze_mins, value),
                ("[bedtime]", "repeat_snooze_mins") => {
                    assign(&mut bedtime.repeat_snooze_mins, value)
                }
                ("[presence]", "mode") => {
                    presence.mode = match value {
                        "auto" => AwayMode::Auto,
                        "lock_only" => AwayMode::LockOnly,
                        "off" => AwayMode::Off,
                        _ => value
                            .parse()
                            .ok()
                            .and_then(AwayMode::from_u32)
                            .unwrap_or(presence.mode),
                    }
                }
                ("[presence]", "idle_pause_mins") => assign(&mut presence.idle_pause_mins, value),
                ("[presence]", "cycle_reset_mins") => assign(&mut presence.cycle_reset_mins, value),
                ("[presence]", "idle_nudge_enabled") => {
                    assign(&mut presence.idle_nudge_enabled, value)
                }
                ("[dock]", "edge") => assign(&mut dock.edge, value),
                ("[dock]", "anchor_x") => assign(&mut dock.anchor_x, value),
                ("[dock]", "anchor_y") => assign(&mut dock.anchor_y, value),
                ("[dock]", "offset") => assign(&mut dock.offset, value),
                _ => {}
            }
        }
        cfg.normalize();
        cfg
    }

    fn encode(mut self) -> String {
        self.normalize();
        let FocusConfig {
            work_mins,
            bonus_mins,
            short_rest_secs,
            long_rest_mins,
            long_rest_interval,
        } = self.focus;
        let CueConfig {
            visual_cue_mode,
            sound_enabled,
            sound_volume,
        } = self.cues;
        let BedtimeConfig {
            enabled,
            minutes,
            skipped_night,
            veil_enabled,
            first_snooze_mins,
            repeat_snooze_mins,
        } = self.bedtime;
        let PresenceConfig {
            mode,
            idle_pause_mins,
            cycle_reset_mins,
            idle_nudge_enabled,
        } = self.presence;
        let DockConfig {
            edge,
            anchor_x,
            anchor_y,
            offset,
        } = self.dock;
        let visual = match visual_cue_mode {
            VisualCueMode::Auto => "auto",
            VisualCueMode::Standard => "standard",
            VisualCueMode::Enhanced => "enhanced",
        };
        let away = match mode {
            AwayMode::Auto => "auto",
            AwayMode::LockOnly => "lock_only",
            AwayMode::Off => "off",
        };
        let skipped = skipped_night.map(|day| day.to_string()).unwrap_or_default();
        format!(
            "[focus]
work_mins = {work_mins}
bonus_mins = {bonus_mins}
short_rest_secs = {short_rest_secs}
long_rest_mins = {long_rest_mins}
long_rest_interval = {long_rest_interval}

[cues]
visual_cue_mode = {visual}
sound_enabled = {sound_enabled}
sound_volume = {sound_volume}

[bedtime]
enabled = {enabled}
minutes = {minutes}
skipped_night = {skipped}
veil_enabled = {veil_enabled}
first_snooze_mins = {first_snooze_mins}
repeat_snooze_mins = {repeat_snooze_mins}

[presence]
mode = {away}
idle_pause_mins = {idle_pause_mins}
cycle_reset_mins = {cycle_reset_mins}
idle_nudge_enabled = {idle_nudge_enabled}

[dock]
# 0 = left, 1 = right, 2 = top, 3 = bottom
edge = {edge}
anchor_x = {anchor_x}
anchor_y = {anchor_y}
offset = {offset}
"
        )
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to_path(&Self::default_path()?)
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, &self.encode()).map_err(|err| format!("{}: {err}", path.display()))
    }
}

fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if NEEDS_BACKUP.lock().unwrap().contains(path) {
        if path.try_exists()? {
            fs::copy(path, path.with_added_extension("bak"))?;
        }
        NEEDS_BACKUP.lock().unwrap().remove(path);
    }
    let tmp = path.with_added_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create(&tmp)?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        let wide = |p: &Path| {
            p.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let src = wide(&tmp);
        let dst = wide(path);
        if unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), MOVEFILE_REPLACE_EXISTING) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_match_only_exact_schedules() {
        for preset in FocusPreset::ALL {
            let mut cfg = preset.config();
            assert_eq!(cfg.matching_preset(), Some(preset));
            cfg.short_rest_secs += 1;
            assert_eq!(cfg.matching_preset(), None);
        }
        let classic = FocusConfig::default();
        assert_eq!(classic.matching_preset(), Some(FocusPreset::Classic));
        assert_eq!(
            (
                classic.golden_start_secs(),
                classic.work_secs(),
                classic.limit_secs()
            ),
            (1020, 1200, 1380)
        );
        assert_eq!(
            (
                classic.golden_finale_start_secs(),
                classic.golden_final_30_start_secs()
            ),
            (1320, 1350)
        );
        let deep = FocusPreset::DeepWork.config();
        assert_eq!(
            (
                deep.golden_start_secs(),
                deep.work_secs(),
                deep.limit_secs()
            ),
            (2400, 2700, 3000)
        );
        assert_eq!(
            (deep.overdue_stage2_secs(), deep.overdue_stage3_secs()),
            (3420, 4020)
        );
    }

    #[test]
    fn normalization_enforces_both_limits_and_zero_bonus_has_no_finale() {
        let mut cfg = AppConfig::default();
        cfg.focus = FocusConfig {
            work_mins: 0,
            bonus_mins: 0,
            short_rest_secs: 0,
            long_rest_mins: 0,
            long_rest_interval: 100,
        };
        cfg.presence.idle_pause_mins = 0;
        cfg.presence.cycle_reset_mins = 100;
        cfg.normalize();
        assert_eq!(
            cfg.focus,
            FocusConfig {
                work_mins: 5,
                bonus_mins: 0,
                short_rest_secs: 10,
                long_rest_mins: 1,
                long_rest_interval: 8
            }
        );
        assert_eq!(
            (
                cfg.presence.idle_pause_secs(),
                cfg.presence.cycle_reset_secs()
            ),
            (60, 3600)
        );
        assert_eq!(cfg.focus.golden_finale_secs(), 0);
        assert_eq!(cfg.focus.golden_finale_start_secs(), 300);
        assert_eq!(cfg.focus.golden_final_30_start_secs(), 300);
        cfg.focus.work_mins = 121;
        cfg.focus.bonus_mins = 16;
        cfg.focus.short_rest_secs = 601;
        cfg.normalize();
        assert_eq!(
            (
                cfg.focus.work_secs(),
                cfg.focus.bonus_secs(),
                cfg.focus.short_rest_secs
            ),
            (7200, 900, 600)
        );
    }

    #[test]
    fn invalid_duplicates_keep_the_last_valid_setting() {
        let cfg = AppConfig::parse(
            "[cues]
visual_cue_mode = enhanced
visual_cue_mode = unknown
[presence]
mode = lock_only
mode = 99
[bedtime]
skipped_night = 20310
skipped_night = tomorrow",
        );
        assert_eq!(cfg.cues.visual_cue_mode, VisualCueMode::Enhanced);
        assert_eq!(cfg.presence.mode, AwayMode::LockOnly);
        assert_eq!(cfg.bedtime.skipped_night, Some(20310));
    }

    #[test]
    fn malformed_or_missing_keys_do_not_discard_valid_neighbors() {
        let cfg = AppConfig::parse(
            "\u{feff}[focus]\r\nwork_mins = 7 ; minutes
bonus_mins = 15
short_rest_secs = invalid
long_rest_interval = 0
long_rest_mins = 500
[unknown]
work_mins = 12
[cues]
visual_cue_mode = invalid
sound_volume = 128
sound_enabled = false # quiet
[bedtime]
minutes = 1455
skipped_night = ---
veil_enabled = invalid
first_snooze_mins = 0
repeat_snooze_mins = 65
[presence]
mode = lock_only
idle_pause_mins = 42
cycle_reset_mins = 2
[dock]
edge = 8
anchor_x = -1920
offset = 10001",
        );
        assert_eq!(
            cfg.focus,
            FocusConfig {
                work_mins: 7,
                bonus_mins: 6,
                short_rest_secs: 30,
                long_rest_mins: 60,
                long_rest_interval: 1
            }
        );
        assert_eq!(
            cfg.cues,
            CueConfig {
                sound_enabled: false,
                ..Default::default()
            }
        );
        assert_eq!(
            cfg.bedtime,
            BedtimeConfig {
                minutes: 15,
                first_snooze_mins: 1,
                repeat_snooze_mins: 60,
                ..Default::default()
            }
        );
        assert_eq!(
            cfg.presence,
            PresenceConfig {
                mode: AwayMode::LockOnly,
                idle_pause_mins: 30,
                cycle_reset_mins: 30,
                idle_nudge_enabled: true
            }
        );
        assert_eq!(
            cfg.dock,
            DockConfig {
                edge: 1,
                anchor_x: -1920,
                anchor_y: 0,
                offset: 10000
            }
        );
    }

    fn temp_config_dir(label: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "LullNudge-配置-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn unreadable_config_is_backed_up_once_before_replacement() {
        let dir = temp_config_dir("recovery");
        let path = dir.join("config.ini");
        let backup = dir.join("config.ini.bak");
        let original = b"\xff\xfe[focus]\nwork_mins = 25";
        fs::write(&path, original).unwrap();
        let mut cfg = AppConfig::load_from_path(&path);
        assert_eq!(cfg, AppConfig::default());
        assert!(!backup.exists());
        cfg.focus.work_mins = 37;
        cfg.save_to_path(&path).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), original);
        assert_eq!(AppConfig::load_from_path(&path).focus.work_mins, 37);
        cfg.focus.work_mins = 42;
        cfg.save_to_path(&path).unwrap();
        assert_eq!(AppConfig::load_from_path(&path).focus.work_mins, 42);
        assert_eq!(fs::read(&backup).unwrap(), original);
        fs::remove_file(backup).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn sharing_violation_preserves_the_original_until_backup_can_succeed() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_config_dir("sharing");
        let path = dir.join("config.ini");
        let backup = dir.join("config.ini.bak");
        fs::write(&path, b"[focus]\nwork_mins = 45").unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let cfg = AppConfig::load_from_path(&path);
        assert_eq!(cfg.focus.work_mins, 20);
        assert!(cfg.save_to_path(&path).is_err());
        drop(lock);
        cfg.save_to_path(&path).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), b"[focus]\nwork_mins = 45");
        assert_eq!(AppConfig::load_from_path(&path).focus.work_mins, 20);
        fs::remove_file(backup).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn save_replaces_existing_file_and_failed_replace_preserves_last_good_config() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_config_dir("replace");
        let path = dir.join("config.ini");
        let tmp = dir.join(format!("config.ini.{}.tmp", std::process::id()));
        let other_tmp = dir.join("config.ini.tmp");
        fs::write(&other_tmp, b"other writer").unwrap();
        assert_eq!(AppConfig::load_from_path(&path), AppConfig::default());
        AppConfig::default().save_to_path(&path).unwrap();
        let cfg = AppConfig {
            focus: FocusPreset::Pomodoro.config(),
            cues: CueConfig {
                visual_cue_mode: VisualCueMode::Enhanced,
                sound_enabled: false,
                sound_volume: 37,
            },
            bedtime: BedtimeConfig {
                enabled: false,
                minutes: 72,
                skipped_night: Some(20310),
                veil_enabled: false,
                first_snooze_mins: 15,
                repeat_snooze_mins: 3,
            },
            presence: PresenceConfig {
                mode: AwayMode::Off,
                idle_pause_mins: 7,
                cycle_reset_mins: 12,
                idle_nudge_enabled: false,
            },
            dock: DockConfig {
                edge: 2,
                anchor_x: -1500,
                anchor_y: -5,
                offset: 8400,
            },
        };
        cfg.save_to_path(&path).unwrap();
        assert_eq!(AppConfig::load_from_path(&path), cfg);
        assert!(!tmp.exists());
        assert_eq!(fs::read(&other_tmp).unwrap(), b"other writer");
        assert!(!dir.join("config.ini.bak").exists());
        fs::remove_file(other_tmp).unwrap();

        // A reader denying delete sharing forces MoveFileExW to fail.
        let reader = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        assert!(AppConfig::default().save_to_path(&path).is_err());
        drop(reader);
        assert_eq!(AppConfig::load_from_path(&path), cfg);
        assert!(!tmp.exists());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
