use crate::audio::VisualCueLevel;
use crate::config::FocusConfig;
use std::f32::consts::TAU;

pub const MILESTONE_GOLDEN_ENTER: usize = 0;
pub const MILESTONE_OPTIMAL: usize = 1;
pub const MILESTONE_GOLDEN_LAST_MIN: usize = 2;
pub const MILESTONE_GOLDEN_LAST_30S: usize = 3;
pub const MILESTONE_OVERDUE: usize = 4;
pub const MILESTONE_BEDTIME_WINDDOWN: usize = 5;
pub const MILESTONE_BEDTIME_LAST_CALL: usize = 6;
pub const MILESTONE_BEDTIME_OVERDUE: usize = 7;

const AWAY_TONE: usize = 5;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum BedtimeVisual {
    #[default]
    None,
    /// 30m..5m before bedtime: soft twilight indigo when in normal Work phase
    WindDown,
    /// Final 5m before bedtime: shrinking moonlit fuse (`ratio`: 1.0 -> 0.0)
    LastCall { ratio: f32 },
    /// Past bedtime (between curtains): draining snooze liquid (`snooze_ratio`: 1.0 -> 0.0)
    PastBedtime { snooze_ratio: f32, intensity: f32 },
}

impl BedtimeVisual {
    fn takes_over(self) -> bool {
        matches!(self, Self::LastCall { .. } | Self::PastBedtime { .. })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkPhase {
    Work,
    Golden,
    Overdue1, // 23..30 min: gentle reminder
    Overdue2, // 30..40 min: restless presence
    Overdue3, // 40+ min: cheeky & unmistakable (yet non-blocking)
}

impl WorkPhase {
    pub fn from_worked(worked: u64) -> Self {
        Self::from_worked_with_config(worked, FocusConfig::default())
    }

    pub fn from_worked_with_config(worked: u64, cfg: FocusConfig) -> Self {
        if worked < cfg.golden_start_secs() {
            Self::Work
        } else if cfg.is_double_bonus(worked) {
            Self::Golden
        } else if worked < cfg.overdue_stage2_secs() {
            Self::Overdue1
        } else if worked < cfg.overdue_stage3_secs() {
            Self::Overdue2
        } else {
            Self::Overdue3
        }
    }

    pub fn tone_index(self) -> usize {
        match self {
            Self::Work => 0,
            Self::Golden => 1,
            Self::Overdue1 | Self::Overdue2 | Self::Overdue3 => 2,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32,
            g: g as f32,
            b: b as f32,
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
        }
    }

    pub fn argb(self, alpha: f32) -> u32 {
        let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
        let r = self.r.clamp(0.0, 255.0).round() as u32;
        let g = self.g.clamp(0.0, 255.0).round() as u32;
        let b = self.b.clamp(0.0, 255.0).round() as u32;
        (a << 24) | (r << 16) | (g << 8) | b
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub top: Rgb,
    pub mid: Rgb,
    pub bottom: Rgb,
    pub glow: Rgb,
    pub meniscus: Rgb,
    pub accent_text: Rgb,
}

impl Palette {
    pub const BLUE: Self = Self {
        top: Rgb::new(72, 224, 255),
        mid: Rgb::new(0, 191, 255),
        bottom: Rgb::new(0, 132, 214),
        glow: Rgb::new(0, 198, 255),
        meniscus: Rgb::new(204, 247, 255),
        accent_text: Rgb::new(142, 226, 255),
    };

    pub const GOLD: Self = Self {
        top: Rgb::new(255, 240, 130),
        mid: Rgb::new(255, 215, 0),
        bottom: Rgb::new(230, 166, 0),
        glow: Rgb::new(255, 210, 32),
        meniscus: Rgb::new(255, 250, 210),
        accent_text: Rgb::new(255, 232, 118),
    };

    pub const AMBER: Self = Self {
        top: Rgb::new(255, 202, 92),
        mid: Rgb::new(255, 148, 26),
        bottom: Rgb::new(224, 96, 10),
        glow: Rgb::new(255, 144, 24),
        meniscus: Rgb::new(255, 238, 190),
        accent_text: Rgb::new(255, 202, 120),
    };

    pub const RED: Self = Self {
        top: Rgb::new(255, 118, 108),
        mid: Rgb::new(255, 69, 58),
        bottom: Rgb::new(204, 28, 36),
        glow: Rgb::new(255, 58, 48),
        meniscus: Rgb::new(255, 214, 210),
        accent_text: Rgb::new(255, 166, 158),
    };

    pub const TWILIGHT: Self = Self {
        top: Rgb::new(194, 166, 255),
        mid: Rgb::new(124, 92, 236),
        bottom: Rgb::new(72, 48, 174),
        glow: Rgb::new(138, 106, 255),
        meniscus: Rgb::new(238, 228, 255),
        accent_text: Rgb::new(212, 194, 255),
    };

    pub const MIDNIGHT: Self = Self {
        top: Rgb::new(222, 146, 255),
        mid: Rgb::new(158, 72, 214),
        bottom: Rgb::new(88, 32, 142),
        glow: Rgb::new(178, 86, 232),
        meniscus: Rgb::new(248, 224, 255),
        accent_text: Rgb::new(230, 184, 255),
    };

    pub const AWAY: Self = Self {
        top: Rgb::new(148, 170, 194),
        mid: Rgb::new(108, 132, 160),
        bottom: Rgb::new(68, 86, 112),
        glow: Rgb::new(126, 152, 184),
        meniscus: Rgb::new(208, 222, 238),
        accent_text: Rgb::new(191, 208, 228),
    };

    pub fn for_tone(index: usize) -> Self {
        match index {
            0 => Self::BLUE,
            1 => Self::GOLD,
            2 => Self::RED,
            3 => Self::TWILIGHT,
            AWAY_TONE => Self::AWAY,
            _ => Self::MIDNIGHT,
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            top: self.top.lerp(other.top, t),
            mid: self.mid.lerp(other.mid, t),
            bottom: self.bottom.lerp(other.bottom, t),
            glow: self.glow.lerp(other.glow, t),
            meniscus: self.meniscus.lerp(other.meniscus, t),
            accent_text: self.accent_text.lerp(other.accent_text, t),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Ripple {
    pub age: f32,
    pub duration: f32,
    pub max_inward: f32,
    pub max_along: f32,
    pub intensity: f32,
    pub color: Rgb,
    pub origin_along_offset: f32,
}

impl Ripple {
    pub fn progress(&self) -> f32 {
        (self.age / self.duration).clamp(0.0, 1.0)
    }

    pub fn alpha(&self) -> f32 {
        if self.age <= 0.0 || self.age >= self.duration {
            return 0.0;
        }
        let p = self.progress();
        let fade_in = (p / 0.14).clamp(0.0, 1.0);
        let fade_out = (1.0 - p).powf(1.85);
        fade_in * fade_out * self.intensity
    }

    pub fn radius_inward(&self) -> f32 {
        let p = ease_out_cubic(self.progress());
        12.0 + (self.max_inward - 12.0) * p
    }

    pub fn radius_along(&self) -> f32 {
        let p = ease_out_cubic(self.progress());
        46.0 + (self.max_along - 46.0) * p
    }
}

#[derive(Clone, Debug)]
pub struct Ember {
    pub age: f32,
    pub life: f32,
    pub inward: f32,
    pub along: f32,
    pub v_inward: f32,
    pub v_along: f32,
    pub sway_phase: f32,
    pub sway_amp: f32,
    pub radius: f32,
    pub brightness: f32,
    pub color: Rgb,
    pub core_color: Rgb,
}

impl Ember {
    pub fn alpha(&self) -> f32 {
        let p = (self.age / self.life).clamp(0.0, 1.0);
        let fade_in = (p / 0.18).clamp(0.0, 1.0);
        let fade_out = (1.0 - p).powf(1.6);
        fade_in * fade_out * self.brightness
    }
}

#[derive(Clone, Copy, Debug)]
struct PeekAnim {
    age: f32,
    duration: f32,
    amplitude: f32,
    wiggle: f32,
}

impl PeekAnim {
    fn sample(&self) -> (f32, f32) {
        let t = (self.age / self.duration).clamp(0.0, 1.0);
        // Smooth out -> brief float -> elastic return
        let inward = if t < 0.24 {
            let u = t / 0.24;
            ease_out_back(u, 1.15)
        } else if t < 0.62 {
            let u = (t - 0.24) / 0.38;
            1.0 + 0.06 * (u * TAU).sin()
        } else {
            let u = (t - 0.62) / 0.38;
            1.0 - ease_in_out_cubic(u)
        };
        let along = if self.wiggle > 0.0 {
            let env = (1.0 - t).powf(1.2) * (t * 5.0).clamp(0.0, 1.0);
            (t * 4.5 * TAU).sin() * self.wiggle * env
        } else {
            0.0
        };
        (inward.max(0.0) * self.amplitude, along)
    }
}

#[derive(Clone, Copy, Debug)]
struct ShimmerAnim {
    age: f32,
    duration: f32,
    double_pass: bool,
}

#[derive(Clone, Copy, Debug)]
struct EdgeFlash {
    age: f32,
    duration: f32,
    peak: f32,
    beats: u8,
    color: Rgb,
}

impl EdgeFlash {
    fn sample(&self) -> f32 {
        if self.age <= 0.0 || self.age >= self.duration {
            return 0.0;
        }
        let t = (self.age / self.duration).clamp(0.0, 1.0);
        let beats = self.beats.max(1) as f32;
        let beat_phase = (t * beats).fract();
        let pulse = (std::f32::consts::PI * beat_phase).sin().powi(2);
        let envelope = (1.0 - t * 0.25).clamp(0.0, 1.0);
        pulse * envelope * self.peak
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresenceVisual {
    Present,
    Away,
    Returning,
}

#[derive(Clone, Copy)]
struct IdleNudge {
    age: f32,
    level: VisualCueLevel,
}

struct PeekSpec {
    amplitude: f32,
    duration: f32,
    wiggle: f32,
}

struct RippleSpec {
    inward: f32,
    along: f32,
    intensity: f32,
    duration: f32,
}

// Enhanced cues synchronize the edge flash with the ripple count.
struct BurstSpec {
    beats: u8,
    spacing: f32,
    peak: f32,
    duration: f32,
}

enum Sweep {
    None,
    Single(f32),
    Double(f32),
}

struct Cue {
    color: Rgb,
    peek: Option<PeekSpec>,
    ripple: RippleSpec,
    burst: Option<BurstSpec>,
    shimmer: Sweep,
}

#[derive(Clone, Copy)]
struct FramePhase {
    worked: u64,
    phase: WorkPhase,
    bedtime: BedtimeVisual,
    enhanced: bool,
    golden_finale: bool,
    golden_final_30: bool,
    finale_urgency: f32,
    insistence: f32,
}

impl FramePhase {
    fn patrolling(self) -> bool {
        self.phase == WorkPhase::Overdue3 && self.bedtime == BedtimeVisual::None
    }
}

#[derive(Clone, Copy)]
struct MotionInput {
    hovered: bool,
    cursor_near: bool,
    dragging: bool,
    patrol_min: f32,
    patrol_max: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct VisualFrame {
    pub palette: Palette,
    pub phase: WorkPhase,
    pub worked: u64,
    pub fill_ratio: f32,
    /// Smooth glow intensity (0.0..1.0+) driven by breathing + stage + hover
    pub glow_level: f32,
    /// Inward offset of capsule from docked edge in logical px (>= 0)
    pub capsule_inward: f32,
    /// Along-edge offset of capsule from docked anchor in logical px
    pub capsule_along: f32,
    /// Optional liquid shimmer sweep position (0.0 = bottom, 1.0 = top)
    pub shimmer: Option<f32>,
    /// Ambient or cue-burst edge ribbon intensity (0.0..1.0)
    pub edge_ribbon: f32,
    /// Tint color used for the full-edge ambient / flash light ribbon
    pub edge_ribbon_color: Rgb,
    /// Escalation factor (0.0..=1.0) during the final 60s of Golden (22:00..23:00)
    pub finale_urgency: f32,
    /// Remaining fraction (1.0 -> 0.0) of the shrinking golden fuse ribbon
    pub golden_fuse_ratio: f32,
    /// Smooth fade-in/out visibility (0.0..=1.0) of the golden fuse ribbon
    pub golden_fuse_alpha: f32,
    /// Hover card animation factor (0.0..1.0)
    pub hover_t: f32,
    /// Subtle hover glow boost on capsule
    pub hover_boost: f32,
    /// Visual insistence (0.0..1.0) in Overdue3 (ramps from 40m to 60m)
    pub insistence: f32,
    /// Whether the aura window needs to be visible and painted
    pub aura_visible: bool,
}

pub struct Animator {
    focus: FocusConfig,
    clock: f32,
    breath_phase: f32,
    last_worked_sec: u64,
    subsec_accum: f32,
    from_palette: Palette,
    to_palette: Palette,
    last_palette: Palette,
    palette_t: f32,
    last_tone: usize,
    presence: PresenceVisual,
    idle_nudge: Option<IdleNudge>,
    edge_flash: Option<EdgeFlash>,
    fuse_alpha: f32,
    fuse_ratio: f32,
    peek: Option<PeekAnim>,
    shimmer: Option<ShimmerAnim>,
    ripples: Vec<Ripple>,
    embers: Vec<Ember>,
    ember_accum: f32,
    nudge_timer: f32,
    // Overdue3 edge patrol state
    patrol_current: f32,
    patrol_start: f32,
    patrol_target: f32,
    patrol_t: f32,
    patrol_duration: f32,
    patrol_cooldown: f32,
    // Smoothly damped base lean-out and peek offsets so transitions never snap
    base_inward: f32,
    peek_inward: f32,
    peek_along: f32,
    // Hover state
    hover_t: f32,
    // Simple deterministic RNG for embers & patrol targets
    rng: u32,
}

impl Default for Animator {
    fn default() -> Self {
        Self::new()
    }
}

impl Animator {
    pub fn new() -> Self {
        Self {
            focus: FocusConfig::default(),
            clock: 0.0,
            breath_phase: 0.0,
            last_worked_sec: 0,
            subsec_accum: 0.0,
            from_palette: Palette::BLUE,
            to_palette: Palette::BLUE,
            last_palette: Palette::BLUE,
            palette_t: 1.0,
            last_tone: 0,
            presence: PresenceVisual::Present,
            idle_nudge: None,
            edge_flash: None,
            fuse_alpha: 0.0,
            fuse_ratio: 1.0,
            peek: None,
            shimmer: None,
            ripples: Vec::with_capacity(8),
            embers: Vec::with_capacity(20),
            ember_accum: 0.0,
            nudge_timer: 0.0,
            patrol_current: 0.0,
            patrol_start: 0.0,
            patrol_target: 0.0,
            patrol_t: 1.0,
            patrol_duration: 1.0,
            patrol_cooldown: 4.0,
            base_inward: 0.0,
            peek_inward: 0.0,
            peek_along: 0.0,
            hover_t: 0.0,
            rng: 0x5EED_CAFE,
        }
    }

    pub fn set_focus_config(&mut self, cfg: FocusConfig) {
        self.focus = cfg;
        self.nudge_timer = 0.0;
    }

    pub fn trigger_preview(&mut self, level: VisualCueLevel) {
        if self.presence == PresenceVisual::Away {
            // Away frames have their own wave and peek timeline.
            self.trigger_idle_nudge(level);
            return;
        }
        self.presence = PresenceVisual::Present;
        self.ripples.clear();
        self.edge_flash = None;
        self.trigger_milestone(MILESTONE_GOLDEN_ENTER, level);
    }

    pub fn reset(&mut self) {
        self.transition_to_tone(0);
        self.presence = PresenceVisual::Present;
        self.breath_phase = 0.0;
        self.last_worked_sec = 0;
        self.subsec_accum = 0.0;
        self.clear_work_effects();
    }

    fn clear_work_effects(&mut self) {
        self.idle_nudge = None;
        self.edge_flash = None;
        self.fuse_alpha = 0.0;
        self.fuse_ratio = 1.0;
        self.peek = None;
        self.shimmer = None;
        self.ripples.clear();
        self.embers.clear();
        self.ember_accum = 0.0;
        self.nudge_timer = 0.0;
        self.patrol_current = 0.0;
        self.patrol_start = 0.0;
        self.patrol_target = 0.0;
        self.patrol_t = 1.0;
        self.patrol_cooldown = 4.0;
        self.base_inward = 0.0;
        self.peek_inward = 0.0;
        self.peek_along = 0.0;
    }

    pub fn set_away(&mut self, away: bool) {
        if away && self.presence != PresenceVisual::Away {
            self.clear_work_effects();
            self.transition_to_tone(AWAY_TONE);
            self.presence = PresenceVisual::Away;
        } else if !away && self.presence == PresenceVisual::Away {
            self.clear_work_effects();
            // The next work frame crossfades from the visible palette to its current phase.
            self.presence = PresenceVisual::Present;
        }
    }

    /// Start or restart the cue while the capsule is away.
    pub fn trigger_idle_nudge(&mut self, level: VisualCueLevel) {
        if self.presence == PresenceVisual::Away {
            self.idle_nudge = Some(IdleNudge { age: 0.0, level });
        }
    }

    /// Visual feedback when a rest countdown completes naturally.
    /// In Enhanced mode this compensates for an unheard RestDone chime with
    /// multi-beat sky-blue waves, a capsule peek, and a full-edge wash.
    pub fn trigger_rest_done(&mut self, level: VisualCueLevel) {
        if self.presence != PresenceVisual::Present {
            return;
        }
        if level.is_enhanced() {
            self.play_cue(Cue {
                color: Palette::BLUE.glow,
                peek: Some(PeekSpec { amplitude: 20.0, duration: 2.5, wiggle: 0.0 }),
                ripple: RippleSpec { inward: 166.0, along: 345.0, intensity: 0.84, duration: 2.0 },
                burst: Some(BurstSpec { beats: 2, spacing: 0.62, peak: 0.78, duration: 2.2 }),
                shimmer: Sweep::Double(1.5),
            });
        } else {
            self.play_cue(Cue {
                color: Palette::BLUE.glow,
                peek: None,
                ripple: RippleSpec { inward: 90.0, along: 185.0, intensity: 0.34, duration: 1.8 },
                burst: None,
                shimmer: Sweep::Single(1.1),
            });
        }
    }

    /// After resetting the work timer, sweep back to the fresh-session blue.
    pub fn trigger_return_shimmer(&mut self) {
        self.clear_work_effects();
        self.transition_to_tone(0);
        self.presence = PresenceVisual::Returning;
        self.start_shimmer(1.2, false);
    }

    pub fn clear_hover(&mut self) {
        self.hover_t = 0.0;
    }

    pub fn clear_patrol(&mut self) {
        self.patrol_current = 0.0;
        self.patrol_start = 0.0;
        self.patrol_target = 0.0;
        self.patrol_t = 1.0;
        self.patrol_cooldown = 6.0;
    }

    pub fn trigger_milestone(&mut self, index: usize, level: VisualCueLevel) {
        if self.presence != PresenceVisual::Present {
            return;
        }
        let enhanced = level.is_enhanced();
        match index {
            MILESTONE_GOLDEN_ENTER => self.cue_golden_enter(enhanced),
            MILESTONE_OPTIMAL => self.cue_optimal(enhanced),
            MILESTONE_GOLDEN_LAST_MIN => self.cue_golden_last_min(enhanced),
            MILESTONE_GOLDEN_LAST_30S => self.cue_golden_last_30s(enhanced),
            MILESTONE_OVERDUE => self.cue_overdue(enhanced),
            MILESTONE_BEDTIME_WINDDOWN => self.cue_bedtime_winddown(enhanced),
            MILESTONE_BEDTIME_LAST_CALL => self.cue_bedtime_last_call(enhanced),
            MILESTONE_BEDTIME_OVERDUE => self.cue_bedtime_overdue(enhanced),
            _ => (),
        }
        self.nudge_timer = 0.0;
    }

    fn cue_golden_enter(&mut self, enhanced: bool) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::GOLD.glow,
                peek: Some(PeekSpec { amplitude: 21.0, duration: 2.9, wiggle: 0.0 }),
                ripple: RippleSpec { inward: 158.0, along: 315.0, intensity: 0.78, duration: 2.2 },
                burst: Some(BurstSpec { beats: 2, spacing: 0.72, peak: 0.72, duration: 2.4 }),
                shimmer: Sweep::Double(1.4),
            });
        } else {
            self.play_cue(Cue {
                color: Palette::GOLD.glow,
                peek: Some(PeekSpec { amplitude: 10.0, duration: 2.3, wiggle: 0.0 }),
                ripple: RippleSpec { inward: 86.0, along: 184.0, intensity: 0.36, duration: 2.2 },
                burst: None,
                shimmer: Sweep::Single(1.1),
            });
        }
    }

    fn cue_optimal(&mut self, enhanced: bool) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::GOLD.glow,
                peek: Some(PeekSpec { amplitude: 26.0, duration: 3.2, wiggle: 0.0 }),
                ripple: RippleSpec { inward: 174.0, along: 355.0, intensity: 0.88, duration: 2.2 },
                burst: Some(BurstSpec { beats: 3, spacing: 0.68, peak: 0.85, duration: 3.0 }),
                shimmer: Sweep::Double(1.6),
            });
            for _ in 0..3 {
                self.spawn_golden_ember(0.2, true);
            }
        } else {
            self.play_cue(Cue {
                color: Palette::GOLD.glow,
                peek: Some(PeekSpec { amplitude: 12.5, duration: 2.6, wiggle: 0.0 }),
                ripple: RippleSpec { inward: 104.0, along: 210.0, intensity: 0.44, duration: 2.4 },
                burst: None,
                shimmer: Sweep::Single(1.3),
            });
        }
    }

    fn cue_golden_last_min(&mut self, enhanced: bool) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::AMBER.glow,
                peek: Some(PeekSpec { amplitude: 28.0, duration: 3.1, wiggle: 4.5 }),
                ripple: RippleSpec { inward: 182.0, along: 380.0, intensity: 0.94, duration: 2.2 },
                burst: Some(BurstSpec { beats: 3, spacing: 0.62, peak: 0.92, duration: 2.9 }),
                shimmer: Sweep::Double(1.6),
            });
            for _ in 0..5 {
                self.spawn_golden_ember(0.35, true);
            }
        } else {
            self.play_cue(Cue {
                color: Palette::AMBER.glow,
                peek: Some(PeekSpec { amplitude: 15.0, duration: 2.6, wiggle: 2.6 }),
                ripple: RippleSpec { inward: 118.0, along: 230.0, intensity: 0.52, duration: 2.5 },
                burst: None,
                shimmer: Sweep::Double(1.35),
            });
            for _ in 0..3 {
                self.spawn_golden_ember(0.25, false);
            }
        }
    }

    fn cue_golden_last_30s(&mut self, enhanced: bool) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::AMBER.glow,
                peek: Some(PeekSpec { amplitude: 25.0, duration: 2.6, wiggle: 5.2 }),
                ripple: RippleSpec { inward: 176.0, along: 360.0, intensity: 0.90, duration: 2.0 },
                burst: Some(BurstSpec { beats: 2, spacing: 0.58, peak: 0.88, duration: 2.2 }),
                shimmer: Sweep::Double(1.3),
            });
            for _ in 0..4 {
                self.spawn_golden_ember(0.75, true);
            }
        } else {
            self.play_cue(Cue {
                color: Palette::AMBER.glow,
                peek: Some(PeekSpec { amplitude: 14.0, duration: 2.25, wiggle: 3.5 }),
                ripple: RippleSpec { inward: 112.0, along: 218.0, intensity: 0.50, duration: 2.2 },
                burst: None,
                shimmer: Sweep::Single(1.0),
            });
            for _ in 0..2 {
                self.spawn_golden_ember(0.7, false);
            }
        }
    }

    fn cue_overdue(&mut self, enhanced: bool) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::RED.glow,
                peek: Some(PeekSpec { amplitude: 26.0, duration: 3.1, wiggle: 4.0 }),
                ripple: RippleSpec { inward: 178.0, along: 365.0, intensity: 0.90, duration: 2.2 },
                burst: Some(BurstSpec { beats: 3, spacing: 0.68, peak: 0.88, duration: 3.0 }),
                shimmer: Sweep::Double(1.5),
            });
            for _ in 0..4 {
                self.spawn_ember(WorkPhase::Overdue1, 0.25, true);
            }
        } else {
            self.play_cue(Cue {
                color: Palette::RED.glow,
                peek: Some(PeekSpec { amplitude: 12.0, duration: 2.5, wiggle: 1.2 }),
                ripple: RippleSpec { inward: 100.0, along: 200.0, intensity: 0.42, duration: 2.3 },
                burst: None,
                shimmer: Sweep::None,
            });
        }
    }

    fn cue_bedtime_winddown(&mut self, enhanced: bool) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::TWILIGHT.glow,
                peek: Some(PeekSpec { amplitude: 19.0, duration: 3.2, wiggle: 0.0 }),
                ripple: RippleSpec { inward: 158.0, along: 325.0, intensity: 0.76, duration: 2.6 },
                burst: Some(BurstSpec { beats: 2, spacing: 0.90, peak: 0.68, duration: 3.0 }),
                shimmer: Sweep::Single(1.5),
            });
        } else {
            self.play_cue(Cue {
                color: Palette::TWILIGHT.glow,
                peek: Some(PeekSpec { amplitude: 9.5, duration: 2.6, wiggle: 0.0 }),
                ripple: RippleSpec { inward: 92.0, along: 196.0, intensity: 0.38, duration: 2.6 },
                burst: None,
                shimmer: Sweep::Single(1.3),
            });
        }
    }

    fn cue_bedtime_last_call(&mut self, enhanced: bool) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::TWILIGHT.glow,
                peek: Some(PeekSpec { amplitude: 24.0, duration: 3.5, wiggle: 0.0 }),
                ripple: RippleSpec { inward: 174.0, along: 360.0, intensity: 0.86, duration: 2.6 },
                burst: Some(BurstSpec { beats: 3, spacing: 0.85, peak: 0.82, duration: 3.5 }),
                shimmer: Sweep::Double(1.7),
            });
            for _ in 0..4 {
                self.spawn_twilight_ember(0.45, true);
            }
        } else {
            self.play_cue(Cue {
                color: Palette::TWILIGHT.glow,
                peek: Some(PeekSpec { amplitude: 12.0, duration: 2.8, wiggle: 0.0 }),
                ripple: RippleSpec { inward: 114.0, along: 228.0, intensity: 0.48, duration: 2.8 },
                burst: None,
                shimmer: Sweep::Double(1.5),
            });
            for _ in 0..2 {
                self.spawn_twilight_ember(0.4, false);
            }
        }
    }

    fn cue_bedtime_overdue(&mut self, enhanced: bool) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::MIDNIGHT.glow,
                peek: Some(PeekSpec { amplitude: 18.0, duration: 3.0, wiggle: 0.0 }),
                ripple: RippleSpec { inward: 172.0, along: 355.0, intensity: 0.84, duration: 2.6 },
                burst: Some(BurstSpec { beats: 2, spacing: 0.85, peak: 0.80, duration: 3.0 }),
                shimmer: Sweep::Double(1.6),
            });
        } else {
            self.play_cue(Cue {
                color: Palette::MIDNIGHT.glow,
                peek: None,
                ripple: RippleSpec { inward: 118.0, along: 232.0, intensity: 0.46, duration: 2.7 },
                burst: None,
                shimmer: Sweep::Single(1.4),
            });
        }
    }

    pub fn ripples(&self) -> &[Ripple] {
        &self.ripples
    }

    pub fn embers(&self) -> &[Ember] {
        &self.embers
    }

    #[cfg(test)]
    pub fn needs_high_fps(&self, worked: u64, hovered: bool, overlay_animating: bool) -> bool {
        self.needs_high_fps_with_bedtime(worked, hovered, overlay_animating, BedtimeVisual::None)
    }

    pub fn needs_high_fps_with_bedtime(
        &self,
        worked: u64,
        hovered: bool,
        overlay_animating: bool,
        bedtime: BedtimeVisual,
    ) -> bool {
        let hover_target = if hovered { 1.0 } else { 0.0 };
        if overlay_animating
            || (self.presence != PresenceVisual::Away
                && (self.hover_t - hover_target).abs() > 0.001)
        {
            return true;
        }
        if self.presence != PresenceVisual::Present {
            return self.palette_t < 1.0
                || self.idle_nudge.is_some()
                || self.shimmer.is_some()
                || (!hovered && self.peek_inward > 0.05);
        }
        if !matches!(bedtime, BedtimeVisual::None) {
            return true;
        }
        if WorkPhase::from_worked_with_config(worked, self.focus) != WorkPhase::Work {
            return true;
        }
        self.last_tone == AWAY_TONE
            || self.palette_t < 1.0
            || self.fuse_alpha > 0.005
            || self.shimmer.is_some()
            || self.edge_flash.is_some()
            || !self.ripples.is_empty()
            || !self.embers.is_empty()
            || (!hovered
                && (self.peek.is_some()
                    || self.base_inward > 0.05
                    || self.peek_inward > 0.05
                    || self.peek_along.abs() > 0.05
                    || self.patrol_current.abs() > 0.05))
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        dt: f32,
        worked: u64,
        level: VisualCueLevel,
        hovered: bool,
        cursor_near: bool,
        dragging: bool,
        patrol_min: f32,
        patrol_max: f32,
    ) -> VisualFrame {
        self.step_with_bedtime(
            dt,
            worked,
            level,
            hovered,
            cursor_near,
            dragging,
            patrol_min,
            patrol_max,
            BedtimeVisual::None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_with_bedtime(
        &mut self,
        dt: f32,
        worked: u64,
        level: VisualCueLevel,
        hovered: bool,
        cursor_near: bool,
        dragging: bool,
        patrol_min: f32,
        patrol_max: f32,
        bedtime: BedtimeVisual,
    ) -> VisualFrame {
        let dt = dt.clamp(0.0, 0.12);
        self.clock += dt;
        self.advance_hover(dt, hovered && !dragging);
        if self.presence != PresenceVisual::Present {
            return self.step_presence(dt, worked, hovered, cursor_near, dragging);
        }

        let input = MotionInput { hovered, cursor_near, dragging, patrol_min, patrol_max };
        let state = self.resolve_phase(dt, worked, level, bedtime);
        self.apply_phase_transition(state);

        self.advance_fuse(dt, state, dragging);
        self.advance_breath(dt, state);
        self.advance_phase_palette(dt, state);
        self.advance_lean(dt, state, input);

        // Cue bursts originate at the pre-patrol position and consume RNG before patrol.
        if !dragging && !hovered {
            self.advance_nudges(dt, state, cursor_near);
        }
        self.advance_patrol(dt, state, input);
        self.advance_peek(dt, input);
        let shimmer = self.advance_shimmer(dt);
        self.advance_ripples(dt);
        if !dragging {
            self.emit_ambient_embers(dt, state);
        }
        self.advance_embers(dt);
        self.advance_flash(dt);
        self.compose_frame(state, input, shimmer)
    }

    fn resolve_phase(
        &mut self,
        dt: f32,
        worked: u64,
        level: VisualCueLevel,
        bedtime: BedtimeVisual,
    ) -> FramePhase {
        // Track smooth sub-second progression so the shrinking golden fuse glides at 40 FPS
        if worked != self.last_worked_sec {
            self.last_worked_sec = worked;
            self.subsec_accum = 0.0;
        } else if dt > 0.0 {
            self.subsec_accum = (self.subsec_accum + dt).min(0.999);
        }
        let worked_f = worked as f32 + self.subsec_accum;

        let phase = WorkPhase::from_worked_with_config(worked, self.focus);
        let enhanced = level.is_enhanced();
        let golden_finale = !bedtime.takes_over()
            && phase == WorkPhase::Golden
            && worked >= self.focus.golden_finale_start_secs();
        let golden_final_30 = golden_finale && worked >= self.focus.golden_final_30_start_secs();
        let finale_urgency = if let BedtimeVisual::LastCall { ratio } = bedtime {
            (1.0 - ratio).clamp(0.0, 1.0)
        } else if golden_finale {
            ((worked_f - self.focus.golden_finale_start_secs() as f32)
                / self.focus.golden_finale_secs() as f32)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let insistence = if let BedtimeVisual::PastBedtime { intensity, .. } = bedtime {
            intensity.clamp(0.0, 1.0)
        } else if worked > self.focus.overdue_stage3_secs() {
            ((worked - self.focus.overdue_stage3_secs()) as f32 / (20.0 * 60.0)).clamp(0.0, 1.0)
        } else {
            0.0
        };

        FramePhase {
            worked,
            phase,
            bedtime,
            enhanced,
            golden_finale,
            golden_final_30,
            finale_urgency,
            insistence,
        }
    }

    fn apply_phase_transition(&mut self, state: FramePhase) {
        let FramePhase { phase, bedtime, .. } = state;
        let target_tone = match bedtime {
            BedtimeVisual::PastBedtime { .. } => 4,
            BedtimeVisual::LastCall { .. } => 3,
            BedtimeVisual::WindDown if phase == WorkPhase::Work => 3,
            _ => phase.tone_index(),
        };
        if target_tone != self.last_tone {
            self.transition_to_tone(target_tone);
            if !bedtime.takes_over() && phase == WorkPhase::Overdue1 && self.peek.is_none() {
                self.nudge_timer = 0.0;
            }
        }
        // Abandon the path even while dragging or hovered. Keep the current
        // offset until movement resumes so the capsule can glide home.
        if !state.patrolling() {
            self.patrol_start = 0.0;
            self.patrol_target = 0.0;
            self.patrol_t = 1.0;
        }
    }

    fn advance_fuse(&mut self, dt: f32, state: FramePhase, dragging: bool) {
        let FramePhase { bedtime, golden_finale, finale_urgency, .. } = state;
        let in_bedtime_fuse = matches!(bedtime, BedtimeVisual::LastCall { .. });
        if let BedtimeVisual::LastCall { ratio } = bedtime {
            self.fuse_ratio = ratio.clamp(0.0, 1.0);
        } else if golden_finale {
            self.fuse_ratio = (1.0 - finale_urgency).clamp(0.0, 1.0);
        }
        let fuse_target = if (golden_finale || in_bedtime_fuse) && !dragging {
            1.0
        } else {
            0.0
        };
        let fuse_speed = if fuse_target > self.fuse_alpha {
            1.0 / 0.65
        } else {
            1.0 / 0.35
        };
        if (self.fuse_alpha - fuse_target).abs() <= fuse_speed * dt {
            self.fuse_alpha = fuse_target;
        } else if self.fuse_alpha < fuse_target {
            self.fuse_alpha += fuse_speed * dt;
        } else {
            self.fuse_alpha -= fuse_speed * dt;
        }
    }

    fn advance_breath(&mut self, dt: f32, state: FramePhase) {
        let FramePhase { phase, bedtime, finale_urgency, insistence, .. } = state;
        // Integrate breath phase monotonically so accelerating Golden Finale never phase-jumps
        let breath_period = match bedtime {
            BedtimeVisual::PastBedtime { .. } => 5.2,
            BedtimeVisual::LastCall { .. } => 4.8 - 1.2 * smoothstep(finale_urgency),
            BedtimeVisual::WindDown if phase == WorkPhase::Work => 5.4,
            _ => match phase {
                WorkPhase::Work => 4.0,
                WorkPhase::Golden => 4.0 - 2.65 * smoothstep(finale_urgency),
                WorkPhase::Overdue1 => 3.1,
                WorkPhase::Overdue2 => 2.3,
                WorkPhase::Overdue3 => 1.75 - insistence * 0.3,
            },
        };
        self.breath_phase = (self.breath_phase + dt / breath_period).fract();
    }

    fn advance_phase_palette(&mut self, dt: f32, state: FramePhase) {
        let base = self.advance_palette(dt);
        self.last_palette = if matches!(state.bedtime, BedtimeVisual::LastCall { .. }) {
            base.lerp(Palette::MIDNIGHT, smoothstep(state.finale_urgency))
        } else if state.golden_finale {
            base.lerp(Palette::AMBER, smoothstep(state.finale_urgency))
        } else {
            base
        };
    }

    fn advance_lean(&mut self, dt: f32, state: FramePhase, input: MotionInput) {
        // Hold the capsule under the cursor; dragging takes precedence over hover.
        if input.hovered && !input.dragging {
            return;
        }
        let target = if input.dragging {
            0.0
        } else {
            self.lean_target(state, input.cursor_near)
        };
        self.base_inward += (target - self.base_inward) * (1.0 - (-dt * 6.0).exp());
    }

    fn lean_target(&self, state: FramePhase, cursor_near: bool) -> f32 {
        let FramePhase { phase, bedtime, enhanced, finale_urgency, insistence, .. } = state;
        let bob = |angle: f32, amplitude: f32| {
            if cursor_near {
                0.0
            } else {
                angle.sin() * amplitude
            }
        };
        match bedtime {
            BedtimeVisual::LastCall { .. } => {
                let base = if enhanced { 2.2 } else { 1.2 }
                    + (if enhanced { 5.2 } else { 3.0 }) * smoothstep(finale_urgency);
                (base + bob(self.breath_phase * TAU, 0.9)).max(0.0)
            }
            BedtimeVisual::PastBedtime { .. } => {
                let base = (if enhanced { 6.0 } else { 3.5 }) + insistence * 4.5;
                (base + bob(self.breath_phase * TAU, 1.1)).max(0.0)
            }
            _ => match phase {
                WorkPhase::Golden if state.golden_finale => {
                    let base = if enhanced { 2.8 } else { 1.6 }
                        + (if enhanced { 6.4 } else { 3.8 }) * smoothstep(finale_urgency);
                    (base + bob(self.breath_phase * TAU, 1.1 + finale_urgency)).max(0.0)
                }
                WorkPhase::Overdue2 => {
                    let base = if enhanced { 9.5 } else { 5.5 };
                    base + bob(self.clock * TAU / 2.6, 2.0)
                }
                WorkPhase::Overdue3 => {
                    let base = if enhanced { 17.5 } else { 12.0 } + insistence * 12.0;
                    base + bob(self.clock * TAU / 1.85, 3.0 + insistence * 2.5)
                }
                _ => 0.0,
            },
        }
    }

    fn advance_nudges(&mut self, dt: f32, state: FramePhase, cursor_near: bool) {
        let FramePhase { phase, bedtime, enhanced, finale_urgency, insistence, .. } = state;
        match bedtime {
            BedtimeVisual::PastBedtime { intensity, .. } => {
                let interval = if enhanced { 34.0 } else { 52.0 };
                if self.nudge_due(dt, interval, cursor_near) {
                    self.nudge_past_bedtime(enhanced, intensity);
                }
            }
            BedtimeVisual::LastCall { ratio } => {
                let interval = if enhanced { 18.0 } else { 20.0 };
                if ratio < 0.2 {
                    if self.nudge_due(dt, interval, cursor_near) {
                        self.nudge_last_call(enhanced, finale_urgency);
                    }
                } else {
                    self.nudge_timer = 0.0;
                }
            }
            _ => match phase {
                WorkPhase::Golden if state.golden_final_30 => {
                    if self.nudge_due(dt, 15.0, cursor_near) {
                        self.nudge_final_30(enhanced, finale_urgency);
                    }
                }
                WorkPhase::Golden if enhanced && !state.golden_finale => {
                    if self.nudge_due(dt, 75.0, cursor_near) {
                        self.nudge_golden();
                    }
                }
                // The first two overdue stages still cue near the cursor.
                WorkPhase::Overdue1 => {
                    let interval = if enhanced { 65.0 } else { 160.0 };
                    if self.nudge_due(dt, interval, false) {
                        self.nudge_overdue1(enhanced);
                    }
                }
                WorkPhase::Overdue2 => {
                    let interval = if enhanced { 36.0 } else { 68.0 };
                    if self.nudge_due(dt, interval, false) {
                        self.nudge_overdue2(enhanced);
                    }
                }
                WorkPhase::Overdue3 => {
                    let base_interval = if enhanced { 19.0 } else { 27.0 };
                    let interval = (base_interval - insistence * 7.0).max(12.0);
                    if self.nudge_due(dt, interval, cursor_near) {
                        self.nudge_overdue3(enhanced, insistence);
                    }
                }
                WorkPhase::Work | WorkPhase::Golden => self.nudge_timer = 0.0,
            },
        }
    }

    fn nudge_due(&mut self, dt: f32, interval: f32, deferred: bool) -> bool {
        self.nudge_timer += dt;
        if self.nudge_timer >= interval && !deferred {
            self.nudge_timer = 0.0;
            true
        } else {
            false
        }
    }

    fn nudge_past_bedtime(&mut self, enhanced: bool, intensity: f32) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::MIDNIGHT.glow,
                peek: None,
                ripple: RippleSpec {
                    inward: (138.0 + intensity * 28.0).min(176.0),
                    along: 295.0 + intensity * 55.0,
                    intensity: 0.74,
                    duration: 2.6,
                },
                burst: Some(BurstSpec {
                    beats: 2,
                    spacing: 0.80,
                    peak: (0.64 + intensity * 0.16).min(0.82),
                    duration: 2.6,
                }),
                shimmer: Sweep::Double(1.6),
            });
        } else {
            self.play_cue(Cue {
                color: Palette::MIDNIGHT.glow,
                peek: None,
                ripple: RippleSpec {
                    inward: (104.0 + intensity * 28.0) * 0.95,
                    along: (215.0 + intensity * 45.0) * 0.95,
                    intensity: 0.38,
                    duration: 2.7,
                },
                burst: None,
                shimmer: Sweep::Single(1.5),
            });
        }
    }

    fn nudge_last_call(&mut self, enhanced: bool, finale_urgency: f32) {
        let color = Palette::TWILIGHT
            .glow
            .lerp(Palette::MIDNIGHT.glow, finale_urgency);
        if enhanced {
            self.play_cue(Cue {
                color,
                peek: None,
                ripple: RippleSpec { inward: 152.0, along: 315.0, intensity: 0.76, duration: 2.4 },
                burst: Some(BurstSpec { beats: 2, spacing: 0.72, peak: 0.68, duration: 2.4 }),
                shimmer: Sweep::Double(1.4),
            });
        } else {
            self.play_cue(Cue {
                color,
                peek: None,
                ripple: RippleSpec { inward: 104.5, along: 214.0, intensity: 0.40, duration: 2.4 },
                burst: None,
                shimmer: Sweep::Single(1.3),
            });
        }
    }

    fn nudge_final_30(&mut self, enhanced: bool, finale_urgency: f32) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::AMBER.glow,
                peek: Some(PeekSpec { amplitude: 18.0, duration: 2.1, wiggle: 3.8 }),
                ripple: RippleSpec { inward: 164.0, along: 335.0, intensity: 0.84, duration: 2.0 },
                burst: Some(BurstSpec { beats: 2, spacing: 0.52, peak: 0.78, duration: 2.0 }),
                shimmer: Sweep::Double(1.3),
            });
            for _ in 0..3 {
                self.spawn_golden_ember(finale_urgency, true);
            }
        } else {
            self.play_cue(Cue {
                color: Palette::AMBER.glow,
                peek: Some(PeekSpec { amplitude: 10.5, duration: 1.9, wiggle: 2.5 }),
                ripple: RippleSpec { inward: 110.0, along: 216.0, intensity: 0.46, duration: 2.0 },
                burst: None,
                shimmer: Sweep::Double(1.15),
            });
            for _ in 0..2 {
                self.spawn_golden_ember(finale_urgency, false);
            }
        }
    }

    fn nudge_golden(&mut self) {
        self.play_cue(Cue {
            color: Palette::GOLD.glow,
            peek: Some(PeekSpec { amplitude: 14.0, duration: 2.2, wiggle: 0.0 }),
            ripple: RippleSpec { inward: 142.0, along: 290.0, intensity: 0.68, duration: 2.2 },
            burst: Some(BurstSpec { beats: 1, spacing: 0.0, peak: 0.52, duration: 1.8 }),
            shimmer: Sweep::Single(1.25),
        });
    }

    fn nudge_overdue1(&mut self, enhanced: bool) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::RED.glow,
                peek: Some(PeekSpec { amplitude: 20.0, duration: 2.5, wiggle: 2.5 }),
                ripple: RippleSpec { inward: 156.0, along: 320.0, intensity: 0.78, duration: 2.1 },
                burst: Some(BurstSpec { beats: 2, spacing: 0.65, peak: 0.68, duration: 2.2 }),
                shimmer: Sweep::Double(1.3),
            });
        } else {
            self.play_cue(Cue {
                color: Palette::RED.glow,
                peek: Some(PeekSpec { amplitude: 9.9, duration: 2.3, wiggle: 1.2 }),
                ripple: RippleSpec { inward: 79.0, along: 166.5, intensity: 0.30, duration: 2.1 },
                burst: None,
                shimmer: Sweep::None,
            });
        }
    }

    fn nudge_overdue2(&mut self, enhanced: bool) {
        if enhanced {
            self.play_cue(Cue {
                color: Palette::RED.glow,
                peek: Some(PeekSpec { amplitude: 24.0, duration: 2.6, wiggle: 4.8 }),
                ripple: RippleSpec { inward: 168.0, along: 345.0, intensity: 0.84, duration: 2.2 },
                burst: Some(BurstSpec { beats: 2, spacing: 0.60, peak: 0.80, duration: 2.2 }),
                shimmer: Sweep::Double(1.3),
            });
        } else {
            self.play_cue(Cue {
                color: Palette::RED.glow,
                peek: Some(PeekSpec { amplitude: 16.0, duration: 2.4, wiggle: 3.8 }),
                ripple: RippleSpec { inward: 112.0, along: 230.0, intensity: 0.44, duration: 2.3 },
                burst: None,
                shimmer: Sweep::Single(1.1),
            });
        }
    }

    fn nudge_overdue3(&mut self, enhanced: bool, insistence: f32) {
        if enhanced {
            let lunge = (24.0 + insistence * 16.0) * 1.18;
            self.play_cue(Cue {
                color: Palette::RED.glow,
                peek: Some(PeekSpec {
                    amplitude: lunge,
                    duration: 2.6,
                    wiggle: (6.0 + insistence * 3.5) * 1.15,
                }),
                ripple: RippleSpec {
                    inward: (160.0 + insistence * 22.0).min(184.0),
                    along: 330.0 + insistence * 55.0,
                    intensity: 0.90,
                    duration: 2.3,
                },
                burst: Some(BurstSpec { beats: 2, spacing: 0.55, peak: 0.90, duration: 2.2 }),
                shimmer: Sweep::Double(1.5),
            });
            for _ in 0..4 {
                self.spawn_ember(WorkPhase::Overdue3, insistence, true);
            }
        } else {
            let lunge = 22.0 + insistence * 16.0;
            self.play_cue(Cue {
                color: Palette::RED.glow,
                peek: Some(PeekSpec {
                    amplitude: lunge,
                    duration: 2.5,
                    wiggle: 5.5 + insistence * 3.5,
                }),
                ripple: RippleSpec {
                    inward: 132.0 + insistence * 24.0,
                    along: 255.0 + insistence * 45.0,
                    intensity: 0.58,
                    duration: 2.4,
                },
                burst: None,
                shimmer: Sweep::Double(1.4),
            });
            for _ in 0..3 {
                self.spawn_ember(WorkPhase::Overdue3, insistence, false);
            }
        }
    }

    fn advance_patrol(&mut self, dt: f32, state: FramePhase, input: MotionInput) {
        if input.dragging || input.hovered {
            return;
        }
        if !state.patrolling() {
            if self.patrol_current != 0.0 {
                self.patrol_current *= (-dt * 5.0).exp();
                if self.patrol_current.abs() <= 0.05 {
                    self.patrol_current = 0.0;
                }
            }
            return;
        }
        if input.cursor_near {
            return;
        }
        if self.patrol_t < 1.0 {
            self.patrol_t = (self.patrol_t + dt / self.patrol_duration).min(1.0);
            let e = ease_in_out_cubic(self.patrol_t);
            self.patrol_current = self.patrol_start + (self.patrol_target - self.patrol_start) * e;
        } else {
            self.patrol_cooldown -= dt;
            if self.patrol_cooldown <= 0.0 {
                self.start_patrol(state.insistence, input.patrol_min, input.patrol_max);
            }
        }
    }

    fn start_patrol(&mut self, insistence: f32, patrol_min: f32, patrol_max: f32) {
        let span = (110.0 + insistence * 110.0).min((patrol_max - patrol_min) * 0.45);
        let raw = if span > 24.0 {
            let dir = if self.patrol_current > 10.0 {
                -1.0
            } else if self.patrol_current < -10.0 {
                1.0
            } else if self.next_f32() > 0.5 {
                1.0
            } else {
                -1.0
            };
            let dist = (0.55 + 0.45 * self.next_f32()) * span;
            (self.patrol_current + dir * dist).clamp(patrol_min, patrol_max)
        } else {
            0.0
        };
        self.patrol_start = self.patrol_current;
        self.patrol_target = raw;
        self.patrol_t = 0.0;
        self.patrol_duration = 1.6 + self.next_f32() * 1.1;
        self.patrol_cooldown = (11.0 - insistence * 4.5).max(5.5) + self.next_f32() * 4.0;
    }

    fn advance_peek(&mut self, dt: f32, input: MotionInput) {
        let MotionInput { dragging, hovered, cursor_near, .. } = input;
        if dragging {
            self.peek = None;
            self.peek_inward = 0.0;
            self.peek_along = 0.0;
        } else if hovered {
            // If a milestone just queued a fresh peek while the user is already hovering, drop the
            // displacement (ripples & shimmer still play) and hold any in-flight peek steady.
            if self.peek.is_some_and(|p| p.age == 0.0) {
                self.peek = None;
            }
        } else {
            let (target_inward, target_along) = if let Some(mut p) = self.peek {
                p.age += dt;
                if p.age >= p.duration {
                    self.peek = None;
                    (0.0, 0.0)
                } else {
                    let sample = p.sample();
                    self.peek = Some(p);
                    if cursor_near {
                        (sample.0 * 0.55, 0.0)
                    } else {
                        sample
                    }
                }
            } else {
                (0.0, 0.0)
            };
            let follow = 1.0 - (-dt * 14.0).exp();
            self.peek_inward += (target_inward - self.peek_inward) * follow;
            self.peek_along += (target_along - self.peek_along) * follow;
            if self.peek.is_none() && self.peek_inward.abs() <= 0.05 {
                self.peek_inward = 0.0;
            }
            if self.peek.is_none() && self.peek_along.abs() <= 0.05 {
                self.peek_along = 0.0;
            }
        }
    }

    fn advance_ripples(&mut self, dt: f32) {
        for ripple in &mut self.ripples {
            ripple.age += dt;
        }
        self.ripples.retain(|r| r.age < r.duration);
    }

    fn emit_ambient_embers(&mut self, dt: f32, state: FramePhase) {
        let FramePhase { phase, enhanced, finale_urgency, insistence, .. } = state;
        let (rate, limit, twilight_depth) = match state.bedtime {
            BedtimeVisual::LastCall { ratio } if ratio < 0.25 => {
                (if enhanced { 0.90 } else { 0.55 }, 3, Some(finale_urgency))
            }
            BedtimeVisual::LastCall { .. } => (0.0, 0, None),
            BedtimeVisual::PastBedtime { intensity, .. } => (
                (0.55 + intensity * 0.75) * if enhanced { 1.25 } else { 1.0 },
                5,
                Some(0.5 + 0.5 * intensity),
            ),
            _ => match phase {
                WorkPhase::Golden if state.golden_final_30 => {
                    (if enhanced { 1.25 } else { 0.72 }, 4, None)
                }
                WorkPhase::Overdue2 => (if enhanced { 1.25 } else { 0.75 }, 6, None),
                WorkPhase::Overdue3 => {
                    ((2.6 + insistence * 2.4) * if enhanced { 1.25 } else { 1.0 }, 16, None)
                }
                _ => (0.0, 0, None),
            },
        };
        if rate > 0.0 {
            self.ember_accum += dt * rate;
            while self.ember_accum >= 1.0 {
                self.ember_accum -= 1.0;
                if self.embers.len() >= limit {
                    continue;
                }
                if let Some(depth) = twilight_depth {
                    self.spawn_twilight_ember(depth, enhanced);
                } else if state.golden_final_30 {
                    self.spawn_golden_ember(finale_urgency, enhanced);
                } else {
                    self.spawn_ember(phase, insistence, enhanced);
                }
            }
        } else {
            self.ember_accum = 0.0;
        }
    }

    fn advance_embers(&mut self, dt: f32) {
        for ember in &mut self.embers {
            ember.age += dt;
            ember.inward += ember.v_inward * dt;
            ember.along += ember.v_along * dt
                + (ember.age * 2.4 + ember.sway_phase).sin() * ember.sway_amp * dt;
            // Gentle air drag
            ember.v_inward *= (-dt * 0.45).exp();
        }
        self.embers.retain(|e| e.age < e.life);
    }

    fn advance_flash(&mut self, dt: f32) {
        if let Some(flash) = &mut self.edge_flash {
            flash.age += dt;
            if flash.age >= flash.duration {
                self.edge_flash = None;
            }
        }
    }

    fn breathing_glow(&self, state: FramePhase) -> f32 {
        let FramePhase { phase, bedtime, enhanced, finale_urgency, insistence, .. } = state;
        let wave = || 0.5 - 0.5 * (self.breath_phase * TAU).cos();
        let breath = match bedtime {
            BedtimeVisual::LastCall { .. } => 0.24 + (0.44 + 0.18 * finale_urgency) * wave(),
            BedtimeVisual::PastBedtime { intensity, .. } => 0.28 + 0.16 * intensity + 0.42 * wave(),
            BedtimeVisual::WindDown if phase == WorkPhase::Work => 0.10 + 0.22 * wave(),
            _ => match phase {
                WorkPhase::Work => 0.0,
                WorkPhase::Golden => {
                    let base = 0.24 + 0.18 * finale_urgency;
                    let amp = 0.52 + 0.24 * finale_urgency;
                    base + amp * wave()
                }
                WorkPhase::Overdue1 => 0.32 + 0.56 * wave(),
                WorkPhase::Overdue2 => 0.36 + 0.68 * heartbeat_wave(self.breath_phase),
                WorkPhase::Overdue3 => {
                    0.55 + (0.65 + insistence * 0.25) * heartbeat_wave(self.breath_phase)
                }
            },
        };
        breath * if enhanced { 1.32 } else { 1.0 }
    }

    fn edge_ribbon(&self, state: FramePhase) -> (f32, Rgb) {
        let FramePhase { phase, bedtime, enhanced, insistence, .. } = state;
        let ambient_ribbon = match bedtime {
            BedtimeVisual::PastBedtime { intensity, .. } => {
                let wave = 0.5 - 0.5 * (self.breath_phase * TAU).cos();
                ((0.16 + intensity * 0.24) + 0.10 * wave) * if enhanced { 1.25 } else { 1.0 }
            }
            BedtimeVisual::LastCall { .. } => 0.0,
            _ => match phase {
                WorkPhase::Overdue1 if enhanced => {
                    let wave = 0.5 - 0.5 * (self.breath_phase * TAU).cos();
                    0.08 + 0.07 * wave
                }
                WorkPhase::Overdue2 => {
                    (0.14 + 0.12 * heartbeat_wave(self.breath_phase))
                        * if enhanced { 1.35 } else { 1.0 }
                }
                WorkPhase::Overdue3 => {
                    let pulse = 0.5 + 0.5 * (self.clock * TAU / 2.8).sin();
                    ((0.30 + insistence * 0.28) + 0.24 * pulse) * if enhanced { 1.28 } else { 1.0 }
                }
                _ => 0.0,
            },
        }
        .min(0.95);
        if let Some(flash) = self.edge_flash {
            let level = flash.sample();
            if level > ambient_ribbon {
                return (level.min(0.95), flash.color);
            }
        }
        (ambient_ribbon, self.last_palette.glow)
    }

    fn compose_frame(
        &self,
        state: FramePhase,
        input: MotionInput,
        shimmer: Option<f32>,
    ) -> VisualFrame {
        let FramePhase { worked, phase, bedtime, enhanced, finale_urgency, insistence, .. } = state;
        let MotionInput { dragging, patrol_min, patrol_max, .. } = input;
        let palette = self.last_palette;
        let hover_boost = ease_out_cubic(self.hover_t);
        let glow_level = (self.breathing_glow(state) + hover_boost * 0.28).min(1.5);
        let (edge_ribbon, edge_ribbon_color) = self.edge_ribbon(state);
        let capsule_inward = if dragging {
            0.0
        } else {
            self.base_inward + self.peek_inward
        };
        let capsule_along = if dragging {
            0.0
        } else {
            (self.patrol_current + self.peek_along).clamp(patrol_min, patrol_max)
        };

        let fill_ratio = match bedtime {
            BedtimeVisual::LastCall { ratio } => ratio.clamp(0.0, 1.0),
            BedtimeVisual::PastBedtime { snooze_ratio, .. } => snooze_ratio.clamp(0.0, 1.0),
            _ => (worked as f32 / self.focus.limit_secs().max(1) as f32).clamp(0.0, 1.0),
        };

        let golden_fuse_alpha = ease_out_cubic(self.fuse_alpha) * if enhanced { 1.15 } else { 1.0 };
        let aura_visible = !dragging
            && (glow_level > 0.02
                || !self.ripples.is_empty()
                || !self.embers.is_empty()
                || edge_ribbon > 0.01
                || self.fuse_alpha > 0.01);

        VisualFrame {
            palette,
            phase,
            worked,
            fill_ratio,
            glow_level,
            capsule_inward,
            capsule_along,
            shimmer,
            edge_ribbon,
            edge_ribbon_color,
            finale_urgency,
            golden_fuse_ratio: self.fuse_ratio,
            golden_fuse_alpha: golden_fuse_alpha.min(1.15),
            hover_t: hover_boost,
            hover_boost,
            insistence,
            aura_visible,
        }
    }

    fn step_presence(
        &mut self,
        dt: f32,
        worked: u64,
        hovered: bool,
        cursor_near: bool,
        dragging: bool,
    ) -> VisualFrame {
        let mut palette = self.advance_palette(dt);
        let mut shimmer = self.advance_shimmer(dt);
        let mut glow = 0.0;
        let mut peek_target = 0.0;
        let mut edge_ribbon = 0.0;
        let mut edge_ribbon_color = palette.glow;
        let returning = self.presence == PresenceVisual::Returning;
        self.ripples.clear();

        if let Some(nudge) = &mut self.idle_nudge {
            nudge.age += dt;
            let enhanced = nudge.level.is_enhanced();
            // Leave a gap between the capsule flashes; the wider edge waves can
            // still trail softly behind each new wavefront.
            let (starts, wave_duration, flash_duration): (&[f32], f32, f32) = if enhanced {
                (&[0.0, 1.1, 2.2], 1.6, 0.95)
            } else {
                (&[0.0], 2.0, 1.6)
            };
            let amber = Palette::AMBER.lerp(Palette::GOLD, 0.38);
            let mut pulse: f32 = 0.0;
            for &start in starts {
                let age = nudge.age - start;
                if (0.0..wave_duration).contains(&age) {
                    self.ripples.push(Ripple {
                        age,
                        duration: wave_duration,
                        max_inward: if enhanced { 178.0 } else { 104.0 },
                        max_along: if enhanced { 335.0 } else { 208.0 },
                        intensity: if enhanced { 0.98 } else { 0.47 },
                        color: amber.glow,
                        origin_along_offset: 0.0,
                    });
                }
                if (0.0..flash_duration).contains(&age) {
                    let beat = (std::f32::consts::PI * age / flash_duration).sin().powi(2);
                    pulse = pulse.max(beat);
                }
            }
            palette = palette.lerp(amber, pulse * if enhanced { 0.90 } else { 0.42 });
            glow = pulse * if enhanced { 1.12 } else { 0.43 };
            peek_target = pulse * if enhanced { 32.0 } else { 12.0 };
            if enhanced {
                edge_ribbon = pulse * 0.72;
                edge_ribbon_color = amber.glow;
            }
            if !enhanced && nudge.age < flash_duration {
                shimmer = Some(ease_in_out_cubic(nudge.age / flash_duration));
            }
            if cursor_near {
                peek_target *= 0.55;
            }
            if nudge.age >= starts[starts.len() - 1] + wave_duration {
                self.idle_nudge = None;
            }
        }

        if dragging {
            self.peek_inward = 0.0;
        } else if !hovered {
            self.peek_inward += (peek_target - self.peek_inward) * (1.0 - (-dt * 18.0).exp());
            if peek_target == 0.0 && self.peek_inward <= 0.05 {
                self.peek_inward = 0.0;
            }
        }

        let mut fill_ratio =
            (worked as f32 / self.focus.limit_secs().max(1) as f32).clamp(0.0, 1.0);
        if returning {
            if let Some(pos) = shimmer {
                glow = 0.26 * (std::f32::consts::PI * pos).sin();
                // Keep a subpixel film for the liquid sweep to catch immediately
                // after reset, when the capsule would otherwise be empty.
                fill_ratio = fill_ratio.max(0.004);
            } else if self.palette_t >= 1.0 {
                self.presence = PresenceVisual::Present;
            }
        }
        self.last_palette = palette;

        let hover_boost = ease_out_cubic(self.hover_t);
        let glow_level = glow + hover_boost * 0.28;
        VisualFrame {
            palette,
            phase: WorkPhase::from_worked_with_config(worked, self.focus),
            worked,
            fill_ratio,
            glow_level,
            capsule_inward: self.peek_inward,
            capsule_along: 0.0,
            shimmer,
            edge_ribbon,
            edge_ribbon_color,
            finale_urgency: 0.0,
            golden_fuse_ratio: 1.0,
            golden_fuse_alpha: 0.0,
            hover_t: hover_boost,
            hover_boost,
            insistence: 0.0,
            aura_visible: !dragging
                && (glow_level > 0.02 || edge_ribbon > 0.01 || !self.ripples.is_empty()),
        }
    }

    fn transition_to_tone(&mut self, tone: usize) {
        self.from_palette = self.last_palette;
        self.to_palette = Palette::for_tone(tone);
        self.palette_t = 0.0;
        self.last_tone = tone;
    }

    fn advance_palette(&mut self, dt: f32) -> Palette {
        self.palette_t = (self.palette_t + dt / 1.35).min(1.0);
        self.from_palette.lerp(self.to_palette, smoothstep(self.palette_t))
    }

    fn advance_hover(&mut self, dt: f32, hovered: bool) {
        let target = if hovered { 1.0 } else { 0.0 };
        let speed = if hovered { 1.0 / 0.17 } else { 1.0 / 0.15 };
        if self.presence == PresenceVisual::Away || (self.hover_t - target).abs() <= speed * dt {
            self.hover_t = target;
        } else if self.hover_t < target {
            self.hover_t += speed * dt;
        } else {
            self.hover_t -= speed * dt;
        }
    }

    fn advance_shimmer(&mut self, dt: f32) -> Option<f32> {
        let shimmer = self.shimmer.as_mut()?;
        shimmer.age += dt;
        if shimmer.age >= shimmer.duration {
            self.shimmer = None;
            return None;
        }
        let raw = shimmer.age / shimmer.duration;
        let pos = if shimmer.double_pass { (raw * 2.0) % 1.0 } else { raw };
        Some(ease_in_out_cubic(pos))
    }

    fn play_cue(&mut self, cue: Cue) {
        // An omitted effect leaves any in-flight animation alone.
        if let Some(peek) = cue.peek {
            self.peek = Some(PeekAnim {
                age: 0.0,
                amplitude: peek.amplitude,
                duration: peek.duration,
                wiggle: peek.wiggle,
            });
        }

        let (beats, spacing) = if let Some(burst) = cue.burst {
            self.edge_flash = Some(EdgeFlash {
                age: 0.0,
                duration: burst.duration,
                peak: burst.peak,
                beats: burst.beats,
                color: cue.color,
            });
            (burst.beats, burst.spacing)
        } else {
            (1, 0.0)
        };
        for beat in 0..beats {
            if self.ripples.len() >= 8 {
                self.ripples.remove(0);
            }
            let decay = 1.0 - 0.05 * beat as f32;
            self.ripples.push(Ripple {
                age: -(beat as f32 * spacing),
                duration: cue.ripple.duration,
                max_inward: cue.ripple.inward,
                max_along: cue.ripple.along,
                intensity: cue.ripple.intensity * decay,
                color: cue.color,
                origin_along_offset: self.patrol_current,
            });
        }

        match cue.shimmer {
            Sweep::Single(duration) => self.start_shimmer(duration, false),
            Sweep::Double(duration) => self.start_shimmer(duration, true),
            Sweep::None => (),
        }
    }

    fn start_shimmer(&mut self, duration: f32, double_pass: bool) {
        self.shimmer = Some(ShimmerAnim {
            age: 0.0,
            duration,
            double_pass,
        });
    }

    fn spawn_ember(&mut self, phase: WorkPhase, insistence: f32, silent: bool) {
        let along = self.patrol_current + (self.next_f32() - 0.5) * 140.0;
        let strong = phase == WorkPhase::Overdue3;
        let speed = if strong {
            24.0 + self.next_f32() * (34.0 + insistence * 22.0)
        } else {
            14.0 + self.next_f32() * 18.0
        };
        let radius = if strong {
            2.4 + self.next_f32() * (3.6 + insistence * 1.4)
        } else {
            1.8 + self.next_f32() * 2.2
        };
        let color = if self.next_f32() > 0.22 {
            Palette::RED.glow
        } else {
            Palette::RED.top
        };
        let life = if strong {
            2.0 + self.next_f32() * 1.6
        } else {
            1.8 + self.next_f32() * 1.2
        };
        let inward = self.base_inward + 6.0 + self.next_f32() * 8.0;
        let v_along = (self.next_f32() - 0.5) * 16.0;
        let sway_phase = self.next_f32() * TAU;
        let sway_amp = 8.0 + self.next_f32() * 12.0;
        self.embers.push(Ember {
            age: 0.0,
            life,
            inward,
            along,
            v_inward: speed,
            v_along,
            sway_phase,
            sway_amp,
            radius,
            brightness: (if strong { 0.72 } else { 0.48 }) * if silent { 1.15 } else { 1.0 },
            color,
            core_color: Palette::RED.meniscus,
        });
    }

    fn spawn_golden_ember(&mut self, urgency: f32, silent: bool) {
        let along = self.patrol_current + (self.next_f32() - 0.5) * 144.0;
        let speed = 13.0 + self.next_f32() * (16.0 + urgency * 10.0);
        let radius = 1.6 + self.next_f32() * 1.9;
        let color = if self.next_f32() > 0.35 {
            Palette::GOLD.glow.lerp(Palette::AMBER.glow, urgency)
        } else {
            Palette::GOLD.top
        };
        let life = 1.5 + self.next_f32() * 1.1;
        let inward = self.base_inward + 5.0 + self.next_f32() * 7.0;
        let v_along = (self.next_f32() - 0.5) * 14.0;
        let sway_phase = self.next_f32() * TAU;
        let sway_amp = 6.0 + self.next_f32() * 10.0;
        self.embers.push(Ember {
            age: 0.0,
            life,
            inward,
            along,
            v_inward: speed,
            v_along,
            sway_phase,
            sway_amp,
            radius,
            brightness: (0.46 + 0.18 * urgency) * if silent { 1.18 } else { 1.0 },
            color,
            core_color: Palette::GOLD.meniscus,
        });
    }

    fn spawn_twilight_ember(&mut self, depth: f32, silent: bool) {
        let along = self.patrol_current + (self.next_f32() - 0.5) * 144.0;
        let speed = 9.0 + self.next_f32() * 14.0;
        let radius = 1.6 + self.next_f32() * 1.8;
        let color = Palette::TWILIGHT
            .glow
            .lerp(Palette::MIDNIGHT.glow, depth.clamp(0.0, 1.0));
        let life = 2.0 + self.next_f32() * 1.4;
        let inward = self.base_inward + 5.0 + self.next_f32() * 7.0;
        let v_along = (self.next_f32() - 0.5) * 10.0;
        let sway_phase = self.next_f32() * TAU;
        let sway_amp = 5.0 + self.next_f32() * 9.0;
        self.embers.push(Ember {
            age: 0.0,
            life,
            inward,
            along,
            v_inward: speed,
            v_along,
            sway_phase,
            sway_amp,
            radius,
            brightness: (0.42 + 0.18 * depth) * if silent { 1.18 } else { 1.0 },
            color,
            core_color: Palette::TWILIGHT.meniscus,
        });
    }

    fn next_f32(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x as f32) / (u32::MAX as f32)
    }
}

pub fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

fn ease_out_back(t: f32, overshoot: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c3 = overshoot + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + overshoot * (t - 1.0).powi(2)
}

/// Organic cardiac double-pulse (lub-dub ... rest) in range [0.0, 1.0]
fn heartbeat_wave(phase_turns: f32) -> f32 {
    let p = phase_turns.fract();
    let p = if p < 0.0 { p + 1.0 } else { p };
    let beat1 = (-((p - 0.14) / 0.065).powi(2)).exp();
    let beat2 = 0.78 * (-((p - 0.30) / 0.075).powi(2)).exp();
    (beat1 + beat2).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_bonus_goes_directly_to_overdue_at_the_work_target() {
        let focus = FocusConfig {
            work_mins: 5,
            bonus_mins: 0,
            ..Default::default()
        };
        let mut anim = Animator::new();
        anim.set_focus_config(focus);
        assert!(!anim.needs_high_fps(299, false, false));
        assert!(anim.needs_high_fps(300, false, false));
        for (worked, phase) in [
            (299, WorkPhase::Work),
            (300, WorkPhase::Overdue1),
            (719, WorkPhase::Overdue1),
            (720, WorkPhase::Overdue2),
            (1319, WorkPhase::Overdue2),
            (1320, WorkPhase::Overdue3),
        ] {
            let frame = anim.step(
                0.05,
                worked,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
            );
            assert_eq!(frame.phase, phase);
            assert_eq!((frame.finale_urgency, frame.golden_fuse_alpha), (0.0, 0.0));
        }
    }

    #[test]
    fn live_focus_change_retimes_fill_finale_and_away_frame() {
        let mut anim = Animator::new();
        let step = |anim: &mut Animator, worked| {
            anim.step(
                0.0,
                worked,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
            )
        };
        assert_eq!(step(&mut anim, 390).phase, WorkPhase::Work);
        anim.set_focus_config(FocusConfig {
            work_mins: 5,
            bonus_mins: 2,
            ..Default::default()
        });
        let frame = step(&mut anim, 390);
        assert_eq!(frame.phase, WorkPhase::Golden);
        assert_eq!(frame.finale_urgency, 0.5);
        assert_eq!(frame.fill_ratio, 390.0 / 420.0);
        anim.set_away(true);
        assert_eq!(step(&mut anim, 210).fill_ratio, 0.5);
        assert_eq!(step(&mut anim, 420).phase, WorkPhase::Golden);
        assert_eq!(step(&mut anim, 421).phase, WorkPhase::Overdue1);
    }

    #[test]
    fn preview_plays_at_both_levels_during_work_and_away_then_settles() {
        for away in [false, true] {
            for level in [VisualCueLevel::Standard, VisualCueLevel::Enhanced] {
                let mut anim = Animator::new();
                anim.set_away(away);
                anim.trigger_preview(level);
                assert!(anim.needs_high_fps(10, false, false));
                let mut peak = 0.0_f32;
                let mut flashed = false;
                let mut shimmered = false;
                for _ in 0..100 {
                    let frame = anim.step(0.05, 10, level, false, false, false, -180.0, 180.0);
                    if anim.ripples().iter().any(|r| r.alpha() > 0.1) {
                        peak = peak.max(frame.capsule_inward);
                        flashed |= frame.edge_ribbon > 0.3;
                        shimmered |= frame.shimmer.is_some();
                    }
                }
                assert!(peak > 5.0);
                assert_eq!(flashed, level.is_enhanced());
                assert!(level.is_enhanced() || shimmered);
                assert!(!anim.needs_high_fps(10, false, false));
            }
        }
    }

    #[test]
    fn phases_map_to_expected_time_windows() {
        assert_eq!(WorkPhase::from_worked(0), WorkPhase::Work);
        assert_eq!(WorkPhase::from_worked(1019), WorkPhase::Work);
        assert_eq!(WorkPhase::from_worked(1020), WorkPhase::Golden);
        assert_eq!(WorkPhase::from_worked(1380), WorkPhase::Golden);
        assert_eq!(WorkPhase::from_worked(1381), WorkPhase::Overdue1);
        assert_eq!(WorkPhase::from_worked(1799), WorkPhase::Overdue1);
        assert_eq!(WorkPhase::from_worked(1800), WorkPhase::Overdue2);
        assert_eq!(WorkPhase::from_worked(2399), WorkPhase::Overdue2);
        assert_eq!(WorkPhase::from_worked(2400), WorkPhase::Overdue3);
    }

    #[test]
    fn quiet_work_uses_low_fps_while_golden_and_overdue_animate() {
        let mut anim = Animator::new();
        assert!(!anim.needs_high_fps(300, false, false));
        assert!(anim.needs_high_fps(300, true, false));
        // Check cadence before any transient effect can keep the timer awake.
        for worked in [1020, 1381, 1800, 2400] {
            assert!(anim.needs_high_fps(worked, false, false), "worked={worked}");
        }

        let overdue = Animator::new().step(
            0.08,
            1381,
            VisualCueLevel::Standard,
            false,
            false,
            false,
            -200.0,
            200.0,
        );
        assert_eq!(overdue.phase, WorkPhase::Overdue1);
        assert!(overdue.glow_level > 0.0 && overdue.aura_visible);

        anim.trigger_milestone(MILESTONE_GOLDEN_ENTER, VisualCueLevel::Enhanced);
        assert!(!anim.ripples().is_empty());
        let frame =
            anim.step(0.08, 1020, VisualCueLevel::Enhanced, false, false, false, -200.0, 200.0);
        assert!(frame.capsule_inward > 0.0);
        assert!(frame.aura_visible);
    }

    #[test]
    fn enhanced_milestones_deliver_multi_beat_waves_and_full_edge_wash() {
        const DT: f32 = 0.05;
        let run_milestone = |index: usize, worked: u64, level: VisualCueLevel| {
            let mut anim = Animator::new();
            anim.trigger_milestone(index, level);
            let queued_beats = anim.ripples().len();
            // Delayed beats must have zero alpha before they begin.
            if queued_beats > 1 {
                assert_eq!(anim.ripples().last().unwrap().alpha(), 0.0);
            }
            let (mut peak_alpha, mut peak_reach, mut peak_peek, mut peak_ribbon) =
                (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
            for _ in 0..100 {
                let frame = anim.step(DT, worked, level, false, false, false, -180.0, 180.0);
                peak_peek = peak_peek.max(frame.capsule_inward);
                peak_ribbon = peak_ribbon.max(frame.edge_ribbon);
                for wave in anim.ripples() {
                    if wave.age > 0.0 {
                        peak_alpha = peak_alpha.max(wave.alpha());
                        peak_reach = peak_reach.max(wave.radius_along());
                    }
                }
            }
            (queued_beats, peak_alpha, peak_reach, peak_peek, peak_ribbon)
        };

        for (index, worked) in [
            (MILESTONE_GOLDEN_ENTER, 1020),
            (MILESTONE_OPTIMAL, 1200),
            (MILESTONE_GOLDEN_LAST_MIN, 1320),
            (MILESTONE_OVERDUE, 1381),
            (MILESTONE_BEDTIME_LAST_CALL, 300),
        ] {
            let (std_beats, std_alpha, std_reach, std_peek, std_ribbon) =
                run_milestone(index, worked, VisualCueLevel::Standard);
            let (enh_beats, enh_alpha, enh_reach, enh_peek, enh_ribbon) =
                run_milestone(index, worked, VisualCueLevel::Enhanced);
            assert_eq!(std_beats, 1, "standard milestone {index} should emit 1 beat");
            assert!(
                enh_beats >= 2,
                "enhanced milestone {index} should emit multi-beat burst"
            );
            assert!(enh_alpha > std_alpha * 1.5);
            assert!(enh_reach > std_reach * 1.4);
            assert!(enh_peek > std_peek * 1.5);
            assert!(enh_ribbon > 0.60 && enh_ribbon > std_ribbon + 0.4);
        }
    }

    #[test]
    fn rest_done_compensates_visually_when_enhanced_and_respects_away() {
        let mut away_anim = Animator::new();
        away_anim.set_away(true);
        away_anim.trigger_rest_done(VisualCueLevel::Enhanced);
        assert!(away_anim.ripples().is_empty());

        let mut anim = Animator::new();
        anim.trigger_rest_done(VisualCueLevel::Enhanced);
        assert_eq!(anim.ripples().len(), 2);
        assert!(anim.needs_high_fps(0, false, false));

        let (mut peak_peek, mut peak_ribbon, mut peak_alpha) = (0.0_f32, 0.0_f32, 0.0_f32);
        let mut steps = 0;
        while anim.needs_high_fps(0, false, false) && steps < 120 {
            let frame = anim.step(
                0.05,
                0,
                VisualCueLevel::Enhanced,
                false,
                false,
                false,
                -180.0,
                180.0,
            );
            peak_peek = peak_peek.max(frame.capsule_inward);
            peak_ribbon = peak_ribbon.max(frame.edge_ribbon);
            for wave in anim.ripples() {
                peak_alpha = peak_alpha.max(wave.alpha());
            }
            steps += 1;
        }
        assert!(peak_peek > 14.0);
        assert!(peak_ribbon > 0.60);
        assert!(peak_alpha > 0.45);
        assert!(!anim.needs_high_fps(0, false, false));
    }

    #[test]
    fn enhanced_mode_fills_golden_and_overdue1_periodic_blind_spots() {
        // An exact binary timestep keeps even the 160s interval frame-accurate.
        const FPS: u64 = 16;
        let periodic_cues = |level| {
            let mut anim = Animator::new();
            let mut cues = Vec::new();
            for worked in 900..1720 {
                // As in the widget, the Overdue cue fires at the limit, while
                // the work phase remains Golden until the following second.
                let milestone = match worked {
                    1020 => Some(MILESTONE_GOLDEN_ENTER),
                    1200 => Some(MILESTONE_OPTIMAL),
                    1320 => Some(MILESTONE_GOLDEN_LAST_MIN),
                    1350 => Some(MILESTONE_GOLDEN_LAST_30S),
                    1380 => Some(MILESTONE_OVERDUE),
                    _ => None,
                };
                if let Some(index) = milestone {
                    anim.trigger_milestone(index, level);
                }
                for tick in 1..=FPS {
                    // Count only bursts queued by step, never a milestone or a delayed beat.
                    let before = anim.ripples().len();
                    let frame = anim.step(
                        1.0 / FPS as f32,
                        worked,
                        level,
                        false,
                        false,
                        false,
                        -180.0,
                        180.0,
                    );
                    if worked < 1020 {
                        assert_eq!(frame.phase, WorkPhase::Work);
                        assert!(anim.ripples().is_empty());
                        assert!(!frame.aura_visible && frame.shimmer.is_none());
                    }
                    if anim.ripples().len() > before {
                        assert_eq!(tick, FPS, "off-second cue at {worked}s, tick {tick}");
                        cues.push((worked + 1, anim.ripples().len() - before));
                    }
                }
            }
            cues
        };

        // Both levels pulse every 15s in the final 30s. The optimal-rest
        // milestone restarts Enhanced's 75s cadence; Overdue uses 65s vs 160s.
        assert_eq!(
            periodic_cues(VisualCueLevel::Standard),
            [(1365, 1), (1380, 1), (1540, 1), (1700, 1)]
        );
        assert_eq!(
            periodic_cues(VisualCueLevel::Enhanced),
            [
                (1095, 1),
                (1170, 1),
                (1275, 1),
                (1365, 2),
                (1380, 2),
                (1445, 2),
                (1510, 2),
                (1575, 2),
                (1640, 2),
                (1705, 2),
            ]
        );
    }

    #[test]
    fn away_crossfades_then_stays_still_despite_overdue_or_bedtime() {
        let mut anim = Animator::new();
        let mode = VisualCueLevel::Enhanced;
        let overdue = 3000;
        let last_call = BedtimeVisual::LastCall { ratio: 0.1 };
        let mut before = anim.step(0.05, overdue, mode, false, false, false, -180.0, 180.0);
        for _ in 0..110 {
            before = anim.step(0.05, overdue, mode, false, false, false, -180.0, 180.0);
        }
        assert!(before.capsule_inward > 0.0 && before.capsule_along.abs() > 0.0);
        assert!(!anim.embers().is_empty());
        anim.trigger_milestone(MILESTONE_OVERDUE, mode);
        assert!(!anim.ripples().is_empty());

        anim.set_away(true);
        assert!(anim.needs_high_fps(overdue, false, false));
        let first = anim.step(0.05, overdue, mode, false, false, false, -180.0, 180.0);
        assert!(Palette::AWAY.mid.r < first.palette.mid.r);
        assert!(first.palette.mid.r < before.palette.mid.r);
        anim.trigger_milestone(MILESTONE_BEDTIME_LAST_CALL, mode);
        let mut last_r = first.palette.mid.r;
        for _ in 0..100 {
            let frame = anim.step_with_bedtime(
                0.05, overdue, mode, false, false, false, -180.0, 180.0, last_call,
            );
            assert!(frame.palette.mid.r <= last_r);
            last_r = frame.palette.mid.r;
            assert_eq!(frame.capsule_inward, 0.0);
            assert_eq!(frame.capsule_along, 0.0);
            assert_eq!(frame.glow_level, 0.0);
            assert_eq!(frame.edge_ribbon, 0.0);
            assert_eq!(frame.finale_urgency, 0.0);
            assert_eq!(frame.golden_fuse_alpha, 0.0);
            assert!(!frame.aura_visible);
            assert!(frame.shimmer.is_none());
            assert!(anim.embers().is_empty() && anim.ripples().is_empty());
        }
        assert_eq!(last_r, Palette::AWAY.mid.r);
        assert!(!anim.needs_high_fps_with_bedtime(overdue, false, false, last_call));
        anim.set_away(true);
        assert!(!anim.needs_high_fps(overdue, false, false));
        anim.set_away(false);
        assert!(anim.needs_high_fps(0, false, false));
        let resumed = anim.step(0.05, 0, mode, false, false, false, -180.0, 180.0);
        assert!(Palette::BLUE.mid.r < resumed.palette.mid.r);
        assert!(resumed.palette.mid.r < Palette::AWAY.mid.r);
    }

    #[test]
    fn enhanced_idle_nudge_has_three_wider_brighter_waves_edge_wash_and_larger_peeks() {
        const DT: f32 = 0.025;
        const WORKED: u64 = 3000;
        let measure = |mode| {
            let mut anim = Animator::new();
            anim.set_away(true);
            let step = |anim: &mut Animator| {
                anim.step(DT, WORKED, mode, false, false, false, -180.0, 180.0)
            };
            for _ in 0..60 {
                step(&mut anim);
            }
            assert!(!anim.needs_high_fps(WORKED, false, false));
            anim.trigger_idle_nudge(mode);
            assert!(anim.needs_high_fps(WORKED, false, false));

            let (mut peak_aura, mut peak_peek, mut peak_reach, mut peak_warmth, mut peak_ribbon) =
                (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
            let mut wave_count = 0;
            let mut latest_wave_age = f32::INFINITY;
            let mut steps = 0;
            while anim.needs_high_fps(WORKED, false, false) && steps < 200 {
                let frame = step(&mut anim);
                peak_peek = peak_peek.max(frame.capsule_inward);
                peak_warmth = peak_warmth.max(frame.palette.mid.r);
                peak_ribbon = peak_ribbon.max(frame.edge_ribbon);
                let age = anim.ripples().last().map_or(f32::INFINITY, |wave| wave.age);
                if age < latest_wave_age {
                    wave_count += 1;
                }
                latest_wave_age = age;
                for wave in anim.ripples() {
                    assert!(frame.aura_visible);
                    peak_aura = peak_aura.max(wave.alpha());
                    peak_reach = peak_reach.max(wave.radius_along());
                }
                assert!(anim.embers().is_empty());
                steps += 1;
            }
            assert!(!anim.needs_high_fps(WORKED, false, false));
            let settled = step(&mut anim);
            assert!(!settled.aura_visible);
            assert_eq!(settled.capsule_inward, 0.0);
            assert_eq!(settled.edge_ribbon, 0.0);
            assert_eq!(settled.palette.mid.argb(1.0), Palette::AWAY.mid.argb(1.0));
            (
                peak_aura,
                peak_peek,
                peak_reach,
                peak_warmth,
                peak_ribbon,
                wave_count,
                steps as f32 * DT,
            )
        };

        let (std_aura, std_peek, std_reach, std_warmth, std_ribbon, std_waves, std_secs) =
            measure(VisualCueLevel::Standard);
        let (enh_aura, enh_peek, enh_reach, enh_warmth, enh_ribbon, enh_waves, enh_secs) =
            measure(VisualCueLevel::Enhanced);
        assert_eq!((std_waves, enh_waves), (1, 3));
        assert!((2.0..=2.05).contains(&std_secs));
        assert!((3.8..=3.85).contains(&enh_secs));
        assert!(enh_aura > std_aura * 1.8);
        assert!(enh_peek > std_peek * 2.0);
        assert!(enh_reach > std_reach && enh_warmth > std_warmth);
        assert_eq!(std_ribbon, 0.0);
        assert!(enh_ribbon > 0.65);
    }

    #[test]
    fn return_shimmer_sweeps_from_away_to_blue_and_then_sleeps() {
        let mut anim = Animator::new();
        anim.set_away(true);
        let step = |anim: &mut Animator, dt| {
            anim.step(
                dt,
                0,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
            )
        };
        for _ in 0..30 {
            step(&mut anim, 0.05);
        }
        // Starting the return during a nudge cancels the amber cue, without snapping colors.
        anim.trigger_idle_nudge(VisualCueLevel::Enhanced);
        let before = step(&mut anim, 0.12);
        anim.reset();
        anim.trigger_return_shimmer();
        assert!(anim.needs_high_fps(0, false, false));
        let first = step(&mut anim, 0.0);
        assert_eq!(first.palette.mid.argb(1.0), before.palette.mid.argb(1.0));
        assert_eq!(first.shimmer, Some(0.0));
        assert!(first.fill_ratio * 160.0 > 0.5);
        let mut previous = 0.0;
        for _ in 0..23 {
            let frame = step(&mut anim, 0.05);
            let position = frame.shimmer.unwrap();
            assert!(position > previous);
            previous = position;
            assert!(anim.needs_high_fps(0, false, false));
            assert!(anim.ripples().is_empty());
            assert_eq!(frame.capsule_inward, 0.0);
        }
        let fade = step(&mut anim, 0.10);
        assert!(fade.shimmer.is_none());
        assert!(anim.needs_high_fps(0, false, false));
        let settled = step(&mut anim, 0.12);
        assert_eq!(settled.palette.mid.argb(1.0), Palette::BLUE.mid.argb(1.0));
        assert_eq!(settled.fill_ratio, 0.0);
        assert!(!settled.aura_visible);
        assert!(!anim.needs_high_fps(0, false, false));
    }

    #[test]
    fn overdue_stage3_escalates_and_pauses_patrol_on_cursor_near() {
        let mut anim = Animator::new();
        let mut max_inward = 0.0f32;
        for _ in 0..100 {
            let f = anim.step(
                0.05,
                3000,
                VisualCueLevel::Enhanced,
                false,
                false,
                false,
                -180.0,
                180.0,
            );
            max_inward = max_inward.max(f.capsule_inward);
        }
        assert!(max_inward > 15.0);
        assert!(!anim.embers().is_empty());
        let moving = anim.patrol_current;
        assert!(moving.abs() > 1.0 && anim.patrol_t < 1.0);

        let before = anim.step(
            0.05,
            3000,
            VisualCueLevel::Enhanced,
            false,
            true,
            false,
            -180.0,
            180.0,
        );
        let after = anim.step(
            0.05,
            3000,
            VisualCueLevel::Enhanced,
            false,
            true,
            false,
            -180.0,
            180.0,
        );
        assert_eq!(anim.patrol_current, moving);
        assert!((after.capsule_along - before.capsule_along).abs() < 0.001);
    }

    #[test]
    fn settled_hover_sleeps_and_away_hover_never_wakes_the_timer() {
        let mut anim = Animator::new();
        for hovered in [true, false] {
            assert!(anim.needs_high_fps(10, hovered, false));
            for _ in 0..10 {
                anim.step(
                    0.025,
                    10,
                    VisualCueLevel::Standard,
                    hovered,
                    hovered,
                    false,
                    0.0,
                    0.0,
                );
            }
            assert!(!anim.needs_high_fps(10, hovered, false));
        }
        anim.set_away(true);
        for _ in 0..20 {
            anim.step(
                0.1,
                10,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                0.0,
                0.0,
            );
        }
        assert!(!anim.needs_high_fps(10, true, false));
        anim.step(
            0.025,
            10,
            VisualCueLevel::Standard,
            true,
            true,
            false,
            0.0,
            0.0,
        );
        assert!(!anim.needs_high_fps(10, false, false));
    }

    #[test]
    fn overdue_patrol_does_not_resume_an_abandoned_path() {
        for (worked, bedtime) in [
            (300, BedtimeVisual::None),
            (3000, BedtimeVisual::WindDown),
            (3000, BedtimeVisual::LastCall { ratio: 0.5 }),
        ] {
            let mut anim = Animator::new();
            let step = |anim: &mut Animator, worked, bedtime| {
                anim.step_with_bedtime(
                    0.05,
                    worked,
                    VisualCueLevel::Standard,
                    false,
                    false,
                    false,
                    -180.0,
                    180.0,
                    bedtime,
                );
            };
            for _ in 0..100 {
                step(&mut anim, 3000, BedtimeVisual::None);
            }
            let moving = anim.patrol_current;
            assert!(moving.abs() > 1.0 && anim.patrol_t < 1.0);
            step(&mut anim, worked, bedtime);
            let returning = anim.patrol_current;
            assert!(returning.abs() > 0.0 && returning.abs() < moving.abs());
            assert_eq!(
                (anim.patrol_start, anim.patrol_target, anim.patrol_t),
                (0.0, 0.0, 1.0)
            );
            step(&mut anim, 3000, BedtimeVisual::None);
            assert_eq!(anim.patrol_current, returning);
        }
    }

    #[test]
    fn hover_keeps_docked_capsule_anchored_at_edge_and_steadies_overdue2() {
        // Hovering in Work / Golden / Overdue1 must never shift the capsule off the screen edge,
        // otherwise a cursor resting on the outermost screen pixels loses hit-test and flickers the HUD.
        for worked in [300u64, 1080, 1500] {
            let mut anim = Animator::new();
            let mut last_hover_t = 0.0f32;
            for _ in 0..20 {
                let frame = anim.step(
                    0.025,
                    worked,
                    VisualCueLevel::Standard,
                    true,
                    true,
                    false,
                    -180.0,
                    180.0,
                );
                assert_eq!(frame.capsule_inward, 0.0);
                last_hover_t = frame.hover_t;
            }
            assert!((last_hover_t - 1.0).abs() < 0.001);
        }

        // Hovering in Overdue2 pauses bobbing and holds capsule steady under the cursor.
        let mut anim = Animator::new();
        for _ in 0..60 {
            anim.step(
                0.05,
                2000,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
            );
        }
        let locked = anim.step(
            0.05,
            2000,
            VisualCueLevel::Standard,
            true,
            true,
            false,
            -180.0,
            180.0,
        );
        for _ in 0..30 {
            let next = anim.step(
                0.05,
                2000,
                VisualCueLevel::Standard,
                true,
                true,
                false,
                -180.0,
                180.0,
            );
            assert_eq!(next.capsule_inward, locked.capsule_inward);
            assert_eq!(next.capsule_along, locked.capsule_along);
        }

        // Triggering a milestone while hovered plays ripples/shimmer without moving the capsule off the edge.
        let mut anim = Animator::new();
        anim.step(
            0.05,
            1019,
            VisualCueLevel::Enhanced,
            true,
            true,
            false,
            -180.0,
            180.0,
        );
        anim.trigger_milestone(0, VisualCueLevel::Enhanced);
        assert!(!anim.ripples().is_empty());
        for _ in 0..20 {
            let f = anim.step(
                0.05,
                1020,
                VisualCueLevel::Enhanced,
                true,
                true,
                false,
                -180.0,
                180.0,
            );
            assert_eq!(f.capsule_inward, 0.0);
            assert_eq!(f.capsule_along, 0.0);
        }

        // Hovering mid-peek freezes position while hovered and resumes cleanly once unhovered.
        let mut anim = Animator::new();
        anim.trigger_milestone(1, VisualCueLevel::Enhanced);
        for _ in 0..8 {
            anim.step(
                0.05,
                1200,
                VisualCueLevel::Enhanced,
                false,
                false,
                false,
                -180.0,
                180.0,
            );
        }
        let frozen = anim.step(
            0.05,
            1200,
            VisualCueLevel::Enhanced,
            true,
            true,
            false,
            -180.0,
            180.0,
        );
        assert!(frozen.capsule_inward > 0.0);
        for _ in 0..20 {
            let f = anim.step(
                0.05,
                1200,
                VisualCueLevel::Enhanced,
                true,
                true,
                false,
                -180.0,
                180.0,
            );
            assert_eq!(f.capsule_inward, frozen.capsule_inward);
            assert_eq!(f.capsule_along, frozen.capsule_along);
        }
        for _ in 0..100 {
            anim.step(
                0.05,
                1200,
                VisualCueLevel::Enhanced,
                false,
                false,
                false,
                -180.0,
                180.0,
            );
        }
        let returned = anim.step(
            0.05,
            1200,
            VisualCueLevel::Enhanced,
            false,
            false,
            false,
            -180.0,
            180.0,
        );
        assert_eq!(returned.capsule_inward, 0.0);
    }

    #[test]
    fn golden_finale_warms_shrinks_fuse_leans_out_and_freezes_on_hover() {
        let mut anim = Animator::new();
        // Before 22:00 (e.g. 21:00 = 1260s): calm golden, no fuse, no base lean-out
        for _ in 0..40 {
            anim.step(
                0.05,
                1260,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
            );
        }
        let calm = anim.step(
            0.05,
            1260,
            VisualCueLevel::Standard,
            false,
            false,
            false,
            -180.0,
            180.0,
        );
        assert_eq!(calm.finale_urgency, 0.0);
        assert_eq!(calm.golden_fuse_alpha, 0.0);
        assert_eq!(calm.capsule_inward, 0.0);

        // At 22:00 (1320s): Last Call milestone triggers peek, ripple, shimmer, and warm golden embers
        anim.trigger_milestone(MILESTONE_GOLDEN_LAST_MIN, VisualCueLevel::Enhanced);
        assert!(!anim.ripples().is_empty());
        assert!(!anim.embers().is_empty());
        assert_eq!(anim.embers()[0].core_color.g, Palette::GOLD.meniscus.g);

        // Advance through 22:05 -> 22:45 -> 22:55 and check fuse shrinks + color warms toward Amber
        let mut early_fuse = 0.0f32;
        for _ in 0..25 {
            let f = anim.step(
                0.05,
                1325,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
            );
            early_fuse = f.golden_fuse_ratio;
        }
        let f_mid = anim.step(
            0.05,
            1350,
            VisualCueLevel::Standard,
            false,
            false,
            false,
            -180.0,
            180.0,
        );
        assert!(f_mid.golden_fuse_alpha > 0.8);
        assert!(f_mid.golden_fuse_ratio < early_fuse);
        assert!(f_mid.finale_urgency > 0.45 && f_mid.finale_urgency < 0.6);

        // Wait for peek to finish and verify steady finale base lean-out at 22:55 (1375s)
        let mut late = f_mid;
        for _ in 0..80 {
            late = anim.step(
                0.05,
                1375,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
            );
        }
        assert!(late.golden_fuse_ratio < 0.15);
        assert!(late.capsule_inward > 2.0);
        assert!(late.palette.mid.g < Palette::GOLD.mid.g - 40.0);

        // Hovering during Golden Finale freezes capsule position rock-steady under the cursor
        let locked = anim.step(
            0.05,
            1375,
            VisualCueLevel::Standard,
            true,
            true,
            false,
            -180.0,
            180.0,
        );
        for _ in 0..25 {
            let held = anim.step(
                0.05,
                1375,
                VisualCueLevel::Standard,
                true,
                true,
                false,
                -180.0,
                180.0,
            );
            assert_eq!(held.capsule_inward, locked.capsule_inward);
            assert_eq!(held.capsule_along, locked.capsule_along);
        }

        // After 23:00 (1381s): golden fuse smoothly fades out to 0
        let mut after = late;
        for _ in 0..30 {
            after = anim.step(
                0.05,
                1381,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
            );
        }
        assert_eq!(after.phase, WorkPhase::Overdue1);
        assert_eq!(after.golden_fuse_alpha, 0.0);
    }

    #[test]
    fn bedtime_visuals_use_twilight_and_midnight_palettes_with_fuse_and_draining_liquid() {
        let mut anim = Animator::new();

        // Wind-down shifts normal Work blue toward Twilight violet
        let mut wd = anim.step_with_bedtime(
            0.05,
            300,
            VisualCueLevel::Standard,
            false,
            false,
            false,
            -180.0,
            180.0,
            BedtimeVisual::WindDown,
        );
        for _ in 0..40 {
            wd = anim.step_with_bedtime(
                0.05,
                300,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
                BedtimeVisual::WindDown,
            );
        }
        assert!(wd.palette.mid.r > 100.0 && wd.palette.mid.b > 200.0);
        assert!(wd.glow_level > 0.05);

        // LastCall drives shrinking fuse and liquid fill ratio together
        let mut lc = wd;
        for _ in 0..30 {
            lc = anim.step_with_bedtime(
                0.05,
                300,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
                BedtimeVisual::LastCall { ratio: 0.4 },
            );
        }
        assert!(lc.golden_fuse_alpha > 0.8);
        assert!((lc.golden_fuse_ratio - 0.4).abs() < 0.01);
        assert!((lc.fill_ratio - 0.4).abs() < 0.01);

        // PastBedtime shifts to Midnight plum with draining snooze ratio and edge ribbon
        let mut past = lc;
        for _ in 0..40 {
            past = anim.step_with_bedtime(
                0.05,
                300,
                VisualCueLevel::Standard,
                false,
                false,
                false,
                -180.0,
                180.0,
                BedtimeVisual::PastBedtime {
                    snooze_ratio: 0.65,
                    intensity: 0.5,
                },
            );
        }
        assert!((past.fill_ratio - 0.65).abs() < 0.01);
        assert!(past.edge_ribbon > 0.2);
        assert!((past.palette.mid.r - Palette::MIDNIGHT.mid.r).abs() < 5.0);
    }
}
