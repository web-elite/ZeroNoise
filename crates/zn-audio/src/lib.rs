//! Platform-independent DSP for ZeroNoise: biquad EQ / low-cut, noise gate,
//! compressor, limiter, level metering, linear resampling and an NLMS echo
//! canceller. Pure sample processing — no I/O, no allocation in `process`.

use zn_core::{MicSettings, db_to_linear, linear_to_db};

/// RBJ-cookbook biquad, direct form I.
#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    #[must_use]
    pub fn high_pass(sample_rate: f32, freq_hz: f32, q: f32) -> Self {
        if freq_hz <= 0.0 {
            return Self::identity();
        }
        let w = 2.0 * std::f32::consts::PI * freq_hz / sample_rate;
        let alpha = w.sin() / (2.0 * q);
        let cos = w.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 + cos) / 2.0) / a0,
            b1: (-(1.0 + cos)) / a0,
            b2: ((1.0 + cos) / 2.0) / a0,
            a1: (-2.0 * cos) / a0,
            a2: (1.0 - alpha) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    #[must_use]
    pub fn peaking(sample_rate: f32, freq_hz: f32, q: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.01 {
            return Self::identity();
        }
        let a = db_to_linear(gain_db / 2.0); // sqrt of linear gain
        let w = 2.0 * std::f32::consts::PI * freq_hz / sample_rate;
        let alpha = w.sin() / (2.0 * q);
        let cos = w.cos();
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos) / a0,
            a2: (1.0 - alpha / a) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }

    fn copy_state_from(&mut self, other: &Self) {
        self.x1 = other.x1;
        self.x2 = other.x2;
        self.y1 = other.y1;
        self.y2 = other.y2;
    }
}

/// EQ band centre frequencies (Hz) matching `EqSettings::bands_db`.
pub const EQ_FREQUENCIES: [f32; 5] = [100.0, 300.0, 1_000.0, 3_500.0, 10_000.0];

fn envelope_coeff(time_ms: f32, sample_rate: f32) -> f32 {
    let samples = (time_ms / 1_000.0 * sample_rate).max(1.0);
    (-1.0 / samples).exp()
}

/// Noise gate with attack/release smoothing and a soft knee.
#[derive(Debug, Clone)]
pub struct NoiseGate {
    gain: f32,
}

impl Default for NoiseGate {
    fn default() -> Self {
        Self { gain: 0.0 }
    }
}

impl NoiseGate {
    pub fn process(&mut self, samples: &mut [f32], settings: &MicSettings, sample_rate: f32) {
        if !settings.gate_enabled {
            self.gain = 1.0;
            return;
        }
        let attack = envelope_coeff(settings.gate_attack_ms, sample_rate);
        let release = envelope_coeff(settings.gate_release_ms, sample_rate);
        for sample in samples.iter_mut() {
            let level_db = linear_to_db(sample.abs());
            // Soft knee over 6 dB above threshold.
            let target = ((level_db - settings.gate_threshold_db) / 6.0).clamp(0.0, 1.0);
            let coeff = if target > self.gain { attack } else { release };
            self.gain = coeff * self.gain + (1.0 - coeff) * target;
            *sample *= self.gain;
        }
    }
}

/// Feed-forward compressor with peak envelope follower.
#[derive(Debug, Clone)]
pub struct Compressor {
    envelope: f32,
    gain_reduction_db: f32,
}

impl Default for Compressor {
    fn default() -> Self {
        Self {
            envelope: 0.0,
            gain_reduction_db: 0.0,
        }
    }
}

impl Compressor {
    /// Current gain reduction in dB (<= 0), for UI metering.
    #[must_use]
    pub fn gain_reduction_db(&self) -> f32 {
        self.gain_reduction_db
    }

    pub fn process(&mut self, samples: &mut [f32], settings: &MicSettings, sample_rate: f32) {
        if !settings.compressor_enabled {
            self.gain_reduction_db = 0.0;
            return;
        }
        let attack = envelope_coeff(settings.compressor_attack_ms, sample_rate);
        let release = envelope_coeff(settings.compressor_release_ms, sample_rate);
        let makeup = db_to_linear(settings.compressor_makeup_db);
        for sample in samples.iter_mut() {
            let peak = sample.abs();
            let coeff = if peak > self.envelope {
                attack
            } else {
                release
            };
            self.envelope = coeff * self.envelope + (1.0 - coeff) * peak;
            let env_db = linear_to_db(self.envelope);
            let over = env_db - settings.compressor_threshold_db;
            self.gain_reduction_db = if over > 0.0 {
                -over * (1.0 - 1.0 / settings.compressor_ratio)
            } else {
                0.0
            };
            *sample *= db_to_linear(self.gain_reduction_db) * makeup;
        }
    }
}

/// Lookahead-free limiter: fast attack envelope + hard ceiling clamp.
/// Guarantees output never exceeds the ceiling.
#[derive(Debug, Clone)]
pub struct Limiter {
    envelope: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Self { envelope: 0.0 }
    }
}

impl Limiter {
    pub fn process(&mut self, samples: &mut [f32], ceiling_db: f32, sample_rate: f32) {
        let ceiling = db_to_linear(ceiling_db);
        let release = envelope_coeff(60.0, sample_rate);
        for sample in samples.iter_mut() {
            let peak = sample.abs();
            // Instant attack, smooth release.
            self.envelope = if peak > self.envelope {
                peak
            } else {
                release * self.envelope + (1.0 - release) * peak
            };
            let gain = if self.envelope > ceiling {
                ceiling / self.envelope
            } else {
                1.0
            };
            *sample = (*sample * gain).clamp(-ceiling, ceiling);
        }
    }
}

/// NLMS adaptive echo canceller. Feed the far-end (monitor) reference that
/// is leaking into the microphone; the near-end signal is cleaned in place.
/// Experimental: real rooms need delay alignment, so this is off by default.
#[derive(Debug, Clone)]
pub struct EchoCanceller {
    taps: Vec<f32>,
    reference: Vec<f32>,
    pos: usize,
}

impl EchoCanceller {
    #[must_use]
    pub fn new(tap_count: usize) -> Self {
        Self {
            taps: vec![0.0; tap_count],
            reference: vec![0.0; tap_count],
            pos: 0,
        }
    }

    pub fn reset(&mut self) {
        self.taps.iter_mut().for_each(|t| *t = 0.0);
        self.reference.iter_mut().for_each(|r| *r = 0.0);
    }

    /// `mic` and `reference` must have the same length.
    pub fn process(&mut self, mic: &mut [f32], reference: &[f32]) {
        let n = self.taps.len();
        if n == 0 {
            return;
        }
        for (i, sample) in mic.iter_mut().enumerate() {
            self.reference[self.pos] = reference.get(i).copied().unwrap_or(0.0);
            let mut estimate = 0.0_f32;
            let mut energy = 1e-6_f32;
            for k in 0..n {
                let r = self.reference[(self.pos + n - k) % n];
                estimate += self.taps[k] * r;
                energy += r * r;
            }
            let error = *sample - estimate;
            let step = 0.5 / energy;
            for k in 0..n {
                let r = self.reference[(self.pos + n - k) % n];
                self.taps[k] += step * error * r;
            }
            *sample = error;
            self.pos = (self.pos + 1) % n;
        }
    }
}

/// Full microphone DSP chain split around the external denoiser:
/// `process_pre` (input gain + low-cut + echo cancel) → RNNoise (app) →
/// `process_post` (EQ → gate → compressor). The master limiter is applied
/// by the engine after the soundboard mix.
#[derive(Debug, Clone)]
pub struct MicChain {
    sample_rate: f32,
    low_cut: Biquad,
    low_cut_hz: f32,
    eq: [Biquad; 5],
    eq_bands: [f32; 5],
    eq_enabled: bool,
    gate: NoiseGate,
    compressor: Compressor,
    pub echo: EchoCanceller,
}

impl MicChain {
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate as f32,
            low_cut: Biquad::identity(),
            low_cut_hz: -1.0,
            eq: [Biquad::identity(); 5],
            eq_bands: [f32::NAN; 5],
            eq_enabled: false,
            gate: NoiseGate::default(),
            compressor: Compressor::default(),
            echo: EchoCanceller::new(512), // ~10.7 ms tail at 48 kHz
        }
    }

    #[must_use]
    pub fn gain_reduction_db(&self) -> f32 {
        self.compressor.gain_reduction_db()
    }

    pub fn process_pre(
        &mut self,
        samples: &mut [f32],
        settings: &MicSettings,
        echo_reference: Option<&[f32]>,
    ) {
        let gain = db_to_linear(settings.input_gain_db);
        if (settings.low_cut_hz - self.low_cut_hz).abs() > 0.5 {
            let mut filter = Biquad::high_pass(self.sample_rate, settings.low_cut_hz, 0.707);
            filter.copy_state_from(&self.low_cut);
            self.low_cut = filter;
            self.low_cut_hz = settings.low_cut_hz;
        }
        for sample in samples.iter_mut() {
            *sample = self.low_cut.process(*sample * gain);
        }
        if settings.echo_cancel_enabled {
            if let Some(reference) = echo_reference {
                self.echo.process(samples, reference);
            }
        }
    }

    pub fn process_post(&mut self, samples: &mut [f32], settings: &MicSettings) {
        if settings.eq.enabled != self.eq_enabled || settings.eq.bands_db != self.eq_bands {
            for (i, band) in self.eq.iter_mut().enumerate() {
                let gain = if settings.eq.enabled {
                    settings.eq.bands_db[i]
                } else {
                    0.0
                };
                let mut filter = Biquad::peaking(self.sample_rate, EQ_FREQUENCIES[i], 1.0, gain);
                filter.copy_state_from(band);
                *band = filter;
            }
            self.eq_bands = settings.eq.bands_db;
            self.eq_enabled = settings.eq.enabled;
        }
        for sample in samples.iter_mut() {
            let mut value = *sample;
            for band in &mut self.eq {
                value = band.process(value);
            }
            *sample = value;
        }
        self.gate.process(samples, settings, self.sample_rate);
        self.compressor.process(samples, settings, self.sample_rate);
    }
}

/// Peak and RMS level of a block, for meters.
#[derive(Debug, Clone, Copy, Default)]
pub struct Levels {
    pub peak: f32,
    pub rms: f32,
}

#[must_use]
pub fn measure(samples: &[f32]) -> Levels {
    if samples.is_empty() {
        return Levels::default();
    }
    let mut peak = 0.0_f32;
    let mut sum = 0.0_f64;
    for s in samples {
        peak = peak.max(s.abs());
        sum += f64::from(*s) * f64::from(*s);
    }
    Levels {
        peak,
        rms: (sum / samples.len() as f64).sqrt() as f32,
    }
}

/// Linear-interpolation resampler (mono). Used for soundboard files decoded
/// off the audio thread; quality is ample for effects/music one-shots.
#[must_use]
pub fn resample_mono(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == 0 || to_rate == 0 {
        return Vec::new();
    }
    if from_rate == to_rate {
        return input.to_vec();
    }
    let out_len = (input.len() as u64 * u64::from(to_rate) / u64::from(from_rate)) as usize;
    let step = f64::from(from_rate) / f64::from(to_rate);
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * step;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = input[idx.min(input.len() - 1)];
        let b = input[(idx + 1).min(input.len() - 1)];
        out.push(a + (b - a) * frac);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: f32, n: usize, amp: f32) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / rate).sin())
            .collect()
    }

    #[test]
    fn high_pass_attenuates_low_frequency() {
        let mut hp = Biquad::high_pass(48_000.0, 200.0, 0.707);
        let input = sine(30.0, 48_000.0, 48_000, 1.0);
        let out: Vec<f32> = input.iter().map(|s| hp.process(*s)).collect();
        assert!(measure(&out[24_000..]).rms < 0.1, "30 Hz should be cut");
        let mut hp2 = Biquad::high_pass(48_000.0, 200.0, 0.707);
        let input2 = sine(2_000.0, 48_000.0, 48_000, 1.0);
        let out2: Vec<f32> = input2.iter().map(|s| hp2.process(*s)).collect();
        assert!(measure(&out2[24_000..]).rms > 0.6, "2 kHz should pass");
    }

    #[test]
    fn peaking_boosts_centre_frequency() {
        let mut eq = Biquad::peaking(48_000.0, 1_000.0, 1.0, 12.0);
        let input = sine(1_000.0, 48_000.0, 48_000, 0.25);
        let out: Vec<f32> = input.iter().map(|s| eq.process(*s)).collect();
        assert!(measure(&out[24_000..]).peak > 0.8);
    }

    #[test]
    fn gate_silences_quiet_and_passes_loud() {
        let settings = MicSettings {
            gate_threshold_db: -40.0,
            gate_attack_ms: 0.1,
            ..MicSettings::default()
        };
        let mut gate = NoiseGate::default();
        let mut quiet = vec![0.001_f32; 4_800]; // -60 dB
        gate.process(&mut quiet, &settings, 48_000.0);
        assert!(measure(&quiet).peak < 0.0005);
        let mut loud = sine(440.0, 48_000.0, 48_000, 0.5);
        gate.process(&mut loud, &settings, 48_000.0);
        assert!(measure(&loud[24_000..]).rms > 0.3);
    }

    #[test]
    fn compressor_reduces_loud_signal() {
        let settings = MicSettings {
            compressor_threshold_db: -20.0,
            compressor_ratio: 4.0,
            compressor_makeup_db: 0.0,
            ..MicSettings::default()
        };
        let mut comp = Compressor::default();
        let mut input = sine(440.0, 48_000.0, 48_000, 0.9);
        comp.process(&mut input, &settings, 48_000.0);
        let peak = measure(&input[24_000..]).peak;
        assert!(peak < 0.55 && peak > 0.15, "peak was {peak}");
        assert!(comp.gain_reduction_db() < -5.0);
    }

    #[test]
    fn limiter_never_exceeds_ceiling() {
        let mut limiter = Limiter::default();
        let mut input = sine(440.0, 48_000.0, 48_000, 2.0);
        limiter.process(&mut input, -1.0, 48_000.0);
        assert!(measure(&input).peak <= db_to_linear(-1.0) + 1e-6);
    }

    #[test]
    fn echo_canceller_removes_delayed_reference() {
        // Mic = clean tone + reference delayed by 40 samples at 0.6 gain.
        let reference = sine(300.0, 48_000.0, 96_000, 0.5);
        let clean = sine(1_200.0, 48_000.0, 96_000, 0.3);
        let mut mic: Vec<f32> = clean
            .iter()
            .enumerate()
            .map(|(i, c)| {
                c + if i >= 40 {
                    0.6 * reference[i - 40]
                } else {
                    0.0
                }
            })
            .collect();
        let before = measure(&mic[48_000..]).rms;
        let mut aec = EchoCanceller::new(512);
        aec.process(&mut mic, &reference);
        let after = measure(&mic[48_000..]).rms;
        assert!(after < before * 0.75, "before {before} after {after}");
    }

    #[test]
    fn resample_changes_length_and_keeps_dc() {
        let out = resample_mono(&vec![0.5; 44_100], 44_100, 48_000);
        assert_eq!(out.len(), 48_000);
        assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-6));
    }

    #[test]
    fn mic_chain_end_to_end_stays_bounded() {
        let settings = MicSettings::default();
        let mut chain = MicChain::new(48_000);
        let mut block = sine(440.0, 48_000.0, 4_800, 0.8);
        chain.process_pre(&mut block, &settings, None);
        chain.process_post(&mut block, &settings);
        assert!(block.iter().all(|s| s.is_finite() && s.abs() < 2.0));
    }
}
