//! Engine worker: owns the microphone DSP chain, RNNoise, the soundboard
//! mixer and the two output buses (virtual microphone + local monitor).
//!
//! Signal order (ADR 0002): mic → input gain / low-cut / echo cancel →
//! RNNoise → EQ → gate → compressor → soundboard mix → per-bus limiter.
//! Soundboard audio is injected *after* denoising so music/effects are
//! never classified as background noise.
//!
//! Device callbacks only push/pop bounded ring buffers; all processing,
//! decoding and file I/O happens on this worker or import threads.

use std::{
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::Receiver,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use nnnoiseless::DenoiseState;
use ringbuf::{
    HeapRb,
    traits::{Consumer, Producer, Split},
};
use zn_audio::{Limiter, MicChain, measure};
use zn_core::{ENGINE_SAMPLE_RATE, MicSettings, db_to_linear};
use zn_soundboard::{SoundCommand, VoiceMixer};

const RATE: u64 = ENGINE_SAMPLE_RATE as u64;
const FRAME: usize = DenoiseState::FRAME_SIZE; // 480 samples = 10 ms

/// State shared between UI and the engine worker.
pub struct EngineShared {
    pub settings: RwLock<MicSettings>,
    pub input_peak: AtomicU32,
    pub virtual_peak: AtomicU32,
    pub monitor_peak: AtomicU32,
    pub gain_reduction_db: AtomicU32,
    pub playing: Mutex<Vec<u64>>,
}

impl EngineShared {
    pub fn new(settings: MicSettings) -> Self {
        Self {
            settings: RwLock::new(settings),
            input_peak: AtomicU32::new(0),
            virtual_peak: AtomicU32::new(0),
            monitor_peak: AtomicU32::new(0),
            gain_reduction_db: AtomicU32::new(0),
            playing: Mutex::new(Vec::new()),
        }
    }

    pub fn settings(&self) -> MicSettings {
        self.settings.read().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn set_settings(&self, settings: MicSettings) {
        if let Ok(mut guard) = self.settings.write() {
            *guard = settings;
        }
    }

    fn store_peak(slot: &AtomicU32, peak: f32) {
        slot.store(peak.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
    }
}

pub struct AudioWorker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// Zero-order-hold rate conversion state (preview-grade, as before; a
/// high-fidelity resampler is tracked in docs/ARCHITECTURE.md).
#[derive(Default)]
struct RatePhase {
    phase: u64,
}

impl RatePhase {
    /// How many output samples one input sample produces.
    fn outputs_for(&mut self, from_rate: u64, to_rate: u64) -> usize {
        self.phase += to_rate;
        let mut count = 0;
        while self.phase >= from_rate {
            self.phase -= from_rate;
            count += 1;
        }
        count
    }
}

pub struct EngineChannels {
    pub input_tx: Option<ringbuf::HeapProd<f32>>,
    pub virtual_rx: Option<ringbuf::HeapCons<f32>>,
    pub monitor_rx: Option<ringbuf::HeapCons<f32>>,
}

impl AudioWorker {
    /// `input_rate` / `virtual_rate` / `monitor_rate` are `None` when that
    /// device is not selected (e.g. soundboard-only or no virtual cable).
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        input_rate: Option<u32>,
        virtual_rate: Option<u32>,
        monitor_rate: Option<u32>,
        shared: Arc<EngineShared>,
        commands: Receiver<SoundCommand>,
        overruns: Arc<AtomicU64>,
    ) -> (Self, EngineChannels) {
        let (input_tx, mut input_rx) = HeapRb::<f32>::new(16_384).split();
        let (mut virtual_tx, virtual_rx) = HeapRb::<f32>::new(16_384).split();
        let (mut monitor_tx, monitor_rx) = HeapRb::<f32>::new(16_384).split();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);

        let thread = thread::Builder::new()
            .name("zeronoise-audio-engine".into())
            .spawn(move || {
                let mut denoiser = DenoiseState::new();
                let mut chain = MicChain::new(ENGINE_SAMPLE_RATE);
                let mut mixer = VoiceMixer::default();
                let mut virtual_limiter = Limiter::default();
                let mut monitor_limiter = Limiter::default();
                let mut in_phase = RatePhase::default();
                let mut virtual_phase = RatePhase::default();
                let mut monitor_phase = RatePhase::default();
                let mut frame = [0.0_f32; FRAME];
                let mut frame_pos = 0_usize;
                let mut discard_first = true;
                let mut echo_reference = vec![0.0_f32; FRAME];

                while !thread_stop.load(Ordering::Acquire) {
                    // Fill one 10 ms frame: from the mic when present,
                    // otherwise silence paced in real time (soundboard-only).
                    if let Some(rate) = input_rate {
                        while frame_pos < FRAME {
                            let Some(sample) = input_rx.try_pop() else {
                                thread::sleep(Duration::from_micros(200));
                                if thread_stop.load(Ordering::Acquire) {
                                    return;
                                }
                                continue;
                            };
                            let outputs = in_phase.outputs_for(u64::from(rate), RATE);
                            for _ in 0..outputs {
                                if frame_pos < FRAME {
                                    frame[frame_pos] = sample.clamp(-1.0, 1.0);
                                    frame_pos += 1;
                                }
                            }
                        }
                    } else {
                        frame = [0.0; FRAME];
                        thread::sleep(Duration::from_millis(10));
                    }
                    frame_pos = 0;

                    while let Ok(command) = commands.try_recv() {
                        mixer.apply(command);
                    }
                    let settings = shared.settings();

                    EngineShared::store_peak(&shared.input_peak, measure(&frame).peak);

                    // --- Microphone chain (before soundboard mix) ---
                    chain.process_pre(&mut frame, &settings, Some(&echo_reference));
                    if settings.denoise_enabled && input_rate.is_some() {
                        let mut scaled = [0.0_f32; FRAME];
                        let mut denoised = [0.0_f32; FRAME];
                        for (dst, src) in scaled.iter_mut().zip(frame.iter()) {
                            *dst = src * 32_768.0;
                        }
                        denoiser.process_frame(&mut denoised, &scaled);
                        if discard_first {
                            discard_first = false;
                            denoised = scaled;
                        }
                        let wet = settings.denoise_strength.clamp(0.0, 1.0);
                        for (dst, wet_sample) in frame.iter_mut().zip(denoised.iter()) {
                            *dst = *dst * (1.0 - wet) + (wet_sample / 32_768.0) * wet;
                        }
                    } else {
                        discard_first = true;
                    }
                    chain.process_post(&mut frame, &settings);
                    shared
                        .gain_reduction_db
                        .store(chain.gain_reduction_db().to_bits(), Ordering::Relaxed);

                    // --- Buses: mic routing, then soundboard after denoise ---
                    let mut virtual_bus = [0.0_f32; FRAME];
                    let mut monitor_bus = [0.0_f32; FRAME];
                    if settings.mic_routing.virtual_mic {
                        virtual_bus.copy_from_slice(&frame);
                    }
                    if settings.mic_routing.monitor && settings.monitor_enabled {
                        monitor_bus.copy_from_slice(&frame);
                    }
                    mixer.mix_into(
                        &mut virtual_bus,
                        &mut monitor_bus,
                        settings.soundboard_volume_db,
                    );
                    if !settings.monitor_enabled {
                        // Sounds routed to monitor are silenced too.
                        monitor_bus = [0.0; FRAME];
                    }

                    let virtual_gain = db_to_linear(settings.virtual_volume_db);
                    let monitor_gain = db_to_linear(settings.monitor_volume_db);
                    for sample in &mut virtual_bus {
                        *sample *= virtual_gain;
                    }
                    for sample in &mut monitor_bus {
                        *sample *= monitor_gain;
                    }
                    virtual_limiter.process(
                        &mut virtual_bus,
                        settings.limiter_ceiling_db,
                        RATE as f32,
                    );
                    monitor_limiter.process(
                        &mut monitor_bus,
                        settings.limiter_ceiling_db,
                        RATE as f32,
                    );

                    EngineShared::store_peak(&shared.virtual_peak, measure(&virtual_bus).peak);
                    EngineShared::store_peak(&shared.monitor_peak, measure(&monitor_bus).peak);
                    echo_reference.copy_from_slice(&monitor_bus);

                    if let Ok(mut playing) = shared.playing.lock() {
                        *playing = mixer.playing_ids();
                    }

                    if let Some(rate) = virtual_rate {
                        for sample in virtual_bus {
                            for _ in 0..virtual_phase.outputs_for(RATE, u64::from(rate)) {
                                if virtual_tx.try_push(sample).is_err() {
                                    overruns.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                    if let Some(rate) = monitor_rate {
                        for sample in monitor_bus {
                            for _ in 0..monitor_phase.outputs_for(RATE, u64::from(rate)) {
                                if monitor_tx.try_push(sample).is_err() {
                                    overruns.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                }
            })
            .expect("failed to start ZeroNoise audio worker");

        (
            Self {
                stop,
                thread: Some(thread),
            },
            EngineChannels {
                input_tx: input_rate.map(|_| input_tx),
                virtual_rx: virtual_rate.map(|_| virtual_rx),
                monitor_rx: monitor_rate.map(|_| monitor_rx),
            },
        )
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for AudioWorker {
    fn drop(&mut self) {
        self.stop();
    }
}
