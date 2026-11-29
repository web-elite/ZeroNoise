mod audio_engine;

use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    Arc,
};

use audio_engine::AudioWorker;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use ringbuf::traits::Producer;

struct ZeroNoiseApp {
    inputs: Vec<String>,
    outputs: Vec<String>,
    input_index: usize,
    output_index: usize,
    meter: Arc<AtomicU32>,
    denoise: Arc<AtomicBool>,
    gain_db: f32,
    gain: Arc<AtomicU32>,
    input_stream: Option<cpal::Stream>,
    output_stream: Option<cpal::Stream>,
    worker: Option<AudioWorker>,
    overruns: Arc<AtomicU64>,
    underruns: Arc<AtomicU64>,
    stream_error: Arc<AtomicBool>,
    status: String,
    diagnostics: String,
}

impl ZeroNoiseApp {
    fn new() -> Self {
        let mut app = Self {
            inputs: Vec::new(), outputs: Vec::new(), input_index: 0, output_index: 0,
            meter: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
            denoise: Arc::new(AtomicBool::new(true)),
            gain_db: 0.0, gain: Arc::new(AtomicU32::new(1.0_f32.to_bits())),
            input_stream: None, output_stream: None, worker: None,
            overruns: Arc::new(AtomicU64::new(0)),
            underruns: Arc::new(AtomicU64::new(0)),
            stream_error: Arc::new(AtomicBool::new(false)),
            status: "آماده — میکروفون و هدفون را انتخاب کن.".into(),
            diagnostics: "Audio engine stopped.".into(),
        };
        app.refresh_lists();
        app
    }

    fn refresh_lists(&mut self) {
        let host = cpal::default_host();
        self.inputs = host.input_devices().map(|ds| ds.filter_map(|d| d.name().ok()).collect()).unwrap_or_default();
        self.outputs = host.output_devices().map(|ds| ds.filter_map(|d| d.name().ok()).collect()).unwrap_or_default();
        self.input_index = self.input_index.min(self.inputs.len().saturating_sub(1));
        self.output_index = self.output_index.min(self.outputs.len().saturating_sub(1));
    }

    fn stop_audio(&mut self) {
        self.input_stream = None;
        self.output_stream = None;
        if let Some(mut worker) = self.worker.take() { worker.stop(); }
        self.meter.store(0.0_f32.to_bits(), Ordering::Relaxed);
        self.diagnostics = "Audio engine stopped.".into();
    }

    fn start_audio(&mut self) {
        self.stop_audio();
        self.overruns.store(0, Ordering::Relaxed);
        self.underruns.store(0, Ordering::Relaxed);
        self.stream_error.store(false, Ordering::Relaxed);

        let host = cpal::default_host();
        let inputs = match host.input_devices() {
            Ok(v) => v.collect::<Vec<_>>(),
            Err(e) => { self.status = format!("خطا در دریافت میکروفون‌ها: {e}"); return; }
        };
        let outputs = match host.output_devices() {
            Ok(v) => v.collect::<Vec<_>>(),
            Err(e) => { self.status = format!("خطا در دریافت خروجی‌ها: {e}"); return; }
        };
        let Some(input_device) = inputs.get(self.input_index) else {
            self.status = "میکروفون انتخاب‌شده پیدا نشد؛ Refresh devices را بزن.".into(); return;
        };
        let Some(output_device) = outputs.get(self.output_index) else {
            self.status = "خروجی انتخاب‌شده پیدا نشد؛ Refresh devices را بزن.".into(); return;
        };
        let input_supported = match input_device.default_input_config() {
            Ok(v) => v, Err(e) => { self.status = format!("تنظیمات میکروفون: {e}"); return; }
        };
        let output_supported = match output_device.default_output_config() {
            Ok(v) => v, Err(e) => { self.status = format!("تنظیمات خروجی: {e}"); return; }
        };

        let input_rate = input_supported.sample_rate().0;
        let output_rate = output_supported.sample_rate().0;
        let input_channels = usize::from(input_supported.channels());
        let output_channels = usize::from(output_supported.channels());
        let input_format = input_supported.sample_format();
        let output_format = output_supported.sample_format();
        let input_config: cpal::StreamConfig = input_supported.into();
        let output_config: cpal::StreamConfig = output_supported.into();

        let (mut worker, mut input_tx, mut output_rx) = AudioWorker::start(
            input_rate, output_rate, Arc::clone(&self.denoise),
            Arc::clone(&self.gain), Arc::clone(&self.overruns),
        );

        let underruns = Arc::clone(&self.underruns);
        let output_error_flag = Arc::clone(&self.stream_error);
        let output_error = move |e| {
            output_error_flag.store(true, Ordering::Relaxed);
            eprintln!("ZeroNoise output stream error: {e}");
        };
        let output_result = match output_format {
            cpal::SampleFormat::F32 => output_device.build_output_stream(&output_config,
                move |data: &mut [f32], _| {
                    for frame in data.chunks_mut(output_channels) {
                        let value = output_rx.try_pop().unwrap_or_else(|| {
                            underruns.fetch_add(1, Ordering::Relaxed); 0.0
                        }).clamp(-1.0, 1.0);
                        for channel in frame { *channel = value; }
                    }
                }, output_error, None),
            cpal::SampleFormat::I16 => output_device.build_output_stream(&output_config,
                move |data: &mut [i16], _| {
                    for frame in data.chunks_mut(output_channels) {
                        let value = output_rx.try_pop().unwrap_or_else(|| {
                            underruns.fetch_add(1, Ordering::Relaxed); 0.0
                        }).clamp(-1.0, 1.0);
                        let value = (value * i16::MAX as f32) as i16;
                        for channel in frame { *channel = value; }
                    }
                }, output_error, None),
            cpal::SampleFormat::U16 => output_device.build_output_stream(&output_config,
                move |data: &mut [u16], _| {
                    for frame in data.chunks_mut(output_channels) {
                        let value = output_rx.try_pop().unwrap_or_else(|| {
                            underruns.fetch_add(1, Ordering::Relaxed); 0.0
                        }).clamp(-1.0, 1.0);
                        let value = (value * 32767.0 + 32768.0) as u16;
                        for channel in frame { *channel = value; }
                    }
                }, output_error, None),
            other => { worker.stop(); self.status = format!("فرمت خروجی پشتیبانی نمی‌شود: {other:?}"); return; }
        };
        let output_stream = match output_result {
            Ok(v) => v, Err(e) => { worker.stop(); self.status = format!("ساخت استریم خروجی: {e}"); return; }
        };

        let meter = Arc::clone(&self.meter);
        let input_error_flag = Arc::clone(&self.stream_error);
        let input_error = move |e| {
            input_error_flag.store(true, Ordering::Relaxed);
            eprintln!("ZeroNoise input stream error: {e}");
        };
        let input_result = match input_format {
            cpal::SampleFormat::F32 => input_device.build_input_stream(&input_config,
                move |data: &[f32], _| {
                    let mut sum = 0.0_f64; let mut count = 0_u64;
                    for frame in data.chunks(input_channels) {
                        if frame.is_empty() { continue; }
                        let value = frame.iter().map(|v| f64::from(*v)).sum::<f64>() / frame.len() as f64;
                        sum += value * value; count += 1; let _ = input_tx.try_push(value as f32);
                    }
                    if count > 0 { meter.store(((sum / count as f64).sqrt() as f32).to_bits(), Ordering::Relaxed); }
                }, input_error, None),
            cpal::SampleFormat::I16 => {
                let meter = Arc::clone(&self.meter);
                input_device.build_input_stream(&input_config,
                move |data: &[i16], _| {
                    let mut sum = 0.0_f64; let mut count = 0_u64;
                    for frame in data.chunks(input_channels) {
                        if frame.is_empty() { continue; }
                        let value = frame.iter().map(|v| f64::from(*v) / 32768.0).sum::<f64>() / frame.len() as f64;
                        sum += value * value; count += 1; let _ = input_tx.try_push(value as f32);
                    }
                    if count > 0 { meter.store(((sum / count as f64).sqrt() as f32).to_bits(), Ordering::Relaxed); }
                }, input_error, None)
            }
            cpal::SampleFormat::U16 => {
                let meter = Arc::clone(&self.meter);
                input_device.build_input_stream(&input_config,
                move |data: &[u16], _| {
                    let mut sum = 0.0_f64; let mut count = 0_u64;
                    for frame in data.chunks(input_channels) {
                        if frame.is_empty() { continue; }
                        let value = frame.iter().map(|v| (f64::from(*v) - 32768.0) / 32768.0).sum::<f64>() / frame.len() as f64;
                        sum += value * value; count += 1; let _ = input_tx.try_push(value as f32);
                    }
                    if count > 0 { meter.store(((sum / count as f64).sqrt() as f32).to_bits(), Ordering::Relaxed); }
                }, input_error, None)
            }
            other => { worker.stop(); self.status = format!("فرمت ورودی پشتیبانی نمی‌شود: {other:?}"); return; }
        };
        let input_stream = match input_result {
            Ok(v) => v, Err(e) => { worker.stop(); self.status = format!("ساخت استریم میکروفون: {e}"); return; }
        };
        if let Err(e) = output_stream.play() { worker.stop(); self.status = format!("شروع خروجی: {e}"); return; }
        if let Err(e) = input_stream.play() { worker.stop(); self.status = format!("شروع میکروفون: {e}"); return; }

        self.worker = Some(worker);
        self.input_stream = Some(input_stream);
        self.output_stream = Some(output_stream);
        self.diagnostics = format!(
            "Input: {input_rate} Hz · {input_channels} ch · {input_format:?}\nOutput: {output_rate} Hz · {output_channels} ch · {output_format:?}\nModel: RNNoise · 48 kHz mono · CPU worker · 10 ms frames"
        );
        self.status = "پردازش زنده فعال است؛ RNNoise روی CPU اجرا می‌شود.".into();
    }

    fn refresh_devices(&mut self) {
        self.stop_audio(); self.refresh_lists();
        self.status = "فهرست دستگاه‌ها به‌روزرسانی شد.".into();
    }
}

impl eframe::App for ZeroNoiseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        if self.stream_error.load(Ordering::Relaxed) {
            self.status = "خطای درایور صوتی رخ داد؛ Stop و سپس Refresh devices را اجرا کن.".into();
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("ZeroNoise");
            ui.label("Phase 1 · AI Noise Suppression Audio Engine");
            ui.separator();

            ui.heading("Input device");
            if self.inputs.is_empty() { ui.label("No input devices detected."); }
            else {
                egui::ComboBox::from_label("Microphone")
                    .selected_text(self.inputs.get(self.input_index).map(String::as_str).unwrap_or("Select device"))
                    .show_ui(ui, |ui| for (i, name) in self.inputs.iter().enumerate() {
                        ui.selectable_value(&mut self.input_index, i, name);
                    });
            }
            ui.heading("Output device");
            if self.outputs.is_empty() { ui.label("No output devices detected."); }
            else {
                egui::ComboBox::from_label("Playback / headphones")
                    .selected_text(self.outputs.get(self.output_index).map(String::as_str).unwrap_or("Select device"))
                    .show_ui(ui, |ui| for (i, name) in self.outputs.iter().enumerate() {
                        ui.selectable_value(&mut self.output_index, i, name);
                    });
            }

            ui.separator();
            let mut enabled = self.denoise.load(Ordering::Relaxed);
            if ui.checkbox(&mut enabled, "AI Noise Suppression — RNNoise").changed() {
                self.denoise.store(enabled, Ordering::Relaxed);
            }
            ui.horizontal(|ui| {
                ui.label("Output gain");
                if ui.add(egui::Slider::new(&mut self.gain_db, -24.0..=12.0).suffix(" dB")).changed() {
                    self.gain.store(10.0_f32.powf(self.gain_db / 20.0).to_bits(), Ordering::Relaxed);
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Start AI processing").clicked() { self.start_audio(); }
                if ui.button("Stop").clicked() { self.stop_audio(); self.status = "Audio processing stopped.".into(); }
                if ui.button("Refresh devices").clicked() { self.refresh_devices(); }
            });

            let level = f32::from_bits(self.meter.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            ui.add_space(10.0);
            ui.label(format!("Input level: {:.1}%", level * 100.0));
            ui.add(egui::ProgressBar::new(level).desired_width(ui.available_width()));
            ui.label(format!("Queue overruns: {} · Playback underruns: {}",
                self.overruns.load(Ordering::Relaxed), self.underruns.load(Ordering::Relaxed)));
            ui.separator();
            ui.label(&self.status);
            ui.collapsing("Audio diagnostics", |ui| {
                ui.label(&self.diagnostics);
                ui.weak("RNNoise runs on a dedicated worker at 48 kHz mono. Device-rate conversion uses a lightweight zero-order-hold converter. Audio callbacks do not run neural inference.");
            });
            ui.separator();
            ui.weak("Use headphones and begin with low volume. This phase provides processed playback to the selected output; Virtual Microphone and Soundboard arrive in later phases.");
        });
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([720.0, 700.0]).with_min_inner_size([560.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native("ZeroNoise", options, Box::new(|_| Ok(Box::new(ZeroNoiseApp::new()))))
}
