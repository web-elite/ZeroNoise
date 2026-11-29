//! Bounded, lock-free handoff between device callbacks and the RNNoise worker.
//! The callbacks never execute model inference or perform blocking I/O.

use std::{
    sync::{atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering}, Arc},
    thread::{self, JoinHandle},
    time::Duration,
};
use nnnoiseless::DenoiseState;
use ringbuf::{HeapRb, traits::{Consumer, Producer, Split}};

const RATE: u64 = 48_000;
const FRAME: usize = DenoiseState::FRAME_SIZE;

pub struct AudioWorker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl AudioWorker {
    pub fn start(
        input_rate: u32,
        output_rate: u32,
        denoise: Arc<AtomicBool>,
        gain: Arc<AtomicU32>,
        overruns: Arc<AtomicU64>,
    ) -> (Self, ringbuf::HeapProd<f32>, ringbuf::HeapCons<f32>) {
        let (input_tx, mut input_rx) = HeapRb::<f32>::new(8_192).split();
        let (mut output_tx, output_rx) = HeapRb::<f32>::new(16_384).split();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);

        let thread = thread::Builder::new().name("zeronoise-audio-engine".into()).spawn(move || {
            let mut state = DenoiseState::new();
            let mut input = [0.0_f32; FRAME];
            let mut output = [0.0_f32; FRAME];
            let mut frame_pos = 0;
            let mut in_phase = 0_u64;
            let mut out_phase = 0_u64;
            let mut discard_first = true;

            while !thread_stop.load(Ordering::Acquire) {
                let Some(sample) = input_rx.try_pop() else {
                    thread::sleep(Duration::from_micros(250));
                    continue;
                };

                // Streaming rate conversion to RNNoise's 48 kHz mono input.
                // This lightweight zero-order converter runs on the worker thread.
                in_phase += RATE;
                while in_phase >= u64::from(input_rate) {
                    in_phase -= u64::from(input_rate);
                    input[frame_pos] = sample.clamp(-1.0, 1.0) * 32_768.0;
                    frame_pos += 1;

                    if frame_pos == FRAME {
                        let enabled = denoise.load(Ordering::Relaxed);
                        if enabled {
                            state.process_frame(&mut output, &input);
                            if discard_first {
                                discard_first = false;
                                frame_pos = 0;
                                continue;
                            }
                        } else {
                            output.copy_from_slice(&input);
                            discard_first = true;
                        }

                        let multiplier = f32::from_bits(gain.load(Ordering::Relaxed));
                        for value in output {
                            let value = (value / 32_768.0 * multiplier).clamp(-1.0, 1.0);
                            // Convert 48 kHz worker output to the selected device rate.
                            out_phase += u64::from(output_rate);
                            while out_phase >= RATE {
                                out_phase -= RATE;
                                if output_tx.try_push(value).is_err() {
                                    overruns.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                        }
                        frame_pos = 0;
                    }
                }
            }
        }).expect("failed to start ZeroNoise audio worker");

        (Self { stop, thread: Some(thread) }, input_tx, output_rx)
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for AudioWorker {
    fn drop(&mut self) { self.stop(); }
}
