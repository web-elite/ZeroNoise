use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;

struct ZeroNoiseApp {
    input_devices: Vec<String>,
    output_devices: Vec<String>,
    selected_input: usize,
    meter: Arc<AtomicU32>,
    stream: Option<cpal::Stream>,
    status: String,
}

impl ZeroNoiseApp {
    fn new() -> Self {
        let host = cpal::default_host();
        let input_devices = host
            .input_devices()
            .map(|devices| devices.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default();
        let output_devices = host
            .output_devices()
            .map(|devices| devices.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default();

        Self {
            input_devices,
            output_devices,
            selected_input: 0,
            meter: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
            stream: None,
            status: "آماده — برای سنجش میکروفون روی Start monitoring بزن.".into(),
        }
    }

    fn start_monitoring(&mut self) {
        let host = cpal::default_host();
        let devices = match host.input_devices() {
            Ok(devices) => devices.collect::<Vec<_>>(),
            Err(error) => {
                self.status = format!("خطا در دریافت دستگاه‌ها: {error}");
                return;
            }
        };
        let Some(device) = devices.get(self.selected_input) else {
            self.status = "میکروفون انتخاب‌شده پیدا نشد.".into();
            return;
        };
        let config = match device.default_input_config() {
            Ok(config) => config,
            Err(error) => {
                self.status = format!("خطا در خواندن تنظیمات میکروفون: {error}");
                return;
            }
        };
        let sample_format = config.sample_format();
        let config: cpal::StreamConfig = config.into();
        let meter = Arc::clone(&self.meter);
        let on_error = |error| eprintln!("Audio input stream error: {error}");

        let stream_result = match sample_format {
            cpal::SampleFormat::F32 => device.build_input_stream(
                &config,
                move |data: &[f32], _| update_meter(data.iter().copied(), &meter),
                on_error,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    update_meter(data.iter().map(|sample| *sample as f32 / i16::MAX as f32), &meter)
                },
                on_error,
                None,
            ),
            cpal::SampleFormat::U16 => device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    update_meter(
                        data.iter().map(|sample| (*sample as f32 - 32768.0) / 32768.0),
                        &meter,
                    )
                },
                on_error,
                None,
            ),
            other => {
                self.status = format!("فرمت صوتی فعلاً پشتیبانی نمی‌شود: {other:?}");
                return;
            }
        };

        match stream_result {
            Ok(stream) => match stream.play() {
                Ok(()) => {
                    self.stream = Some(stream);
                    self.status = format!(
                        "در حال دریافت صدا — {} Hz، {} channel(s)",
                        config.sample_rate.0, config.channels
                    );
                }
                Err(error) => self.status = format!("شروع استریم ناموفق بود: {error}"),
            },
            Err(error) => self.status = format!("ساخت استریم ناموفق بود: {error}"),
        }
    }
}

fn update_meter(samples: impl Iterator<Item = f32>, meter: &AtomicU32) {
    let mut sum = 0.0_f64;
    let mut count = 0_u64;
    for sample in samples {
        let value = sample as f64;
        sum += value * value;
        count += 1;
    }
    if count > 0 {
        let rms = (sum / count as f64).sqrt() as f32;
        meter.store(rms.to_bits(), Ordering::Relaxed);
    }
}

impl eframe::App for ZeroNoiseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(std::time::Duration::from_millis(40));
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("ZeroNoise");
            ui.label("Windows Audio Foundation · 0.1.0");
            ui.separator();

            ui.heading("Input devices");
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

            ui.heading("Output devices");
            if self.output_devices.is_empty() {
                ui.label("No output devices detected.");
            } else {
                for name in &self.output_devices {
                    ui.label(format!("• {name}"));
                }
            }

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Start monitoring").clicked() {
                    self.stream = None;
                    self.start_monitoring();
                }
                if ui.button("Stop").clicked() {
                    self.stream = None;
                    self.meter.store(0.0_f32.to_bits(), Ordering::Relaxed);
                    self.status = "Monitoring stopped.".into();
                }
                if ui.button("Refresh devices").clicked() {
                    let refreshed = Self::new();
                    self.input_devices = refreshed.input_devices;
                    self.output_devices = refreshed.output_devices;
                    self.selected_input = 0;
                    self.stream = None;
                    self.status = "Device list refreshed.".into();
                }
            });

            let level = f32::from_bits(self.meter.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            ui.add_space(12.0);
            ui.label(format!("Microphone level: {:.1}%", level * 100.0));
            ui.add(egui::ProgressBar::new(level).desired_width(ui.available_width()));
            ui.add_space(8.0);
            ui.label(&self.status);
            ui.separator();
            ui.weak("This preview measures microphone input only. It does not yet route audio to a virtual microphone or apply AI noise suppression.");
        });
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([620.0, 560.0])
            .with_min_inner_size([520.0, 440.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ZeroNoise",
        options,
        Box::new(|_creation_context| Ok(Box::new(ZeroNoiseApp::new()))),
    )
}
