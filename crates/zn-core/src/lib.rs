//! Shared domain types and application-level contracts for ZeroNoise.

use serde::{Deserialize, Serialize};

/// Stable application identity used by diagnostics and persisted settings.
pub const APP_ID: &str = "com.webelite.zeronoise";

/// Canonical engine sample rate. The RNNoise model and the soundboard mixer
/// both run at 48 kHz mono; device rates are converted at the edges.
pub const ENGINE_SAMPLE_RATE: u32 = 48_000;

/// Where a bus (microphone or a single sound) is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Routing {
    /// Send to the virtual microphone output (Discord / OBS / games).
    pub virtual_mic: bool,
    /// Play locally through the monitor output (headphones / speakers).
    pub monitor: bool,
}

impl Default for Routing {
    fn default() -> Self {
        Self {
            virtual_mic: true,
            monitor: true,
        }
    }
}

impl Routing {
    #[must_use]
    pub const fn both() -> Self {
        Self {
            virtual_mic: true,
            monitor: true,
        }
    }
    #[must_use]
    pub const fn virtual_only() -> Self {
        Self {
            virtual_mic: true,
            monitor: false,
        }
    }
    #[must_use]
    pub const fn monitor_only() -> Self {
        Self {
            virtual_mic: false,
            monitor: true,
        }
    }
}

/// Five-band peaking EQ gains in dB: 100 Hz, 300 Hz, 1 kHz, 3.5 kHz, 10 kHz.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqSettings {
    pub enabled: bool,
    pub bands_db: [f32; 5],
}

impl Default for EqSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            bands_db: [0.0; 5],
        }
    }
}

/// Complete microphone processing settings. Every field here is wired to a
/// real DSP stage in `zn-audio` / the engine worker; nothing is decorative.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MicSettings {
    pub input_gain_db: f32,
    pub denoise_enabled: bool,
    /// Wet/dry blend of the denoiser, 0.0 (dry) ..= 1.0 (full RNNoise).
    pub denoise_strength: f32,
    /// Experimental NLMS echo cancellation using the monitor bus as reference.
    pub echo_cancel_enabled: bool,
    /// High-pass (low-cut) frequency in Hz; 0 disables.
    pub low_cut_hz: f32,
    pub eq: EqSettings,
    pub gate_enabled: bool,
    pub gate_threshold_db: f32,
    pub gate_attack_ms: f32,
    pub gate_release_ms: f32,
    pub compressor_enabled: bool,
    pub compressor_threshold_db: f32,
    pub compressor_ratio: f32,
    pub compressor_attack_ms: f32,
    pub compressor_release_ms: f32,
    pub compressor_makeup_db: f32,
    /// Master limiter ceiling in dBFS (<= 0).
    pub limiter_ceiling_db: f32,
    pub mic_routing: Routing,
    pub monitor_enabled: bool,
    pub monitor_volume_db: f32,
    pub virtual_volume_db: f32,
    /// Soundboard master level, applied after per-sound volume.
    pub soundboard_volume_db: f32,
}

impl Default for MicSettings {
    fn default() -> Self {
        Self {
            input_gain_db: 0.0,
            denoise_enabled: true,
            denoise_strength: 1.0,
            echo_cancel_enabled: false,
            low_cut_hz: 80.0,
            eq: EqSettings::default(),
            gate_enabled: true,
            gate_threshold_db: -45.0,
            gate_attack_ms: 2.0,
            gate_release_ms: 180.0,
            compressor_enabled: true,
            compressor_threshold_db: -18.0,
            compressor_ratio: 3.0,
            compressor_attack_ms: 5.0,
            compressor_release_ms: 120.0,
            compressor_makeup_db: 3.0,
            limiter_ceiling_db: -1.0,
            mic_routing: Routing::both(),
            monitor_enabled: true,
            monitor_volume_db: -6.0,
            virtual_volume_db: 0.0,
            soundboard_volume_db: 0.0,
        }
    }
}

impl MicSettings {
    /// Clamp every field into its supported range (used after loading disk
    /// state so a hand-edited file can never produce insane DSP values).
    pub fn sanitized(mut self) -> Self {
        self.input_gain_db = self.input_gain_db.clamp(-24.0, 24.0);
        self.denoise_strength = self.denoise_strength.clamp(0.0, 1.0);
        self.low_cut_hz = self.low_cut_hz.clamp(0.0, 400.0);
        for band in &mut self.eq.bands_db {
            *band = band.clamp(-12.0, 12.0);
        }
        self.gate_threshold_db = self.gate_threshold_db.clamp(-80.0, -10.0);
        self.gate_attack_ms = self.gate_attack_ms.clamp(0.1, 100.0);
        self.gate_release_ms = self.gate_release_ms.clamp(10.0, 1_000.0);
        self.compressor_threshold_db = self.compressor_threshold_db.clamp(-48.0, 0.0);
        self.compressor_ratio = self.compressor_ratio.clamp(1.0, 20.0);
        self.compressor_attack_ms = self.compressor_attack_ms.clamp(0.1, 100.0);
        self.compressor_release_ms = self.compressor_release_ms.clamp(10.0, 1_000.0);
        self.compressor_makeup_db = self.compressor_makeup_db.clamp(0.0, 24.0);
        self.limiter_ceiling_db = self.limiter_ceiling_db.clamp(-12.0, 0.0);
        self.monitor_volume_db = self.monitor_volume_db.clamp(-48.0, 6.0);
        self.virtual_volume_db = self.virtual_volume_db.clamp(-48.0, 6.0);
        self.soundboard_volume_db = self.soundboard_volume_db.clamp(-48.0, 12.0);
        self
    }
}

/// Named microphone presets. Applying one replaces the processing fields but
/// keeps routing / bus-volume choices (user setup, not voice character).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MicPreset {
    Gaming,
    Streaming,
    Meeting,
    SoftAsmr,
    Raw,
}

impl MicPreset {
    pub const ALL: [Self; 5] = [
        Self::Gaming,
        Self::Streaming,
        Self::Meeting,
        Self::SoftAsmr,
        Self::Raw,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Gaming => "Gaming",
            Self::Streaming => "Streaming",
            Self::Meeting => "Meeting",
            Self::SoftAsmr => "Soft / ASMR",
            Self::Raw => "Raw (no processing)",
        }
    }

    #[must_use]
    pub fn apply(self, base: &MicSettings) -> MicSettings {
        let mut s = MicSettings {
            mic_routing: base.mic_routing,
            monitor_enabled: base.monitor_enabled,
            monitor_volume_db: base.monitor_volume_db,
            virtual_volume_db: base.virtual_volume_db,
            soundboard_volume_db: base.soundboard_volume_db,
            ..MicSettings::default()
        };
        match self {
            Self::Gaming => {
                s.low_cut_hz = 90.0;
                s.eq.bands_db = [-2.0, -1.0, 1.0, 3.0, 2.0];
                s.gate_threshold_db = -42.0;
                s.compressor_threshold_db = -20.0;
                s.compressor_ratio = 4.0;
                s.compressor_makeup_db = 5.0;
            }
            Self::Streaming => {
                s.denoise_strength = 0.85;
                s.low_cut_hz = 75.0;
                s.eq.bands_db = [1.0, 0.0, 0.0, 2.0, 3.0];
                s.gate_threshold_db = -48.0;
                s.compressor_threshold_db = -16.0;
                s.compressor_makeup_db = 4.0;
            }
            Self::Meeting => {
                s.echo_cancel_enabled = true;
                s.low_cut_hz = 100.0;
                s.eq.bands_db = [-3.0, -1.0, 2.0, 2.0, 0.0];
                s.gate_threshold_db = -40.0;
                s.gate_release_ms = 120.0;
                s.compressor_threshold_db = -22.0;
                s.compressor_ratio = 4.0;
                s.compressor_makeup_db = 6.0;
            }
            Self::SoftAsmr => {
                s.denoise_strength = 0.45;
                s.low_cut_hz = 40.0;
                s.eq.bands_db = [3.0, 1.0, -1.0, 1.0, 4.0];
                s.gate_enabled = false;
                s.compressor_threshold_db = -24.0;
                s.compressor_ratio = 2.0;
                s.compressor_attack_ms = 15.0;
                s.compressor_makeup_db = 2.0;
            }
            Self::Raw => {
                s.denoise_enabled = false;
                s.low_cut_hz = 0.0;
                s.eq.enabled = false;
                s.gate_enabled = false;
                s.compressor_enabled = false;
                s.limiter_ceiling_db = -0.3;
            }
        }
        s.sanitized()
    }
}

/// Convert decibels to a linear amplitude multiplier.
#[must_use]
pub fn db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// Convert a linear amplitude (peak, 0..) to dBFS.
#[must_use]
pub fn linear_to_db(linear: f32) -> f32 {
    if linear <= 1e-9 {
        -90.0
    } else {
        20.0 * linear.log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_keep_routing_and_clamp() {
        let base = MicSettings {
            monitor_volume_db: -20.0,
            ..MicSettings::default()
        };
        let gaming = MicPreset::Gaming.apply(&base);
        assert_eq!(gaming.monitor_volume_db, -20.0);
        assert!(gaming.denoise_enabled);
        let raw = MicPreset::Raw.apply(&base);
        assert!(!raw.denoise_enabled && !raw.gate_enabled && !raw.compressor_enabled);
    }

    #[test]
    fn sanitized_clamps_extremes() {
        let s = MicSettings {
            input_gain_db: 999.0,
            denoise_strength: 5.0,
            ..MicSettings::default()
        }
        .sanitized();
        assert_eq!(s.input_gain_db, 24.0);
        assert_eq!(s.denoise_strength, 1.0);
    }

    #[test]
    fn db_round_trip() {
        assert!((linear_to_db(db_to_linear(-6.0)) + 6.0).abs() < 0.01);
        assert_eq!(linear_to_db(0.0), -90.0);
    }
}
