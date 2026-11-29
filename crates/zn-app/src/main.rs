use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use ringbuf::{
    HeapRb,
    traits::{Consumer, Producer, Split},
};

const AUDIO_BUFFER_FRAMES: usize = 48_000;

struct ZeroNoiseApp {
    input_devices: Vec<String>,
    output_devices: Vec<String>,
    selected_input: usize,
    selected_output: usize,
    meter: Arc<AtomicU32>,
    input_stream: Option<cpal::Stream>,
    output_stream: Option<cpal::Stream>,
    status: String,
}

impl ZeroNoiseApp {
    fn new() -> Self {
        let host = cpal::default_host();
        let input_devices = host
            .input_devices()
            .map(|devices| devices.filter_map(|device| device.name().ok()).collect())
            .unwrap_or_default();
        let output_devices = host
            .output_devices()
            .map(|devices| devices.filter_map(|device| device.name().ok()).collect())
            .unwrap_or_default();

        Self {
            input_devices,
            output_devices,
            selected_input: 0,
            selected_output: 0,
            meter: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
            input_stream: None,
            output_stream: None,
            status: "آماده — میکروفون و هدفون را انتخاب کن.".into(),
        }
    }

    fn stop_monitoring(&mut self) {
        self.input_stream = None;
        self.output_stream = None;
        self.meter.store(0.0_f32.to_bits(), Ordering::Relaxed);
    }

    fn start_monitoring(&mut self) {
        self.stop_monitoring();

        let host = cpal::default_host();
        let input_devices = match host.input_devices() {
            Ok(devices) => devices.collect::<Vec<_>>(),
            Err(error) => {
                self.status = format!("خطا در دریافت میکروفون‌ها: {error}");
                return;
            }
        };
        let output_devices = match host.output_devices() {
            Ok(devices) => devices.collect::<Vec<_>>(),
            Err(error) => {
                self.status = format!("خطا در دریافت خروجی‌ها: {error}");
                return;
            }
        };

        let Some(input_device) = input_devices.get(self.selected_input) else {
            self.status = "میکروفون انتخاب‌شده پیدا نشد.".into();
            return;
        };
        let Some(output_device) = output_devices.get(self.selected_output) else {
            self.status = "دستگاه خروجی انتخاب‌شده پیدا نشد.".into();
            return;
        };

        let input_supported = match input_device.default_input_config() {
            Ok(config) => config,
            Err(error) => {
                self.status = format!("خواندن تنظیمات میکروفون ناموفق بود: {error}");
                return;
            }
        };
        let output_supported = match output_device.default_output_config() {
            Ok(config) => config,
            Err(error) => {
                self.status = format!("خواندن تنظیمات خروجی ناموفق بود: {error}");
                return;
            }
        };

        let input_rate = input_supported.sample_rate().0;
        let output_rate = output_supported.sample_rate().0;
        if input_rate != output_rate {
            self.status = format!(
                "نرخ نمونه‌برداری دو دستگاه یکسان نیست (ورودی: {input_rate} Hz، خروجی: {output_rate} Hz). فعلاً دستگاه‌هایی با نرخ یکسان انتخاب کن."
            );
            return;
        }

        let input_channels = usize::from(input_supported.channels());
        let output_channels = usize::from(output_supported.channels());
        let input_format = input_supported.sample_format();
        let output_format = output_supported.sample_format();
        let input_config: cpal::StreamConfig = input_supported.into();
        let output_config: cpal::StreamConfig = output_supported.into();
        let meter = Arc::clone(&self.meter);

        // A bounded, preallocated mono-frame queue connects the capture and playback callbacks.
        // On overflow, the newest frame is dropped; on underflow, playback emits silence.
        let ring = HeapRb::<f32>::new(AUDIO_BUFFER_FRAMES);
        let (mut producer, mut consumer) = ring.split();

        let output_error = |error| eprintln!("Audio output stream error: {error}");
        let output_result = match output_format {
            cpal::SampleFormat::F32 => output_device.build_output_stream(
                &output_config,
                move |data: &mut [f32], _| {
                    for frame in data.chunks_mut(output_channels) {
                        let sample = consumer.try_pop().unwrap_or(0.0).clamp(-1.0, 1.0);
                        for channel in frame {
                            *channel = sample;
                        }
                    }
                },
                output_error,
                None,
            ),
            cpal::SampleFormat::I16 => output_device.build_output_stream(
                &output_config,
                move |data: &mut [i16], _| {
                    for frame in data.chunks_mut(output_channels) {
                        let sample = (consumer.try_pop().unwrap_or(0.0).clamp(-1.0, 1.0)
                            * i16::MAX as f32) as i16;
                        for channel in frame {
                            *channel = sample;
                        }
                    }
                },
                output_error,
                None,
            ),
            cpal::SampleFormat::U16 => output_device.build_output_stream(
                &output_config,
                move |data: &mut [u16], _| {
                    for frame in data.chunks_mut(output_channels) {
                        let sample = ((consumer.try_pop().unwrap_or(0.0).clamp(-1.0, 1.0)
                            * 32767.0)
                            + 32768.0) as u16;
                        for channel in frame {
                            *channel = sample;
                        }
                    }
                },
                output_error,
                None,
            ),
            other => {
                self.status = format!("فرمت خروجی پشتیبانی نمی‌شود: {other:?}");
                return;
            }
        };

        let output_stream = match output_result {
            Ok(stream) => stream,
            Err(error) => {
                self.status = format!("ساخت استریم خروجی ناموفق بود: {error}");
                return;
            }
        };

        let input_error = |error| eprintln!("Audio input stream error: {error}");
        let input_result = match input_format {
            cpal::SampleFormat::F32 => input_device.build_input_stream(
                &input_config,
                move |data: &[f32], _| {
                    let mut sum = 0.0_f64;
                    let mut count = 0_u64;
                    for frame in data.chunks(input_channels) {
                        if frame.is_empty() {
                            continue;
                        }
                        let mono = frame.iter().map(|sample| f64::from(*sample)).sum::<f64>()
                            / frame.len() as f64;
                        sum += mono * mono;
                        count += 1;
                        let _ = producer.try_push(mono as f32);
                    }
                    if count > 0 {
                        meter.store(((sum / count as f64).sqrt() as f32).to_bits(), Ordering::Relaxed);
                    }
                },
                input_error,
                None,
            ),
            cpal::SampleFormat::I16 => {
                let meter = Arc::clone(&self.meter);
                input_device.build_input_stream(
                    &input_config,
                    move |data: &[i16], _| {
                        let mut sum = 0.0_f64;
                        let mut count = 0_u64;
                        for frame in data.chunks(input_channels) {
                            if frame.is_empty() {
                                continue;
                            }
                            let mono = frame.iter().map(|sample| f64::from(*sample) / 32768.0).sum::<f64>()
                                / frame.len() as f64;
                            sum += mono * mono;
                            count += 1;
                            let _ = producer.try_push(mono as f32);
                        }
                        if count > 0 {
                            meter.store(((sum / count as f64).sqrt() as f32).to_bits(), Ordering::Relaxed);
                        }
                    },
                    input_error,
                    None,
                )
            }
            cpal::SampleFormat::U16 => {
                let meter = Arc::clone(&self.meter);
                input_device.build_input_stream(
                    &input_config,
                    move |data: &[u16], _| {
                        let mut sum = 0.0_f64;
                        let mut count = 0_u64;
                        for frame in data.chunks(input_channels) {
                            if frame.is_empty() {
                                continue;
                            }
                            let mono = frame.iter().map(|sample| (f64::from(*sample) - 32768.0) / 32768.0).sum::<f64>()
                                / frame.len() as f64;
                            sum += mono * mono;
                            count += 1;
                            let _ = producer.try_push(mono as f32);
                        }
                        if count > 0 {
                            meter.store(((sum / count as f64).sqrt() as f32).to_bits(), Ordering::Relaxed);
                        }
                    },
                    input_error,
                    None,
                )
            }
            other => {
                self.status = format!("فرمت ورودی پشتیبانی نمی‌شود: {other:?}");
                return;
            }
        };

        let input_stream = match input_result {
            Ok(stream) => stream,
            Err(error) => {
                self.status = format!("ساخت استریم میکروفون ناموفق بود: {error}");
                return;
            }
        };

        if let Err(error) = output_stream.play() {
            self.status = format!("شروع خروجی ناموفق بود: {error}");
            return;
        }
        if let Err(error) = input_stream.play() {
            self.status = format!("شروع میکروفون ناموفق بود: {error}");
            return;
        }

        self.input_stream = Some(input_stream);
        self.output_stream = Some(output_stream);
        self.status = format!(
            "مانیتورینگ زنده فعال است — {input_rate} Hz، ورودی {input_channels} کاناله، خروجی {output_channels} کاناله. صدا از میکروفون به خروجی انتخاب‌شده پخش می‌شود."
        );
    }

    fn refresh_devices(&mut self) {
        let was_running = self.input_stream.is_some();
        self.stop_monitoring();
        let refreshed = Self::new();
        self.input_devices = refreshed.input_devices;
        self.output_devices = refreshed.output_devices;
        self.selected_input = 0;
        self.selected_output = 0;
        self.status = if was_running {
            "دستگاه‌ها به‌روزرسانی شدند؛ برای شروع مجدد Start monitoring را بزن.".into()
        } else {
            "فهرست دستگاه‌ها به‌روزرسانی شد.".into()
        };
    }
}

impl eframe::App for ZeroNoiseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(std::time::Duration::from_millis(40));
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("ZeroNoise");
            ui.label("Windows Audio Foundation · 0.2.0");
            ui.separator();

            ui.heading("Input device");
            if self.input_devices.is_empty() {
                ui.label("No input devices detected.");
            } else {
                egui::ComboBox::from_label("Microphone")
                    .selected_text(
                        self.input_devices
                            .get(self.selected_input)
                            .map(String::as_str)
                            .unwrap_or("Select device"),
                    )
                    .show_ui(ui, |ui| {
                        for (index, name) in self.input_devices.iter().enumerate() {
                            ui.selectable_value(&mut self.selected_input, index, name);
                        }
                    });
            }

            ui.heading("Output device");
            if self.output_devices.is_empty() {
                ui.label("No output devices detected.");
            } else {
                egui::ComboBox::from_label("Playback / headphones")
                    .selected_text(
                        self.output_devices
                            .get(self.selected_output)
                            .map(String::as_str)
                            .unwrap_or("Select device"),
                    )
                    .show_ui(ui, |ui| {
                        for (index, name) in self.output_devices.iter().enumerate() {
                            ui.selectable_value(&mut self.selected_output, index, name);
                        }
                    });
            }

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Start live monitoring").clicked() {
                    self.start_monitoring();
                }
                if ui.button("Stop").clicked() {
                    self.stop_monitoring();
                    self.status = "Monitoring stopped.".into();
                }
                if ui.button("Refresh devices").clicked() {
                    self.refresh_devices();
                }
            });

            let level = f32::from_bits(self.meter.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            ui.add_space(12.0);
            ui.label(format!("Microphone level: {:.1}%", level * 100.0));
            ui.add(egui::ProgressBar::new(level).desired_width(ui.available_width()));
            ui.add_space(8.0);
            ui.label(&self.status);
            ui.separator();
            ui.weak("Live microphone-to-headphone monitoring is enabled. Keep headphone volume low when testing to avoid acoustic feedback. This build does not yet include AI noise suppression or a virtual microphone.");
        });
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([680.0, 620.0])
            .with_min_inner_size([540.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ZeroNoise",
        options,
        Box::new(|_creation_context| Ok(Box::new(ZeroNoiseApp::new()))),
    )
}
