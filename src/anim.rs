use crate::audio::EffectiveMode;
use crate::model::{BONUS, LIMIT, WORK};
use std::f32::consts::TAU;

pub const OVERDUE_STAGE2: u64 = 30 * 60;
pub const OVERDUE_STAGE3: u64 = 40 * 60;

pub const GOLDEN_FINALE_SECS: u64 = 60;
pub const GOLDEN_FINAL_30S: u64 = 30;
pub const GOLDEN_FINALE_START: u64 = LIMIT - GOLDEN_FINALE_SECS;
pub const GOLDEN_FINAL_30_START: u64 = LIMIT - GOLDEN_FINAL_30S;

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
        if worked < WORK - BONUS {
            Self::Work
        } else if worked <= LIMIT {
            Self::Golden
        } else if worked < OVERDUE_STAGE2 {
            Self::Overdue1
        } else if worked < OVERDUE_STAGE3 {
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
        accent_text: Rgb::new(112, 216, 255),
    };

    pub const GOLD: Self = Self {
        top: Rgb::new(255, 240, 130),
        mid: Rgb::new(255, 215, 0),
        bottom: Rgb::new(230, 166, 0),
        glow: Rgb::new(255, 210, 32),
        meniscus: Rgb::new(255, 250, 210),
        accent_text: Rgb::new(255, 224, 92),
    };

    pub const AMBER: Self = Self {
        top: Rgb::new(255, 202, 92),
        mid: Rgb::new(255, 148, 26),
        bottom: Rgb::new(224, 96, 10),
        glow: Rgb::new(255, 144, 24),
        meniscus: Rgb::new(255, 238, 190),
        accent_text: Rgb::new(255, 182, 76),
    };

    pub const RED: Self = Self {
        top: Rgb::new(255, 118, 108),
        mid: Rgb::new(255, 69, 58),
        bottom: Rgb::new(204, 28, 36),
        glow: Rgb::new(255, 58, 48),
        meniscus: Rgb::new(255, 214, 210),
        accent_text: Rgb::new(255, 112, 104),
    };

    pub const TWILIGHT: Self = Self {
        top: Rgb::new(194, 166, 255),
        mid: Rgb::new(124, 92, 236),
        bottom: Rgb::new(72, 48, 174),
        glow: Rgb::new(138, 106, 255),
        meniscus: Rgb::new(238, 228, 255),
        accent_text: Rgb::new(196, 174, 255),
    };

    pub const MIDNIGHT: Self = Self {
        top: Rgb::new(222, 146, 255),
        mid: Rgb::new(158, 72, 214),
        bottom: Rgb::new(88, 32, 142),
        glow: Rgb::new(178, 86, 232),
        meniscus: Rgb::new(248, 224, 255),
        accent_text: Rgb::new(218, 156, 255),
    };

    pub const AWAY: Self = Self {
        top: Rgb::new(148, 170, 194),
        mid: Rgb::new(108, 132, 160),
        bottom: Rgb::new(68, 86, 112),
        glow: Rgb::new(126, 152, 184),
        meniscus: Rgb::new(208, 222, 238),
        accent_text: Rgb::new(168, 188, 212),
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresenceVisual {
    Present,
    Away,
    Returning,
}

#[derive(Clone, Copy)]
struct IdleNudge {
    age: f32,
    mode: EffectiveMode,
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
    /// Ambient edge ribbon intensity for Overdue2/Overdue3 (0.0..1.0)
    pub edge_ribbon: f32,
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
            fuse_alpha: 0.0,
            fuse_ratio: 1.0,
            peek: None,
            shimmer: None,
            ripples: Vec::with_capacity(6),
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

    #[allow(dead_code, reason = "Called by the Stage 3 presence integration")]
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
    #[allow(dead_code, reason = "Called by the Stage 3 presence integration")]
    pub fn trigger_idle_nudge(&mut self, mode: EffectiveMode) {
        if self.presence == PresenceVisual::Away {
            self.idle_nudge = Some(IdleNudge { age: 0.0, mode });
        }
    }

    /// After resetting the work timer, sweep back to the fresh-session blue.
    #[allow(dead_code, reason = "Called by the Stage 3 presence integration")]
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

    pub fn trigger_milestone(&mut self, index: usize, mode: EffectiveMode) {
        if self.presence != PresenceVisual::Present {
            return;
        }
        let silent = mode == EffectiveMode::SilentVisual;
        let boost = if silent { 1.35 } else { 0.92 };
        match index {
            MILESTONE_GOLDEN_ENTER => {
                // 17m: entering golden double-points window
                self.start_peek(11.0 * boost, 2.3, 0.0);
                self.spawn_ripple(
                    Palette::GOLD.glow,
                    92.0 * boost,
                    195.0 * boost,
                    if silent { 0.62 } else { 0.36 },
                    2.2,
                );
                self.start_shimmer(1.1, false);
            }
            MILESTONE_OPTIMAL => {
                // 20m: optimal rest point
                self.start_peek(13.5 * boost, 2.6, 0.0);
                self.spawn_ripple(
                    Palette::GOLD.glow,
                    112.0 * boost,
                    225.0 * boost,
                    if silent { 0.72 } else { 0.44 },
                    2.4,
                );
                self.start_shimmer(1.3, false);
            }
            MILESTONE_GOLDEN_LAST_MIN => {
                // 22m: Last Call — 60s left for double points!
                self.start_peek(16.0 * boost, 2.6, 2.8 * boost);
                self.spawn_ripple(
                    Palette::AMBER.glow,
                    128.0 * boost,
                    248.0 * boost,
                    if silent { 0.78 } else { 0.52 },
                    2.5,
                );
                self.start_shimmer(1.35, true);
                for _ in 0..3 {
                    self.spawn_golden_ember(0.25, silent);
                }
            }
            MILESTONE_GOLDEN_LAST_30S => {
                // 22:30: Final 30s nudge!
                self.start_peek(15.0 * boost, 2.25, 3.8 * boost);
                self.spawn_ripple(
                    Palette::AMBER.glow,
                    122.0 * boost,
                    236.0 * boost,
                    if silent { 0.76 } else { 0.50 },
                    2.2,
                );
                self.start_shimmer(1.0, false);
                for _ in 0..2 {
                    self.spawn_golden_ember(0.7, silent);
                }
            }
            MILESTONE_OVERDUE => {
                // 23m: overdue begins
                self.start_peek(13.0 * boost, 2.5, if silent { 2.5 } else { 1.2 });
                self.spawn_ripple(
                    Palette::RED.glow,
                    108.0 * boost,
                    215.0 * boost,
                    if silent { 0.68 } else { 0.42 },
                    2.3,
                );
            }
            MILESTONE_BEDTIME_WINDDOWN => {
                // 30m before bedtime: soft moonlit entrance
                self.start_peek(10.0 * boost, 2.6, 0.0);
                self.spawn_ripple(
                    Palette::TWILIGHT.glow,
                    98.0 * boost,
                    210.0 * boost,
                    if silent { 0.62 } else { 0.38 },
                    2.6,
                );
                self.start_shimmer(1.3, false);
            }
            MILESTONE_BEDTIME_LAST_CALL => {
                // 5m before bedtime: calm twilight runway begins
                self.start_peek(13.0 * boost, 2.8, 0.0);
                self.spawn_ripple(
                    Palette::TWILIGHT.glow,
                    122.0 * boost,
                    245.0 * boost,
                    if silent { 0.72 } else { 0.48 },
                    2.8,
                );
                self.start_shimmer(1.5, true);
                for _ in 0..2 {
                    self.spawn_twilight_ember(0.4, silent);
                }
            }
            MILESTONE_BEDTIME_OVERDUE => {
                // Past bedtime snooze pulse
                self.spawn_ripple(
                    Palette::MIDNIGHT.glow,
                    126.0 * boost,
                    250.0 * boost,
                    if silent { 0.68 } else { 0.46 },
                    2.7,
                );
                self.start_shimmer(1.4, false);
            }
            _ => (),
        }
        self.nudge_timer = 0.0;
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
        if hovered || overlay_animating {
            return true;
        }
        if self.presence != PresenceVisual::Present {
            return self.palette_t < 1.0
                || self.hover_t > 0.001
                || self.idle_nudge.is_some()
                || self.shimmer.is_some()
                || self.peek_inward > 0.05;
        }
        if !matches!(bedtime, BedtimeVisual::None) {
            return true;
        }
        if WorkPhase::from_worked(worked) != WorkPhase::Work {
            return true;
        }
        self.last_tone == AWAY_TONE
            || self.palette_t < 1.0
            || self.hover_t > 0.001
            || self.fuse_alpha > 0.005
            || self.peek.is_some()
            || self.shimmer.is_some()
            || !self.ripples.is_empty()
            || !self.embers.is_empty()
            || self.base_inward > 0.05
            || self.peek_inward > 0.05
            || self.peek_along.abs() > 0.05
            || self.patrol_current.abs() > 0.05
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        dt: f32,
        worked: u64,
        mode: EffectiveMode,
        hovered: bool,
        cursor_near: bool,
        dragging: bool,
        patrol_min: f32,
        patrol_max: f32,
    ) -> VisualFrame {
        self.step_with_bedtime(
            dt,
            worked,
            mode,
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
        mode: EffectiveMode,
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

        // Track smooth sub-second progression so the shrinking golden fuse glides at 40 FPS
        if worked != self.last_worked_sec {
            self.last_worked_sec = worked;
            self.subsec_accum = 0.0;
        } else if dt > 0.0 {
            self.subsec_accum = (self.subsec_accum + dt).min(0.999);
        }
        let worked_f = worked as f32 + self.subsec_accum;

        let phase = WorkPhase::from_worked(worked);
        let silent = mode == EffectiveMode::SilentVisual;
        let bedtime_takeover = matches!(
            bedtime,
            BedtimeVisual::LastCall { .. } | BedtimeVisual::PastBedtime { .. }
        );
        let in_golden_finale =
            !bedtime_takeover && phase == WorkPhase::Golden && worked >= GOLDEN_FINALE_START;
        let in_bedtime_fuse = matches!(bedtime, BedtimeVisual::LastCall { .. });
        let finale_urgency = if let BedtimeVisual::LastCall { ratio } = bedtime {
            (1.0 - ratio).clamp(0.0, 1.0)
        } else if in_golden_finale {
            ((worked_f - GOLDEN_FINALE_START as f32) / GOLDEN_FINALE_SECS as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if let BedtimeVisual::LastCall { ratio } = bedtime {
            self.fuse_ratio = ratio.clamp(0.0, 1.0);
        } else if in_golden_finale {
            self.fuse_ratio = (1.0 - finale_urgency).clamp(0.0, 1.0);
        }
        let fuse_target = if (in_golden_finale || in_bedtime_fuse) && !dragging {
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

        let insistence = if let BedtimeVisual::PastBedtime { intensity, .. } = bedtime {
            intensity.clamp(0.0, 1.0)
        } else if worked > OVERDUE_STAGE3 {
            ((worked - OVERDUE_STAGE3) as f32 / (20.0 * 60.0)).clamp(0.0, 1.0)
        } else {
            0.0
        };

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

        // Smooth palette crossfade (with warm Gold -> Amber ramp during Golden Finale,
        // and Twilight -> Midnight during bedtime LastCall / PastBedtime)
        let target_tone = match bedtime {
            BedtimeVisual::PastBedtime { .. } => 4,
            BedtimeVisual::LastCall { .. } => 3,
            BedtimeVisual::WindDown if phase == WorkPhase::Work => 3,
            _ => phase.tone_index(),
        };
        if target_tone != self.last_tone {
            self.transition_to_tone(target_tone);
            if !bedtime_takeover && phase == WorkPhase::Overdue1 && self.peek.is_none() {
                self.nudge_timer = 0.0;
            }
        }
        let base_palette = self.advance_palette(dt);
        let palette = if in_bedtime_fuse {
            base_palette.lerp(Palette::MIDNIGHT, smoothstep(finale_urgency))
        } else if in_golden_finale {
            base_palette.lerp(Palette::AMBER, smoothstep(finale_urgency))
        } else {
            base_palette
        };
        self.last_palette = palette;

        // Base inward lean-out by phase.
        // Freeze position completely while actively hovered so the capsule never drifts out from under the cursor.
        if dragging {
            let lerp_rate = 1.0 - (-dt * 6.0).exp();
            self.base_inward += (0.0 - self.base_inward) * lerp_rate;
        } else if !hovered {
            let target_base_inward = match bedtime {
                BedtimeVisual::LastCall { .. } => {
                    let base = if silent { 1.8 } else { 1.2 }
                        + (if silent { 4.2 } else { 3.0 }) * smoothstep(finale_urgency);
                    let bob = if cursor_near {
                        0.0
                    } else {
                        (self.breath_phase * TAU).sin() * 0.9
                    };
                    (base + bob).max(0.0)
                }
                BedtimeVisual::PastBedtime { intensity, .. } => {
                    let base = (if silent { 5.0 } else { 3.5 }) + intensity.clamp(0.0, 1.0) * 4.5;
                    let bob = if cursor_near {
                        0.0
                    } else {
                        (self.breath_phase * TAU).sin() * 1.1
                    };
                    (base + bob).max(0.0)
                }
                _ => match phase {
                    WorkPhase::Work | WorkPhase::Overdue1 => 0.0,
                    WorkPhase::Golden => {
                        if in_golden_finale {
                            // Gently leans out from the edge during the final 60s ("I'm waiting for your click!")
                            let base = if silent { 2.2 } else { 1.6 }
                                + (if silent { 5.2 } else { 3.8 }) * smoothstep(finale_urgency);
                            let bob = if cursor_near {
                                0.0
                            } else {
                                (self.breath_phase * TAU).sin() * (1.1 + 1.0 * finale_urgency)
                            };
                            (base + bob).max(0.0)
                        } else {
                            0.0
                        }
                    }
                    WorkPhase::Overdue2 => {
                        let base = if silent { 8.0 } else { 5.5 };
                        let bob = if cursor_near {
                            0.0
                        } else {
                            (self.clock * TAU / 2.6).sin() * 2.0
                        };
                        base + bob
                    }
                    WorkPhase::Overdue3 => {
                        // Bold unmistakable presence: floats noticeably inward & gently bobs
                        let base = if silent { 16.0 } else { 12.0 } + insistence * 12.0;
                        let bob = if cursor_near {
                            0.0
                        } else {
                            (self.clock * TAU / 1.85).sin() * (3.0 + insistence * 2.5)
                        };
                        base + bob
                    }
                },
            };
            let lerp_rate = 1.0 - (-dt * 6.0).exp();
            self.base_inward += (target_base_inward - self.base_inward) * lerp_rate;
        }

        // Periodic nudges: calm twilight pulses in bedtime mode, or escalating daytime nudges
        if !dragging && !hovered {
            match bedtime {
                BedtimeVisual::PastBedtime { intensity, .. } => {
                    self.nudge_timer += dt;
                    let interval = if silent { 38.0 } else { 52.0 };
                    if self.nudge_timer >= interval && !cursor_near {
                        self.nudge_timer = 0.0;
                        let boost = if silent { 1.2 } else { 0.95 };
                        self.spawn_ripple(
                            Palette::MIDNIGHT.glow,
                            (104.0 + intensity * 28.0) * boost,
                            (215.0 + intensity * 45.0) * boost,
                            if silent { 0.60 } else { 0.38 },
                            2.7,
                        );
                        self.start_shimmer(1.5, false);
                    }
                }
                BedtimeVisual::LastCall { ratio } => {
                    if ratio < 0.2 {
                        self.nudge_timer += dt;
                        if self.nudge_timer >= 20.0 && !cursor_near {
                            self.nudge_timer = 0.0;
                            let boost = if silent { 1.2 } else { 0.95 };
                            self.spawn_ripple(
                                Palette::TWILIGHT.glow.lerp(Palette::MIDNIGHT.glow, finale_urgency),
                                110.0 * boost,
                                225.0 * boost,
                                if silent { 0.62 } else { 0.40 },
                                2.4,
                            );
                            self.start_shimmer(1.3, false);
                        }
                    } else {
                        self.nudge_timer = 0.0;
                    }
                }
                _ => match phase {
                    WorkPhase::Golden if worked >= GOLDEN_FINAL_30_START => {
                        self.nudge_timer += dt;
                        if self.nudge_timer >= 15.0 && !cursor_near {
                            self.nudge_timer = 0.0;
                            let boost = if silent { 1.25 } else { 0.95 };
                            self.start_peek(11.0 * boost, 1.9, 2.6 * boost);
                            self.spawn_ripple(
                                Palette::AMBER.glow,
                                116.0 * boost,
                                228.0 * boost,
                                if silent { 0.70 } else { 0.46 },
                                2.0,
                            );
                            self.start_shimmer(1.15, true);
                            for _ in 0..2 {
                                self.spawn_golden_ember(finale_urgency, silent);
                            }
                        }
                    }
                    WorkPhase::Overdue1 => {
                        self.nudge_timer += dt;
                        let interval = if silent { 110.0 } else { 160.0 };
                        if self.nudge_timer >= interval {
                            self.nudge_timer = 0.0;
                            let boost = if silent { 1.25 } else { 0.9 };
                            self.start_peek(11.0 * boost, 2.3, 1.2);
                            self.spawn_ripple(
                                Palette::RED.glow,
                                88.0 * boost,
                                185.0 * boost,
                                if silent { 0.52 } else { 0.30 },
                                2.1,
                            );
                        }
                    }
                    WorkPhase::Overdue2 => {
                        self.nudge_timer += dt;
                        let interval = if silent { 46.0 } else { 68.0 };
                        if self.nudge_timer >= interval {
                            self.nudge_timer = 0.0;
                            let boost = if silent { 1.25 } else { 1.0 };
                            self.start_peek(16.0 * boost, 2.4, 3.8 * boost);
                            self.spawn_ripple(
                                Palette::RED.glow,
                                112.0 * boost,
                                230.0 * boost,
                                if silent { 0.65 } else { 0.44 },
                                2.3,
                            );
                            self.start_shimmer(1.1, false);
                        }
                    }
                    WorkPhase::Overdue3 => {
                        self.nudge_timer += dt;
                        // Cheeky & persistent every ~18..28s (faster as insistence grows)
                        let base_interval = if silent { 20.0 } else { 27.0 };
                        let interval = (base_interval - insistence * 7.0).max(12.0);
                        if self.nudge_timer >= interval && !cursor_near {
                            self.nudge_timer = 0.0;
                            let boost = if silent { 1.2 } else { 1.0 };
                            let lunge = (22.0 + insistence * 16.0) * boost;
                            self.start_peek(lunge, 2.5, (5.5 + insistence * 3.5) * boost);
                            self.spawn_ripple(
                                Palette::RED.glow,
                                (132.0 + insistence * 24.0) * boost,
                                (255.0 + insistence * 45.0) * boost,
                                if silent { 0.78 } else { 0.58 },
                                2.4,
                            );
                            self.start_shimmer(1.4, true);
                            // Burst a tiny celebratory cluster of luminous embers on lunge
                            for _ in 0..3 {
                                self.spawn_ember(phase, insistence, silent);
                            }
                        }
                    }
                    WorkPhase::Work | WorkPhase::Golden => {
                        self.nudge_timer = 0.0;
                    }
                },
            }
        }

        // Edge patrol in Overdue3 (daytime only) — pauses obediently whenever cursor approaches!
        if !dragging && !bedtime_takeover && phase == WorkPhase::Overdue3 {
            if !cursor_near && !hovered {
                if self.patrol_t < 1.0 {
                    self.patrol_t = (self.patrol_t + dt / self.patrol_duration).min(1.0);
                    let e = ease_in_out_cubic(self.patrol_t);
                    self.patrol_current =
                        self.patrol_start + (self.patrol_target - self.patrol_start) * e;
                } else {
                    self.patrol_cooldown -= dt;
                    if self.patrol_cooldown <= 0.0 {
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
                }
            }
        } else if !dragging && !hovered && self.patrol_current.abs() > 0.05 {
            // Smoothly glide back to home anchor when leaving Overdue3
            self.patrol_current *= (-dt * 5.0).exp();
            if self.patrol_current.abs() <= 0.05 {
                self.patrol_current = 0.0;
            }
        }

        // Advance active peek (smoothly damped; frozen while hovered so the capsule never escapes the cursor)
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
        let (peek_inward, peek_along) = (self.peek_inward, self.peek_along);

        // Advance liquid shimmer
        let shimmer = self.advance_shimmer(dt);

        // Advance ripples
        for ripple in &mut self.ripples {
            ripple.age += dt;
        }
        self.ripples.retain(|r| r.age < r.duration);

        // Spawn & advance luminous embers in Golden final 30s, Overdue2/3, or Bedtime LastCall/PastBedtime
        if !dragging {
            let golden_final_30 =
                !bedtime_takeover && phase == WorkPhase::Golden && worked >= GOLDEN_FINAL_30_START;
            let bedtime_embers = match bedtime {
                BedtimeVisual::LastCall { ratio } if ratio < 0.25 => Some((
                    if silent { 0.85 } else { 0.55 },
                    3usize,
                    finale_urgency,
                )),
                BedtimeVisual::PastBedtime { intensity, .. } => Some((
                    (0.55 + intensity * 0.75) * if silent { 1.2 } else { 1.0 },
                    5usize,
                    0.5 + 0.5 * intensity,
                )),
                _ => None,
            };
            let (spawn_rate, max_embers) = if let Some((rate, max_e, _)) = bedtime_embers {
                (rate, max_e)
            } else if bedtime_takeover {
                (0.0, 0)
            } else {
                let rate = match phase {
                    WorkPhase::Golden if golden_final_30 => if silent { 1.15 } else { 0.72 },
                    WorkPhase::Overdue2 => if silent { 1.15 } else { 0.75 },
                    WorkPhase::Overdue3 => (2.6 + insistence * 2.4) * if silent { 1.25 } else { 1.0 },
                    _ => 0.0,
                };
                let max_e = match phase {
                    WorkPhase::Golden if golden_final_30 => 4,
                    WorkPhase::Overdue2 => 6,
                    WorkPhase::Overdue3 => 16,
                    _ => 0,
                };
                (rate, max_e)
            };
            if spawn_rate > 0.0 {
                self.ember_accum += dt * spawn_rate;
                while self.ember_accum >= 1.0 {
                    self.ember_accum -= 1.0;
                    if self.embers.len() < max_embers {
                        if let Some((_, _, depth)) = bedtime_embers {
                            self.spawn_twilight_ember(depth, silent);
                        } else if golden_final_30 {
                            self.spawn_golden_ember(finale_urgency, silent);
                        } else {
                            self.spawn_ember(phase, insistence, silent);
                        }
                    }
                }
            } else {
                self.ember_accum = 0.0;
            }
        }
        for ember in &mut self.embers {
            ember.age += dt;
            ember.inward += ember.v_inward * dt;
            ember.along += ember.v_along * dt
                + (ember.age * 2.4 + ember.sway_phase).sin() * ember.sway_amp * dt;
            // Gentle air drag
            ember.v_inward *= (-dt * 0.45).exp();
        }
        self.embers.retain(|e| e.age < e.life);

        // Compute breathing glow level
        let silent_glow_mult = if silent { 1.28 } else { 1.0 };
        let breath = match bedtime {
            BedtimeVisual::LastCall { .. } => {
                let wave = 0.5 - 0.5 * (self.breath_phase * TAU).cos();
                (0.24 + (0.44 + 0.18 * finale_urgency) * wave) * silent_glow_mult
            }
            BedtimeVisual::PastBedtime { intensity, .. } => {
                let wave = 0.5 - 0.5 * (self.breath_phase * TAU).cos();
                (0.28 + 0.16 * intensity + 0.42 * wave) * silent_glow_mult
            }
            BedtimeVisual::WindDown if phase == WorkPhase::Work => {
                let wave = 0.5 - 0.5 * (self.breath_phase * TAU).cos();
                (0.10 + 0.22 * wave) * silent_glow_mult
            }
            _ => match phase {
                WorkPhase::Work => 0.0,
                WorkPhase::Golden => {
                    // Smoothly accelerates from 4.0s meditative breath down to 1.35s warm pulse in the final 60s
                    let wave = 0.5 - 0.5 * (self.breath_phase * TAU).cos();
                    let base = 0.24 + 0.18 * finale_urgency;
                    let amp = 0.52 + 0.24 * finale_urgency;
                    (base + amp * wave) * silent_glow_mult
                }
                WorkPhase::Overdue1 => {
                    // 3.1s deeper crimson breath
                    let wave = 0.5 - 0.5 * (self.breath_phase * TAU).cos();
                    (0.32 + 0.56 * wave) * silent_glow_mult
                }
                WorkPhase::Overdue2 => {
                    // Heartbeat lub-dub over 2.3s
                    let hb = heartbeat_wave(self.breath_phase);
                    (0.36 + 0.68 * hb) * silent_glow_mult
                }
                WorkPhase::Overdue3 => {
                    // Lively emphatic double-pulse over 1.75s..1.45s
                    let hb = heartbeat_wave(self.breath_phase);
                    (0.55 + (0.65 + insistence * 0.25) * hb) * silent_glow_mult
                }
            },
        };

        let hover_boost = ease_out_cubic(self.hover_t);
        let glow_level = (breath + hover_boost * 0.28).min(1.5);

        let edge_ribbon = match bedtime {
            BedtimeVisual::PastBedtime { intensity, .. } => {
                let wave = 0.5 - 0.5 * (self.breath_phase * TAU).cos();
                ((0.16 + intensity * 0.24) + 0.10 * wave) * if silent { 1.2 } else { 1.0 }
            }
            BedtimeVisual::LastCall { .. } => 0.0,
            _ => match phase {
                WorkPhase::Overdue2 => (0.14 + 0.12 * heartbeat_wave(self.breath_phase)) * if silent { 1.3 } else { 1.0 },
                WorkPhase::Overdue3 => {
                    let pulse = 0.5 + 0.5 * (self.clock * TAU / 2.8).sin();
                    ((0.30 + insistence * 0.28) + 0.24 * pulse) * if silent { 1.25 } else { 1.0 }
                }
                _ => 0.0,
            },
        }
        .min(0.95);

        let capsule_inward = if dragging {
            0.0
        } else {
            self.base_inward + peek_inward
        };
        let capsule_along = if dragging {
            0.0
        } else {
            (self.patrol_current + peek_along).clamp(patrol_min, patrol_max)
        };

        let fill_ratio = match bedtime {
            BedtimeVisual::LastCall { ratio } => ratio.clamp(0.0, 1.0),
            BedtimeVisual::PastBedtime { snooze_ratio, .. } => snooze_ratio.clamp(0.0, 1.0),
            _ => (worked as f32 / LIMIT as f32).clamp(0.0, 1.0),
        };

        let golden_fuse_alpha = ease_out_cubic(self.fuse_alpha) * if silent { 1.15 } else { 1.0 };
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
        let returning = self.presence == PresenceVisual::Returning;
        self.ripples.clear();

        if let Some(nudge) = &mut self.idle_nudge {
            nudge.age += dt;
            let silent = nudge.mode == EffectiveMode::SilentVisual;
            // Leave a gap between the capsule flashes; the wider edge waves can
            // still trail softly behind each new wavefront.
            let (starts, wave_duration, flash_duration): (&[f32], f32, f32) = if silent {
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
                        max_inward: if silent { 178.0 } else { 104.0 },
                        max_along: if silent { 335.0 } else { 208.0 },
                        intensity: if silent { 0.98 } else { 0.47 },
                        color: amber.glow,
                        origin_along_offset: 0.0,
                    });
                }
                if (0.0..flash_duration).contains(&age) {
                    let beat = (std::f32::consts::PI * age / flash_duration).sin().powi(2);
                    pulse = pulse.max(beat);
                }
            }
            palette = palette.lerp(amber, pulse * if silent { 0.90 } else { 0.42 });
            glow = pulse * if silent { 1.12 } else { 0.43 };
            peek_target = pulse * if silent { 32.0 } else { 12.0 };
            if !silent && nudge.age < flash_duration {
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

        let mut fill_ratio = (worked as f32 / LIMIT as f32).clamp(0.0, 1.0);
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
            phase: WorkPhase::from_worked(worked),
            worked,
            fill_ratio,
            glow_level,
            capsule_inward: self.peek_inward,
            capsule_along: 0.0,
            shimmer,
            edge_ribbon: 0.0,
            finale_urgency: 0.0,
            golden_fuse_ratio: 1.0,
            golden_fuse_alpha: 0.0,
            hover_t: hover_boost,
            hover_boost,
            insistence: 0.0,
            aura_visible: !dragging && (glow_level > 0.02 || !self.ripples.is_empty()),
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
        if (self.hover_t - target).abs() <= speed * dt {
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

    fn start_peek(&mut self, amplitude: f32, duration: f32, wiggle: f32) {
        self.peek = Some(PeekAnim {
            age: 0.0,
            duration,
            amplitude,
            wiggle,
        });
    }

    fn start_shimmer(&mut self, duration: f32, double_pass: bool) {
        self.shimmer = Some(ShimmerAnim {
            age: 0.0,
            duration,
            double_pass,
        });
    }

    fn spawn_ripple(
        &mut self,
        color: Rgb,
        max_inward: f32,
        max_along: f32,
        intensity: f32,
        duration: f32,
    ) {
        if self.ripples.len() >= 4 {
            self.ripples.remove(0);
        }
        self.ripples.push(Ripple {
            age: 0.0,
            duration,
            max_inward,
            max_along,
            intensity,
            color,
            origin_along_offset: self.patrol_current,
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
        assert!(anim.needs_high_fps(1020, false, false));

        anim.trigger_milestone(0, EffectiveMode::SilentVisual);
        assert!(!anim.ripples().is_empty());
        let frame = anim.step(0.08, 1020, EffectiveMode::SilentVisual, false, false, false, -200.0, 200.0);
        assert!(frame.capsule_inward > 0.0);
        assert!(frame.aura_visible);
    }

    #[test]
    fn away_crossfades_then_stays_still_despite_overdue_or_bedtime() {
        let mut anim = Animator::new();
        let mode = EffectiveMode::SilentVisual;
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
    fn silent_idle_nudge_has_three_wider_brighter_waves_and_larger_peeks() {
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

            let (mut peak_aura, mut peak_peek, mut peak_reach, mut peak_warmth) =
                (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
            let mut wave_count = 0;
            let mut latest_wave_age = f32::INFINITY;
            let mut steps = 0;
            while anim.needs_high_fps(WORKED, false, false) && steps < 200 {
                let frame = step(&mut anim);
                peak_peek = peak_peek.max(frame.capsule_inward);
                peak_warmth = peak_warmth.max(frame.palette.mid.r);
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
                assert_eq!(frame.edge_ribbon, 0.0);
                steps += 1;
            }
            assert!(!anim.needs_high_fps(WORKED, false, false));
            let settled = step(&mut anim);
            assert!(!settled.aura_visible);
            assert_eq!(settled.capsule_inward, 0.0);
            assert_eq!(settled.palette.mid.argb(1.0), Palette::AWAY.mid.argb(1.0));
            (peak_aura, peak_peek, peak_reach, peak_warmth, wave_count, steps as f32 * DT)
        };

        let (sound_aura, sound_peek, sound_reach, sound_warmth, sound_waves, sound_secs) =
            measure(EffectiveMode::Sound);
        let (silent_aura, silent_peek, silent_reach, silent_warmth, silent_waves, silent_secs) =
            measure(EffectiveMode::SilentVisual);
        assert_eq!((sound_waves, silent_waves), (1, 3));
        assert!((2.0..=2.05).contains(&sound_secs));
        assert!((3.8..=3.85).contains(&silent_secs));
        assert!(silent_aura > sound_aura * 1.8);
        assert!(silent_peek > sound_peek * 2.0);
        assert!(silent_reach > sound_reach && silent_warmth > sound_warmth);
    }

    #[test]
    fn return_shimmer_sweeps_from_away_to_blue_and_then_sleeps() {
        let mut anim = Animator::new();
        anim.set_away(true);
        let step = |anim: &mut Animator, dt| {
            anim.step(dt, 0, EffectiveMode::Sound, false, false, false, -180.0, 180.0)
        };
        for _ in 0..30 {
            step(&mut anim, 0.05);
        }
        // Starting the return during a nudge cancels the amber cue, without snapping colors.
        anim.trigger_idle_nudge(EffectiveMode::SilentVisual);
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
        for _ in 0..80 {
            let f = anim.step(0.05, 3000, EffectiveMode::SilentVisual, false, false, false, -180.0, 180.0);
            max_inward = max_inward.max(f.capsule_inward);
        }
        assert!(max_inward > 15.0);
        assert!(!anim.embers().is_empty());

        let before = anim.step(0.05, 3000, EffectiveMode::SilentVisual, false, true, false, -180.0, 180.0);
        let after = anim.step(0.05, 3000, EffectiveMode::SilentVisual, false, true, false, -180.0, 180.0);
        assert!((after.capsule_along - before.capsule_along).abs() < 0.001);
    }

    #[test]
    fn hover_keeps_docked_capsule_anchored_at_edge_and_steadies_overdue2() {
        // Hovering in Work / Golden / Overdue1 must never shift the capsule off the screen edge,
        // otherwise a cursor resting on the outermost screen pixels loses hit-test and flickers the HUD.
        for worked in [300u64, 1080, 1500] {
            let mut anim = Animator::new();
            let mut last_hover_t = 0.0f32;
            for _ in 0..20 {
                let frame = anim.step(0.025, worked, EffectiveMode::Sound, true, true, false, -180.0, 180.0);
                assert_eq!(frame.capsule_inward, 0.0);
                last_hover_t = frame.hover_t;
            }
            assert!((last_hover_t - 1.0).abs() < 0.001);
        }

        // Hovering in Overdue2 pauses bobbing and holds capsule steady under the cursor.
        let mut anim = Animator::new();
        for _ in 0..60 {
            anim.step(0.05, 2000, EffectiveMode::Sound, false, false, false, -180.0, 180.0);
        }
        let locked = anim.step(0.05, 2000, EffectiveMode::Sound, true, true, false, -180.0, 180.0);
        for _ in 0..30 {
            let next = anim.step(0.05, 2000, EffectiveMode::Sound, true, true, false, -180.0, 180.0);
            assert_eq!(next.capsule_inward, locked.capsule_inward);
            assert_eq!(next.capsule_along, locked.capsule_along);
        }

        // Triggering a milestone while hovered plays ripples/shimmer without moving the capsule off the edge.
        let mut anim = Animator::new();
        anim.step(0.05, 1019, EffectiveMode::SilentVisual, true, true, false, -180.0, 180.0);
        anim.trigger_milestone(0, EffectiveMode::SilentVisual);
        assert!(!anim.ripples().is_empty());
        for _ in 0..20 {
            let f = anim.step(0.05, 1020, EffectiveMode::SilentVisual, true, true, false, -180.0, 180.0);
            assert_eq!(f.capsule_inward, 0.0);
            assert_eq!(f.capsule_along, 0.0);
        }

        // Hovering mid-peek freezes position while hovered and resumes cleanly once unhovered.
        let mut anim = Animator::new();
        anim.trigger_milestone(1, EffectiveMode::SilentVisual);
        for _ in 0..8 {
            anim.step(0.05, 1200, EffectiveMode::SilentVisual, false, false, false, -180.0, 180.0);
        }
        let frozen = anim.step(0.05, 1200, EffectiveMode::SilentVisual, true, true, false, -180.0, 180.0);
        assert!(frozen.capsule_inward > 0.0);
        for _ in 0..20 {
            let f = anim.step(0.05, 1200, EffectiveMode::SilentVisual, true, true, false, -180.0, 180.0);
            assert_eq!(f.capsule_inward, frozen.capsule_inward);
            assert_eq!(f.capsule_along, frozen.capsule_along);
        }
        for _ in 0..100 {
            anim.step(0.05, 1200, EffectiveMode::SilentVisual, false, false, false, -180.0, 180.0);
        }
        let returned = anim.step(0.05, 1200, EffectiveMode::SilentVisual, false, false, false, -180.0, 180.0);
        assert_eq!(returned.capsule_inward, 0.0);
    }

    #[test]
    fn golden_finale_warms_shrinks_fuse_leans_out_and_freezes_on_hover() {
        let mut anim = Animator::new();
        // Before 22:00 (e.g. 21:00 = 1260s): calm golden, no fuse, no base lean-out
        for _ in 0..40 {
            anim.step(0.05, 1260, EffectiveMode::Sound, false, false, false, -180.0, 180.0);
        }
        let calm = anim.step(0.05, 1260, EffectiveMode::Sound, false, false, false, -180.0, 180.0);
        assert_eq!(calm.finale_urgency, 0.0);
        assert_eq!(calm.golden_fuse_alpha, 0.0);
        assert_eq!(calm.capsule_inward, 0.0);

        // At 22:00 (1320s): Last Call milestone triggers peek, ripple, shimmer, and warm golden embers
        anim.trigger_milestone(MILESTONE_GOLDEN_LAST_MIN, EffectiveMode::SilentVisual);
        assert!(!anim.ripples().is_empty());
        assert!(!anim.embers().is_empty());
        assert_eq!(anim.embers()[0].core_color.g, Palette::GOLD.meniscus.g);

        // Advance through 22:05 -> 22:45 -> 22:55 and check fuse shrinks + color warms toward Amber
        let mut early_fuse = 0.0f32;
        for _ in 0..25 {
            let f = anim.step(0.05, 1325, EffectiveMode::Sound, false, false, false, -180.0, 180.0);
            early_fuse = f.golden_fuse_ratio;
        }
        let f_mid = anim.step(0.05, 1350, EffectiveMode::Sound, false, false, false, -180.0, 180.0);
        assert!(f_mid.golden_fuse_alpha > 0.8);
        assert!(f_mid.golden_fuse_ratio < early_fuse);
        assert!(f_mid.finale_urgency > 0.45 && f_mid.finale_urgency < 0.6);

        // Wait for peek to finish and verify steady finale base lean-out at 22:55 (1375s)
        let mut late = f_mid;
        for _ in 0..80 {
            late = anim.step(0.05, 1375, EffectiveMode::Sound, false, false, false, -180.0, 180.0);
        }
        assert!(late.golden_fuse_ratio < 0.15);
        assert!(late.capsule_inward > 2.0);
        assert!(late.palette.mid.g < Palette::GOLD.mid.g - 40.0);

        // Hovering during Golden Finale freezes capsule position rock-steady under the cursor
        let locked = anim.step(0.05, 1375, EffectiveMode::Sound, true, true, false, -180.0, 180.0);
        for _ in 0..25 {
            let held = anim.step(0.05, 1375, EffectiveMode::Sound, true, true, false, -180.0, 180.0);
            assert_eq!(held.capsule_inward, locked.capsule_inward);
            assert_eq!(held.capsule_along, locked.capsule_along);
        }

        // After 23:00 (1381s): golden fuse smoothly fades out to 0
        let mut after = late;
        for _ in 0..30 {
            after = anim.step(0.05, 1381, EffectiveMode::Sound, false, false, false, -180.0, 180.0);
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
            EffectiveMode::Sound,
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
                EffectiveMode::Sound,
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
                EffectiveMode::Sound,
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
                EffectiveMode::Sound,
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
