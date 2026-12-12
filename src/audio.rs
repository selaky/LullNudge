use std::{
    f64::consts::{FRAC_PI_2, PI, TAU},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc,
    },
};
use windows::{
    Win32::{
        Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK},
        Media::Audio::{
            Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, PlaySoundA,
            SND_MEMORY, SND_NODEFAULT, SND_SYNC, eConsole, eRender,
        },
        System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        },
    },
    core::PCSTR,
};

const SAMPLE_RATE: u32 = 44_100;
const CHANNELS: u16 = 2;
const BITS_PER_SAMPLE: u16 = 16;
const LEAD_SILENCE_SECS: f64 = 0.020;
const TAIL_SILENCE_SECS: f64 = 0.035;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub enum SoundCue {
    GoldenEnter = 0,
    OptimalRest = 1,
    GoldenLastMin = 2,
    GoldenLast30s = 3,
    Overdue = 4,
    RestDone = 5,
    BedtimeWindDown = 6,
    BedtimeLastCall = 7,
    BedtimeCurtain = 8,
    IdleNudge = 9,
}

impl SoundCue {
    pub const ALL: [Self; 10] = [
        Self::GoldenEnter,
        Self::OptimalRest,
        Self::GoldenLastMin,
        Self::GoldenLast30s,
        Self::Overdue,
        Self::RestDone,
        Self::BedtimeWindDown,
        Self::BedtimeLastCall,
        Self::BedtimeCurtain,
        Self::IdleNudge,
    ];
}

pub struct SoundPlayer {
    sender: mpsc::Sender<(SoundCue, u8)>,
    config: Arc<(AtomicBool, AtomicU8)>,
}

impl SoundPlayer {
    pub fn spawn() -> Self {
        let (sender, receiver) = mpsc::channel::<(SoundCue, u8)>();
        std::thread::spawn(move || {
            let mut cache: [Option<Vec<u8>>; SoundCue::ALL.len()] = Default::default();
            while let Ok(mut latest) = receiver.recv() {
                // If multiple cues queued up (e.g., after sleep/wake), play the latest one.
                while let Ok(next) = receiver.try_recv() {
                    latest = next;
                }
                let (cue, volume) = latest;
                let wav = cache[cue as usize].get_or_insert_with(|| synthesize_cue_wav(cue));
                if volume == 100 {
                    play_wav_sync(wav);
                } else {
                    play_wav_sync(&scale_wav_volume(wav, volume));
                }
            }
        });
        Self {
            sender,
            config: Arc::new((AtomicBool::new(true), AtomicU8::new(100))),
        }
    }

    pub fn set_config(&self, enabled: bool, volume: u8) {
        self.config.1.store(volume.min(100), Ordering::Relaxed);
        self.config.0.store(enabled, Ordering::Relaxed);
    }

    pub fn play(&self, cue: SoundCue) {
        if self.config.0.load(Ordering::Relaxed) {
            self.preview(cue);
        }
    }

    pub fn preview(&self, cue: SoundCue) {
        let volume = self.config.1.load(Ordering::Relaxed);
        if volume > 0 {
            let _ = self.sender.send((cue, volume));
        }
    }
}

// Our encoder always emits a 44-byte header followed by interleaved signed PCM.
fn scale_wav_volume(wav: &[u8], volume: u8) -> Vec<u8> {
    let mut scaled = wav.to_vec();
    let gain = f64::from(volume.min(100)) / 100.0;
    for bytes in scaled[44..].chunks_exact_mut(2) {
        let sample = i16::from_le_bytes([bytes[0], bytes[1]]);
        let adjusted = (f64::from(sample) * gain).round() as i16;
        bytes.copy_from_slice(&adjusted.to_le_bytes());
    }
    scaled
}

#[derive(Clone, Copy)]
struct Note {
    start: f64,
    duration: f64,
    freq: f64,
    gain: f64,
    attack: f64,
    decay_tau: f64,
    pan: f64,
}

#[derive(Clone, Copy)]
struct Timbre {
    harm2: f64,
    harm2_decay: f64,
    harm3: f64,
    harm3_decay: f64,
    sub_oct: f64,
    sub_decay: f64,
    shimmer_weight: f64,
    shimmer_detune_hz: f64,
    master_gain: f64,
}

const DAYTIME_CHIME: Timbre = Timbre {
    harm2: 0.20,
    harm2_decay: 0.42,
    harm3: 0.055,
    harm3_decay: 0.20,
    sub_oct: 0.0,
    sub_decay: 1.0,
    shimmer_weight: 0.0,
    shimmer_detune_hz: 0.0,
    master_gain: 0.50,
};

const DAYTIME_GENTLE: Timbre = Timbre {
    master_gain: 0.46,
    ..DAYTIME_CHIME
};

const DAYTIME_WARM: Timbre = Timbre {
    harm2: 0.16,
    harm2_decay: 0.35,
    harm3: 0.025,
    harm3_decay: 0.15,
    sub_oct: 0.08,
    sub_decay: 0.80,
    shimmer_weight: 0.04,
    shimmer_detune_hz: 0.6,
    master_gain: 0.48,
};

const NIGHT_LULLABY: Timbre = Timbre {
    harm2: 0.09,
    harm2_decay: 0.35,
    harm3: 0.01,
    harm3_decay: 0.15,
    sub_oct: 0.12,
    sub_decay: 0.85,
    shimmer_weight: 0.06,
    shimmer_detune_hz: 0.7,
    master_gain: 0.36,
};

const NIGHT_CURTAIN: Timbre = Timbre {
    master_gain: 0.38,
    ..NIGHT_LULLABY
};

const IDLE_WOOD_CHIME: Timbre = Timbre {
    harm2: 0.075,
    harm2_decay: 0.28,
    harm3: 0.018,
    harm3_decay: 0.12,
    sub_oct: 0.10,
    sub_decay: 0.72,
    shimmer_weight: 0.0,
    shimmer_detune_hz: 0.0,
    master_gain: 0.34,
};

fn cue_spec(cue: SoundCue) -> (Timbre, &'static [Note]) {
    // Standard equal-temperament frequencies (A4 = 440 Hz)
    const C4: f64 = 261.63;
    const E4: f64 = 329.63;
    const F4: f64 = 349.23;
    const G4: f64 = 392.00;
    const A4: f64 = 440.00;
    const C5: f64 = 523.25;
    const D5: f64 = 587.33;
    const E5: f64 = 659.25;
    const G5: f64 = 783.99;
    const A5: f64 = 880.00;
    const B5: f64 = 987.77;
    const C6: f64 = 1046.50;
    const D6: f64 = 1174.66;

    const GOLDEN_ENTER: &[Note] = &[
        Note { start: 0.00, duration: 0.72, freq: C5, gain: 0.85, attack: 0.010, decay_tau: 0.22, pan: -0.14 },
        Note { start: 0.13, duration: 0.85, freq: G5, gain: 1.00, attack: 0.010, decay_tau: 0.28, pan: 0.14 },
    ];
    const OPTIMAL_REST: &[Note] = &[
        Note { start: 0.00, duration: 0.70, freq: E5, gain: 0.82, attack: 0.009, decay_tau: 0.21, pan: -0.18 },
        Note { start: 0.11, duration: 0.75, freq: G5, gain: 0.90, attack: 0.009, decay_tau: 0.23, pan: 0.00 },
        Note { start: 0.22, duration: 0.95, freq: C6, gain: 1.00, attack: 0.009, decay_tau: 0.31, pan: 0.18 },
    ];
    const GOLDEN_LAST_MIN: &[Note] = &[
        Note { start: 0.00, duration: 0.62, freq: G5, gain: 0.82, attack: 0.008, decay_tau: 0.18, pan: -0.16 },
        Note { start: 0.095, duration: 0.65, freq: B5, gain: 0.90, attack: 0.008, decay_tau: 0.20, pan: 0.00 },
        Note { start: 0.19, duration: 0.85, freq: D6, gain: 1.00, attack: 0.008, decay_tau: 0.26, pan: 0.16 },
    ];
    const GOLDEN_LAST_30S: &[Note] = &[
        Note { start: 0.00, duration: 0.55, freq: B5, gain: 0.86, attack: 0.007, decay_tau: 0.16, pan: -0.12 },
        Note { start: 0.09, duration: 0.72, freq: D6, gain: 1.00, attack: 0.007, decay_tau: 0.23, pan: 0.12 },
    ];
    const OVERDUE: &[Note] = &[
        Note { start: 0.00, duration: 0.85, freq: A4, gain: 0.92, attack: 0.014, decay_tau: 0.26, pan: -0.12 },
        Note { start: 0.19, duration: 1.05, freq: E4, gain: 1.00, attack: 0.016, decay_tau: 0.35, pan: 0.12 },
    ];
    const REST_DONE: &[Note] = &[
        Note { start: 0.00, duration: 0.90, freq: C5, gain: 0.78, attack: 0.010, decay_tau: 0.28, pan: -0.22 },
        Note { start: 0.085, duration: 0.92, freq: E5, gain: 0.85, attack: 0.010, decay_tau: 0.29, pan: -0.07 },
        Note { start: 0.17, duration: 0.95, freq: G5, gain: 0.92, attack: 0.010, decay_tau: 0.31, pan: 0.07 },
        Note { start: 0.255, duration: 1.15, freq: B5, gain: 1.00, attack: 0.011, decay_tau: 0.38, pan: 0.22 },
    ];
    // Bedtime cues: warm, unhurried cradle chords instead of clipped descending beeps
    const BEDTIME_WINDDOWN: &[Note] = &[
        Note { start: 0.00, duration: 1.25, freq: F4, gain: 0.88, attack: 0.026, decay_tau: 0.42, pan: -0.18 },
        Note { start: 0.22, duration: 1.20, freq: C5, gain: 0.82, attack: 0.026, decay_tau: 0.38, pan: 0.14 },
        Note { start: 0.46, duration: 1.35, freq: A4, gain: 1.00, attack: 0.028, decay_tau: 0.48, pan: 0.00 },
    ];
    const BEDTIME_LAST_CALL: &[Note] = &[
        Note { start: 0.00, duration: 1.15, freq: G4, gain: 0.86, attack: 0.028, decay_tau: 0.38, pan: -0.16 },
        Note { start: 0.23, duration: 1.15, freq: A4, gain: 0.90, attack: 0.028, decay_tau: 0.38, pan: 0.14 },
        Note { start: 0.46, duration: 1.45, freq: C4, gain: 0.74, attack: 0.038, decay_tau: 0.54, pan: -0.06 },
        Note { start: 0.48, duration: 1.40, freq: E4, gain: 0.96, attack: 0.030, decay_tau: 0.50, pan: 0.04 },
    ];
    const BEDTIME_CURTAIN: &[Note] = &[
        Note { start: 0.00, duration: 1.85, freq: C4, gain: 0.90, attack: 0.036, decay_tau: 0.65, pan: -0.20 },
        Note { start: 0.18, duration: 1.70, freq: G4, gain: 0.84, attack: 0.034, decay_tau: 0.58, pan: 0.18 },
        Note { start: 0.38, duration: 1.65, freq: E4, gain: 0.92, attack: 0.034, decay_tau: 0.58, pan: -0.08 },
        Note { start: 0.62, duration: 1.55, freq: C5, gain: 0.52, attack: 0.042, decay_tau: 0.52, pan: 0.10 },
    ];

    const IDLE_NUDGE: &[Note] = &[
        Note { start: 0.00, duration: 0.17, freq: D5, gain: 1.00, attack: 0.008, decay_tau: 0.067, pan: -0.08 },
        Note { start: 0.18, duration: 0.19, freq: A5, gain: 0.84, attack: 0.008, decay_tau: 0.072, pan: 0.08 },
    ];

    match cue {
        SoundCue::GoldenEnter => (DAYTIME_GENTLE, GOLDEN_ENTER),
        SoundCue::OptimalRest => (DAYTIME_CHIME, OPTIMAL_REST),
        SoundCue::GoldenLastMin => (DAYTIME_CHIME, GOLDEN_LAST_MIN),
        SoundCue::GoldenLast30s => (DAYTIME_CHIME, GOLDEN_LAST_30S),
        SoundCue::Overdue => (DAYTIME_WARM, OVERDUE),
        SoundCue::RestDone => (DAYTIME_CHIME, REST_DONE),
        SoundCue::BedtimeWindDown => (NIGHT_LULLABY, BEDTIME_WINDDOWN),
        SoundCue::BedtimeLastCall => (NIGHT_LULLABY, BEDTIME_LAST_CALL),
        SoundCue::BedtimeCurtain => (NIGHT_CURTAIN, BEDTIME_CURTAIN),
        SoundCue::IdleNudge => (IDLE_WOOD_CHIME, IDLE_NUDGE),
    }
}

pub fn synthesize_cue_wav(cue: SoundCue) -> Vec<u8> {
    let (timbre, notes) = cue_spec(cue);
    let content_secs = notes
        .iter()
        .map(|n| n.start + n.duration)
        .fold(0.0_f64, f64::max);
    let total_secs = LEAD_SILENCE_SECS + content_secs + TAIL_SILENCE_SECS;
    let total_frames = (total_secs * SAMPLE_RATE as f64).ceil() as usize;

    let mut left = vec![0.0_f64; total_frames];
    let mut right = vec![0.0_f64; total_frames];

    for note in notes {
        let start_frame = ((LEAD_SILENCE_SECS + note.start) * SAMPLE_RATE as f64).round() as usize;
        let note_frames = (note.duration * SAMPLE_RATE as f64).ceil() as usize;
        let taper = (note.duration * 0.16).clamp(0.08, 0.22);
        let pan_angle = (note.pan.clamp(-1.0, 1.0) + 1.0) * 0.5 * FRAC_PI_2;
        let left_pan = pan_angle.cos();
        let right_pan = pan_angle.sin();
        let w1 = TAU * note.freq;
        let w2 = w1 * 2.0;
        let w3 = w1 * 3.0;
        let w_sub = w1 * 0.5;
        let w_shim = TAU * (note.freq + timbre.shimmer_detune_hz);

        for i in 0..note_frames {
            let idx = start_frame + i;
            if idx >= total_frames {
                break;
            }
            let t = i as f64 / SAMPLE_RATE as f64;
            let attack_env = if t < note.attack {
                0.5 * (1.0 - (PI * t / note.attack).cos())
            } else {
                1.0
            };
            let end_env = if t > note.duration - taper {
                let u = ((note.duration - t) / taper).clamp(0.0, 1.0);
                0.5 * (1.0 - (PI * u).cos())
            } else {
                1.0
            };
            let t_decay = (t - note.attack).max(0.0);
            let base_decay = (-t_decay / note.decay_tau).exp();

            let mut sample = (w1 * t).sin() * base_decay;
            if timbre.harm2 > 0.0 {
                sample += timbre.harm2
                    * (w2 * t).sin()
                    * (-t_decay / (note.decay_tau * timbre.harm2_decay)).exp();
            }
            if timbre.harm3 > 0.0 {
                sample += timbre.harm3
                    * (w3 * t).sin()
                    * (-t_decay / (note.decay_tau * timbre.harm3_decay)).exp();
            }
            if timbre.sub_oct > 0.0 {
                sample += timbre.sub_oct
                    * (w_sub * t).sin()
                    * (-t_decay / (note.decay_tau * timbre.sub_decay)).exp();
            }
            if timbre.shimmer_weight > 0.0 {
                sample += timbre.shimmer_weight * (w_shim * t).sin() * base_decay;
            }

            let shaped = sample * note.gain * attack_env * end_env;
            left[idx] += shaped * left_pan;
            right[idx] += shaped * right_pan;
        }
    }

    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f64, |acc, &v| acc.max(v.abs()));
    let scale = if peak > 1e-6 {
        timbre.master_gain / peak
    } else {
        0.0
    };

    encode_pcm_wav(&left, &right, scale)
}

fn encode_pcm_wav(left: &[f64], right: &[f64], scale: f64) -> Vec<u8> {
    let frames = left.len().min(right.len());
    let data_bytes = (frames * CHANNELS as usize * (BITS_PER_SAMPLE as usize / 8)) as u32;
    let byte_rate = SAMPLE_RATE * CHANNELS as u32 * (BITS_PER_SAMPLE as u32 / 8);
    let block_align = CHANNELS * (BITS_PER_SAMPLE / 8);

    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // WAVE_FORMAT_PCM
    wav.extend_from_slice(&CHANNELS.to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&BITS_PER_SAMPLE.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    for i in 0..frames {
        let l = (left[i] * scale * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
        let r = (right[i] * scale * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
        wav.extend_from_slice(&l.to_le_bytes());
        wav.extend_from_slice(&r.to_le_bytes());
    }
    wav
}

fn play_wav_sync(wav: &[u8]) {
    unsafe {
        let _ = PlaySoundA(
            PCSTR(wav.as_ptr()),
            None,
            SND_MEMORY | SND_SYNC | SND_NODEFAULT,
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u32)]
pub enum VisualCueMode {
    #[default]
    Auto = 0,
    Standard = 1,
    Enhanced = 2,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VisualCueLevel {
    Standard,
    Enhanced,
}

impl VisualCueLevel {
    pub fn is_enhanced(self) -> bool {
        self == Self::Enhanced
    }
}

impl VisualCueMode {
    pub fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Auto),
            1 => Some(Self::Standard),
            2 => Some(Self::Enhanced),
            _ => None,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Standard,
            Self::Standard => Self::Enhanced,
            Self::Enhanced => Self::Auto,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Auto => Self::Enhanced,
            Self::Standard => Self::Auto,
            Self::Enhanced => Self::Standard,
        }
    }

    pub fn resolve(self, system_muted: bool) -> VisualCueLevel {
        match self {
            Self::Auto => {
                if system_muted {
                    VisualCueLevel::Enhanced
                } else {
                    VisualCueLevel::Standard
                }
            }
            Self::Standard => VisualCueLevel::Standard,
            Self::Enhanced => VisualCueLevel::Enhanced,
        }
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
    fn mute_blocks_play_but_not_preview_and_volume_is_captured_when_queued() {
        let (sender, rx) = mpsc::channel();
        let player = SoundPlayer {
            sender,
            config: Arc::default(),
        };
        player.set_config(false, 35);
        player.play(SoundCue::GoldenEnter);
        player.preview(SoundCue::RestDone);
        player.set_config(true, 0);
        player.play(SoundCue::Overdue);
        player.preview(SoundCue::Overdue);
        player.set_config(true, 200);
        player.play(SoundCue::OptimalRest);
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [(SoundCue::RestDone, 35), (SoundCue::OptimalRest, 100)]
        );
    }

    #[test]
    fn volume_preserves_wav_header_and_scales_signed_stereo_samples_without_compounding() {
        let mut wav = encode_pcm_wav(&[0.0; 3], &[0.0; 3], 1.0);
        let samples = [i16::MIN, i16::MAX, -501, 501, 0, -2];
        let pcm: Vec<_> = samples.into_iter().flat_map(i16::to_le_bytes).collect();
        wav[44..].copy_from_slice(&pcm);
        for (volume, expected) in [
            (0, [0; 6]),
            (50, [-16384, 16384, -251, 251, 0, -1]),
            (25, [-8192, 8192, -125, 125, 0, -1]),
            (100, samples),
            (255, samples),
        ] {
            let scaled = scale_wav_volume(&wav, volume);
            assert_eq!(scaled[..44], wav[..44]);
            assert_eq!(
                scaled[44..],
                expected
                    .into_iter()
                    .flat_map(i16::to_le_bytes)
                    .collect::<Vec<_>>()
            );
            assert_eq!(wav[44..], pcm);
        }
    }

    #[test]
    fn visual_cue_mode_resolves_and_cycles() {
        assert_eq!(VisualCueMode::Auto.resolve(false), VisualCueLevel::Standard);
        assert_eq!(VisualCueMode::Auto.resolve(true), VisualCueLevel::Enhanced);
        assert_eq!(
            VisualCueMode::Standard.resolve(true),
            VisualCueLevel::Standard
        );
        assert_eq!(
            VisualCueMode::Enhanced.resolve(false),
            VisualCueLevel::Enhanced
        );
        assert!(!VisualCueLevel::Standard.is_enhanced());
        assert!(VisualCueLevel::Enhanced.is_enhanced());
        assert_eq!(VisualCueMode::Auto.next(), VisualCueMode::Standard);
        assert_eq!(VisualCueMode::Standard.next(), VisualCueMode::Enhanced);
        assert_eq!(VisualCueMode::Enhanced.next(), VisualCueMode::Auto);
        assert_eq!(VisualCueMode::Auto.prev(), VisualCueMode::Enhanced);
    }

    #[test]
    fn synthesized_cues_produce_valid_click_free_wavs() {
        for cue in SoundCue::ALL {
            let wav = synthesize_cue_wav(cue);
            assert!(wav.len() > 44, "wav too short for {cue:?}");
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(&wav[12..16], b"fmt ");
            assert_eq!(&wav[36..40], b"data");

            let riff_size = u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize;
            let data_size = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
            assert_eq!(riff_size + 8, wav.len());
            assert_eq!(data_size + 44, wav.len());
            assert_eq!(u16::from_le_bytes(wav[20..22].try_into().unwrap()), 1);
            assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), CHANNELS);
            assert_eq!(
                u32::from_le_bytes(wav[24..28].try_into().unwrap()),
                SAMPLE_RATE
            );

            let samples: Vec<i16> = wav[44..]
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                .collect();
            let lead_samples = (0.015 * SAMPLE_RATE as f64) as usize * CHANNELS as usize;
            let tail_samples = (0.025 * SAMPLE_RATE as f64) as usize * CHANNELS as usize;
            assert!(
                samples[..lead_samples].iter().all(|&s| s == 0),
                "expected leading silence for {cue:?}"
            );
            assert!(
                samples[samples.len() - tail_samples..]
                    .iter()
                    .all(|&s| s == 0),
                "expected trailing silence for {cue:?}"
            );

            let peak = samples.iter().map(|&s| s.unsigned_abs()).max().unwrap();
            assert!(
                peak > 8_000 && peak < 20_000,
                "unexpected peak {peak} for {cue:?}"
            );
        }
    }

    #[test]
    fn bedtime_cues_are_gentler_and_longer_than_daytime_cues() {
        let peak_of = |cue| {
            let wav = synthesize_cue_wav(cue);
            wav[44..]
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs())
                .max()
                .unwrap()
        };
        assert!(peak_of(SoundCue::BedtimeWindDown) < peak_of(SoundCue::OptimalRest));
        assert!(peak_of(SoundCue::BedtimeLastCall) < peak_of(SoundCue::OptimalRest));
        assert!(peak_of(SoundCue::BedtimeCurtain) < peak_of(SoundCue::OptimalRest));
        assert!(
            synthesize_cue_wav(SoundCue::BedtimeCurtain).len()
                > synthesize_cue_wav(SoundCue::GoldenEnter).len()
        );
    }
}
