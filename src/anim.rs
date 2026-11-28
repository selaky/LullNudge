use crate::audio::EffectiveMode;
use crate::model::{BONUS, LIMIT, WORK};
use std::f32::consts::TAU;

pub const OVERDUE_STAGE2: u64 = 30 * 60;
pub const OVERDUE_STAGE3: u64 = 40 * 60;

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

    pub const RED: Self = Self {
        top: Rgb::new(255, 118, 108),
        mid: Rgb::new(255, 69, 58),
        bottom: Rgb::new(204, 28, 36),
        glow: Rgb::new(255, 58, 48),
        meniscus: Rgb::new(255, 214, 210),
        accent_text: Rgb::new(255, 112, 104),
    };

    pub fn for_tone(index: usize) -> Self {
        match index {
            0 => Self::BLUE,
            1 => Self::GOLD,
            _ => Self::RED,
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
    /// Ambient edge ribbon intensity for Overdue3 (0.0..1.0)
    pub edge_ribbon: f32,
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
    from_palette: Palette,
    to_palette: Palette,
    palette_t: f32,
    last_tone: usize,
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
            from_palette: Palette::BLUE,
            to_palette: Palette::BLUE,
            palette_t: 1.0,
            last_tone: 0,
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
        let current = self.current_palette();
        self.from_palette = current;
        self.to_palette = Palette::BLUE;
        self.palette_t = 0.0;
        self.last_tone = 0;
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
        let silent = mode == EffectiveMode::SilentVisual;
        let boost = if silent { 1.35 } else { 0.92 };
        match index {
            0 => {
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
            1 => {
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
            2 => {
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

    pub fn needs_high_fps(&self, worked: u64, hovered: bool, overlay_animating: bool) -> bool {
        if hovered || overlay_animating {
            return true;
        }
        if WorkPhase::from_worked(worked) != WorkPhase::Work {
            return true;
        }
        self.palette_t < 1.0
            || self.hover_t > 0.001
            || self.peek.is_some()
            || self.shimmer.is_some()
            || !self.ripples.is_empty()
            || !self.embers.is_empty()
            || self.base_inward > 0.05
            || self.peek_inward > 0.05
            || self.peek_along.abs() > 0.05
            || self.patrol_current.abs() > 0.05
    }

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
        let dt = dt.clamp(0.0, 0.12);
        self.clock += dt;

        let phase = WorkPhase::from_worked(worked);
        let silent = mode == EffectiveMode::SilentVisual;
        let insistence = if worked > OVERDUE_STAGE3 {
            ((worked - OVERDUE_STAGE3) as f32 / (20.0 * 60.0)).clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Smooth palette crossfade
        let target_tone = phase.tone_index();
        if target_tone != self.last_tone {
            self.from_palette = self.current_palette();
            self.to_palette = Palette::for_tone(target_tone);
            self.palette_t = 0.0;
            self.last_tone = target_tone;
            // Entering Stage 2 or 3 gets an immediate expressive cue
            if phase == WorkPhase::Overdue1 && self.peek.is_none() {
                self.nudge_timer = 0.0;
            }
        }
        if self.palette_t < 1.0 {
            self.palette_t = (self.palette_t + dt / 1.35).min(1.0);
        }
        let palette = self.current_palette();

        // Hover HUD smooth interpolation
        let hover_target = if hovered && !dragging { 1.0 } else { 0.0 };
        let hover_speed = if hover_target > self.hover_t {
            1.0 / 0.17
        } else {
            1.0 / 0.15
        };
        if (self.hover_t - hover_target).abs() <= hover_speed * dt {
            self.hover_t = hover_target;
        } else if self.hover_t < hover_target {
            self.hover_t += hover_speed * dt;
        } else {
            self.hover_t -= hover_speed * dt;
        }

        // Base inward lean-out by phase.
        // Freeze position completely while actively hovered so the capsule never drifts out from under the cursor.
        if dragging {
            let lerp_rate = 1.0 - (-dt * 6.0).exp();
            self.base_inward += (0.0 - self.base_inward) * lerp_rate;
        } else if !hovered {
            let target_base_inward = match phase {
                WorkPhase::Work | WorkPhase::Golden | WorkPhase::Overdue1 => 0.0,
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
            };
            let lerp_rate = 1.0 - (-dt * 6.0).exp();
            self.base_inward += (target_base_inward - self.base_inward) * lerp_rate;
        }

        // Periodic overdue nudges (peek + ripple + shimmer)
        if !dragging && !hovered {
            match phase {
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
            }
        }

        // Edge patrol in Overdue3 — pauses obediently whenever cursor approaches!
        if !dragging && phase == WorkPhase::Overdue3 {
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
        let shimmer = if let Some(mut s) = self.shimmer {
            s.age += dt;
            if s.age >= s.duration {
                self.shimmer = None;
                None
            } else {
                let raw = s.age / s.duration;
                let pos = if s.double_pass {
                    (raw * 2.0) % 1.0
                } else {
                    raw
                };
                self.shimmer = Some(s);
                Some(ease_in_out_cubic(pos))
            }
        } else {
            None
        };

        // Advance ripples
        for ripple in &mut self.ripples {
            ripple.age += dt;
        }
        self.ripples.retain(|r| r.age < r.duration);

        // Spawn & advance luminous embers in Overdue2 and Overdue3
        if !dragging {
            let spawn_rate = match phase {
                WorkPhase::Overdue2 => if silent { 1.15 } else { 0.75 },
                WorkPhase::Overdue3 => (2.6 + insistence * 2.4) * if silent { 1.25 } else { 1.0 },
                _ => 0.0,
            };
            let max_embers = match phase {
                WorkPhase::Overdue2 => 6,
                WorkPhase::Overdue3 => 16,
                _ => 0,
            };
            if spawn_rate > 0.0 {
                self.ember_accum += dt * spawn_rate;
                while self.ember_accum >= 1.0 {
                    self.ember_accum -= 1.0;
                    if self.embers.len() < max_embers {
                        self.spawn_ember(phase, insistence, silent);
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
        let breath = match phase {
            WorkPhase::Work => 0.0,
            WorkPhase::Golden => {
                // 4.0s meditative deep breath
                let wave = 0.5 - 0.5 * (self.clock * TAU / 4.0).cos();
                (0.24 + 0.52 * wave) * silent_glow_mult
            }
            WorkPhase::Overdue1 => {
                // 3.1s deeper crimson breath
                let wave = 0.5 - 0.5 * (self.clock * TAU / 3.1).cos();
                (0.32 + 0.56 * wave) * silent_glow_mult
            }
            WorkPhase::Overdue2 => {
                // Heartbeat lub-dub over 2.3s
                let hb = heartbeat_wave(self.clock / 2.3);
                (0.36 + 0.68 * hb) * silent_glow_mult
            }
            WorkPhase::Overdue3 => {
                // Lively emphatic double-pulse over 1.75s..1.45s
                let period = 1.75 - insistence * 0.3;
                let hb = heartbeat_wave(self.clock / period);
                (0.55 + (0.65 + insistence * 0.25) * hb) * silent_glow_mult
            }
        };

        let hover_boost = ease_out_cubic(self.hover_t);
        let glow_level = (breath + hover_boost * 0.28).min(1.5);

        let edge_ribbon = match phase {
            WorkPhase::Overdue2 => (0.14 + 0.12 * heartbeat_wave(self.clock / 2.3)) * if silent { 1.3 } else { 1.0 },
            WorkPhase::Overdue3 => {
                let pulse = 0.5 + 0.5 * (self.clock * TAU / 2.8).sin();
                ((0.30 + insistence * 0.28) + 0.24 * pulse) * if silent { 1.25 } else { 1.0 }
            }
            _ => 0.0,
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

        let aura_visible = !dragging
            && (glow_level > 0.02
                || !self.ripples.is_empty()
                || !self.embers.is_empty()
                || edge_ribbon > 0.01);

        VisualFrame {
            palette,
            phase,
            worked,
            fill_ratio: (worked as f32 / LIMIT as f32).clamp(0.0, 1.0),
            glow_level,
            capsule_inward,
            capsule_along,
            shimmer,
            edge_ribbon,
            hover_t: hover_boost,
            hover_boost,
            insistence,
            aura_visible,
        }
    }

    fn current_palette(&self) -> Palette {
        self.from_palette
            .lerp(self.to_palette, smoothstep(self.palette_t))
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
}
