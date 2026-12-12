use super::*;
use crate::{
    bedtime::LocalClock,
    native::gdi::{GdiPlus, TextAudit},
    updater::{ReleaseInfo, Version},
};

struct Scene {
    state: SettingsState,
    config: AppConfig,
    clock: LocalClock,
    muted: bool,
    startup: StartupState,
    update: UpdateState,
    failures: Vec<String>,
}

impl Scene {
    fn new(tab: SettingsTab) -> Self {
        Self {
            state: SettingsState {
                tab,
                shown: true,
                open_alpha: 1.0,
                ..Default::default()
            },
            config: AppConfig::default(),
            clock: LocalClock {
                year: 2026,
                month: 12,
                day: 4,
                hour: 15,
                minute: 30,
                second: 0,
            },
            muted: false,
            startup: StartupState::Ready(true),
            update: UpdateState::Idle,
            failures: Vec::new(),
        }
    }

    fn ctx(&self) -> SettingsPaintCtx<'_> {
        SettingsPaintCtx {
            settings_state: &self.state,
            config: self.config,
            bedtime: self.config.bedtime.evaluate(self.clock),
            visual_cue_level: self.config.cues.visual_cue_mode.resolve(self.muted),
            autostart: self.startup,
            update_state: &self.update,
            edge: Edge::Right,
            tick_now: 1,
        }
    }

    fn render(&mut self, scale: f32) -> Vec<TextAudit> {
        self.state.scale = scale;
        self.state.snap_animations(self.config, self.startup);
        self.state.page = self.ctx().page_layout();
        self.state.clamp_scroll();
        let surface = new_surface(scale, self.state.win_h);
        surface.enable_text_audit();
        paint_settings_surface(&surface, &self.ctx());
        surface.take_text_audit()
    }

    fn check(&mut self, name: &str, expected: &[&str], disabled: &[&str]) {
        // Only the actual OS/network error strings may be ellipsized.
        let footer = self
            .state
            .save_error
            .as_ref()
            .map(|s| format!("保存失败：{s}"));
        let errors = [
            self.state.autostart_error.clone(),
            self.state.update_error.clone(),
            footer,
        ];
        let errors: Vec<_> = errors.iter().filter_map(Option::as_deref).collect();
        for scale in [1.0, 1.25] {
            let calls = self.render(scale);
            let scene = format!("{:?} {name} @{scale}", self.state.tab);
            for call in &calls {
                assert!(call.fully_onscreen, "{scene}: clipped {:?}", call.text);
            }
            for label in expected.iter().chain(disabled).chain(&errors) {
                assert!(
                    calls.iter().any(|c| c.text == *label && c.ink_pixels > 0),
                    "{scene}: missing {label:?}"
                );
            }
            self.failures
                .extend(TextAudit::violations(&scene, &calls, disabled, &errors));
        }
    }

    fn assert_legible(self) {
        assert!(self.failures.is_empty(), "{}", self.failures.join("\n"));
    }
}

#[test]
fn focus_and_short_rest_stepper_fit() {
    let _gdiplus = GdiPlus::start().unwrap();
    let mut scene = Scene::new(SettingsTab::Focus);
    scene.check("Classic", &["经典", "30 秒"], &[]);
    scene.config.focus = FocusConfig {
        work_mins: 120,
        bonus_mins: 0,
        short_rest_secs: 90,
        long_rest_mins: 60,
        long_rest_interval: 1,
    };
    scene.check("no bonus", &["关闭", "120 分钟", "每轮", "1 分 30 秒"], &[]);
    scene.config.focus.bonus_mins = 3;
    scene.check("bonus", &["±3 分钟", "1 分 30 秒"], &[]);
    scene.assert_legible();
}

#[test]
fn focus_scrolled_on_small_work_area() {
    let _gdiplus = GdiPlus::start().unwrap();
    for scale in [1.5, 2.0] {
        let mut scene = Scene::new(SettingsTab::Focus);
        scene.state.win_h = fitted_win_height(648, scale);
        let top = scene.render(scale);
        assert!(scene.state.max_scroll() > 0.0);
        assert_eq!(scene.state.scroll_y, 0.0);
        scene.state.scroll_target = scene.state.max_scroll();
        let bottom = scene.render(scale);
        assert_eq!(scene.state.scroll_y, scene.state.max_scroll());
        for (position, calls) in [("top", &top), ("bottom", &bottom)] {
            let name = format!("Focus {position} @{scale}");
            scene
                .failures
                .extend(TextAudit::violations(&name, calls, &[], &[]));
        }
        assert_eq!(top.len(), bottom.len());
        for (a, b) in top.iter().zip(&bottom) {
            assert_eq!(a.text, b.text);
            assert!(
                (a.fully_onscreen && a.ink_pixels > 0) || (b.fully_onscreen && b.ink_pixels > 0),
                "{:?} never fully visible at {scale}x",
                a.text
            );
        }
        scene.assert_legible();
    }
}

#[test]
fn cues() {
    let _gdiplus = GdiPlus::start().unwrap();
    let mut scene = Scene::new(SettingsTab::Cues);
    scene.config.cues.sound_volume = 100;
    scene.check("auto", &["系统静音时自动增强（当前：标准）", "100%"], &[]);
    scene.muted = true;
    scene.check("auto muted", &["系统静音时自动增强（当前：增强）"], &[]);
    scene.config.cues.visual_cue_mode = VisualCueMode::Standard;
    scene.check("standard", &["标准", "试看光效"], &[]);
    scene.config.cues.visual_cue_mode = VisualCueMode::Enhanced;
    scene.check("enhanced", &["增强", "试看光效"], &[]);
    scene.config.cues.sound_enabled = false;
    scene.check("sound off", &[], &["音量", "100%", "试听", "专注", "就寝"]);
    scene.assert_legible();
}

#[test]
fn bedtime() {
    let _gdiplus = GdiPlus::start().unwrap();
    let mut scene = Scene::new(SettingsTab::Bedtime);
    scene.check("day", &["就寝时间", "渐暗夜幕"], &[]);
    scene.clock.hour = 22;
    scene.check("evening", &["跳过今晚"], &[]);
    scene.config.bedtime.skipped_night = Some(scene.ctx().bedtime.night_id);
    scene.check("skipped", &["恢复今晚"], &[]);
    scene.config.bedtime.enabled = false;
    scene.check(
        "disabled",
        &[],
        &[
            "就寝时间",
            "22:30",
            "23:00",
            "23:30",
            "00:00",
            "00:30",
            "22:30 收尾 · 22:55 倒计时 · 23:00 提醒",
            "渐暗夜幕",
            "首次延后",
            "10 分钟",
            "再次延后",
            "5 分钟",
        ],
    );
    scene.assert_legible();
}

#[test]
fn presence() {
    let _gdiplus = GdiPlus::start().unwrap();
    let mut scene = Scene::new(SettingsTab::Presence);
    scene.check("auto", &["锁屏、熄屏、睡眠或无操作时暂停"], &[]);
    let idle = ["无操作暂停", "3 分钟", "重置轮次", "10 分钟", "闲置提醒"];
    scene.config.presence.mode = AwayMode::LockOnly;
    scene.check("lock only", &["仅在锁屏或睡眠时暂停"], &idle);
    scene.config.presence.mode = AwayMode::Off;
    scene.check("off", &["始终连续计时"], &idle);
    scene.assert_legible();
}

#[test]
fn general() {
    let _gdiplus = GdiPlus::start().unwrap();
    let mut scene = Scene::new(SettingsTab::General);
    scene.check("ready", &["开机自启动", "检查更新"], &[]);
    scene.startup = StartupState::Loading;
    scene.check("loading", &["读取中…"], &[]);
    scene.startup = StartupState::Applying;
    scene.check("applying", &["应用中…"], &[]);
    scene.startup = StartupState::Unavailable;
    scene.state.autostart_error =
        Some("Access denied while reading the current user's startup registration".into());
    scene.check("unavailable", &["不可用", "重试"], &[]);

    let release = ReleaseInfo {
        version: Version::parse("1.2.0").unwrap(),
        download_url: String::new(),
        sha256: None,
        checksum_url: None,
    };
    scene.startup = StartupState::Ready(true);
    scene.state.autostart_error = None;
    scene.update = UpdateState::Available(release.clone());
    scene.check("update", &["更新到 v1.2.0"], &[]);
    scene.update = UpdateState::UpdateFailed(release, "download failed".into());
    scene.state.update_error =
        Some("The connection timed out while downloading the newest release".into());
    scene.check("failed", &["重试更新"], &[]);

    scene.update = UpdateState::Idle;
    scene.state.update_error = None;
    scene.state.reset_confirm_until = Some(RESET_CONFIRM_TICKS);
    scene.check("reset", &["确认恢复？"], &[]);
    scene.state.reset_confirm_until = None;
    scene.state.save_error =
        Some("The destination volume does not have enough space for config.ini".into());
    scene.check("save error", &["配置文件"], &[]);
    scene.assert_legible();
}
