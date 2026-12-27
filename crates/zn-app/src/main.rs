mod audio_engine;
mod hotkeys;
mod persistence;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

use audio_engine::{AudioWorker, EngineShared};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use persistence::{AppState, Paths};
use ringbuf::traits::{Consumer, Producer};
use zn_core::{MicPreset, linear_to_db};
use zn_soundboard::{Library, SoundCommand, SoundEntry, decode_file, import_copy};

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Soundboard,
    Microphone,
    Devices,
}

enum ImportResult {
    Imported {
        entry: SoundEntry,
        audio: Arc<Vec<f32>>,
    },
    Decoded {
        id: u64,
        audio: Arc<Vec<f32>>,
    },
    Failed(String),
}

struct ZeroNoiseApp {
    paths: Paths,
    state: AppState,
    library: Library,
    audio_cache: HashMap<u64, Arc<Vec<f32>>>,
    shared: Arc<EngineShared>,
    tab: Tab,
    inputs: Vec<String>,
    outputs: Vec<String>,
    input_index: usize,
    virtual_index: Option<usize>,
    monitor_index: Option<usize>,
    input_stream: Option<cpal::Stream>,
    virtual_stream: Option<cpal::Stream>,
    monitor_stream: Option<cpal::Stream>,
    worker: Option<AudioWorker>,
    command_tx: Option<Sender<SoundCommand>>,
    overruns: Arc<AtomicU64>,
    underruns: Arc<AtomicU64>,
    stream_error: Arc<AtomicBool>,
    status: String,
    diagnostics: String,
    search: String,
    category_filter: Option<String>,
    selected_sound: Option<u64>,
    assigning_hotkey: Option<u64>,
    import_tx: Sender<ImportResult>,
    import_rx: Receiver<ImportResult>,
    pending_play: Option<u64>,
    global_hotkeys: Option<hotkeys::GlobalHotkeys>,
    dirty_since: Option<Instant>,
}

impl ZeroNoiseApp {
    fn new() -> Self {
        let paths = Paths::discover();
        let state = AppState::load(&paths);
        let library = persistence::load_library(&paths);
        let shared = Arc::new(EngineShared::new(state.settings.clone()));
        let (import_tx, import_rx) = channel();
        let mut app = Self {
            paths,
            state,
            library,
            audio_cache: HashMap::new(),
            shared,
            tab: Tab::Soundboard,
            inputs: Vec::new(),
            outputs: Vec::new(),
            input_index: 0,
            virtual_index: None,
            monitor_index: None,
            input_stream: None,
            virtual_stream: None,
            monitor_stream: None,
            worker: None,
            command_tx: None,
            overruns: Arc::new(AtomicU64::new(0)),
            underruns: Arc::new(AtomicU64::new(0)),
            stream_error: Arc::new(AtomicBool::new(false)),
            status: "Ready. Import sounds, pick devices, press Start.".into(),
            diagnostics: "Audio engine stopped.".into(),
            search: String::new(),
            category_filter: None,
            selected_sound: None,
            assigning_hotkey: None,
            import_tx,
            import_rx,
            pending_play: None,
            global_hotkeys: hotkeys::GlobalHotkeys::new(),
            dirty_since: None,
        };
        app.refresh_lists();
        app.restore_device_selection();
        app.decode_library_async();
        app.sync_global_hotkeys();
        app
    }

    fn mark_dirty(&mut self) {
        if self.dirty_since.is_none() {
            self.dirty_since = Some(Instant::now());
        }
    }

    fn save_if_dirty(&mut self) {
        if let Some(since) = self.dirty_since {
            if since.elapsed() > Duration::from_millis(600) {
                self.state.settings = self.shared.settings();
                self.state.save(&self.paths);
                persistence::save_library(&self.paths, &self.library);
                self.dirty_since = None;
            }
        }
    }

    fn apply_settings(&mut self, settings: zn_core::MicSettings) {
        self.shared.set_settings(settings);
        self.mark_dirty();
    }

    fn refresh_lists(&mut self) {
        let host = cpal::default_host();
        self.inputs = host
            .input_devices()
            .map(|ds| ds.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default();
        self.outputs = host
            .output_devices()
            .map(|ds| ds.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default();
    }

    fn restore_device_selection(&mut self) {
        if let Some(name) = &self.state.input_device {
            if let Some(i) = self.inputs.iter().position(|n| n == name) {
                self.input_index = i;
            }
        }
        self.virtual_index = self
            .state
            .virtual_device
            .as_ref()
            .and_then(|name| self.outputs.iter().position(|n| n == name));
        self.monitor_index = self
            .state
            .monitor_device
            .as_ref()
            .and_then(|name| self.outputs.iter().position(|n| n == name));
        if self.monitor_index.is_none() && !self.outputs.is_empty() {
            // Default monitor: first output that does not look like a cable.
            self.monitor_index = self
                .outputs
                .iter()
                .position(|n| !looks_like_virtual_cable(n))
                .or(Some(0));
        }
        if self.virtual_index.is_none() {
            self.virtual_index = self
                .outputs
                .iter()
                .position(|n| looks_like_virtual_cable(n));
        }
    }

    fn remember_devices(&mut self) {
        self.state.input_device = self.inputs.get(self.input_index).cloned();
        self.state.virtual_device = self
            .virtual_index
            .and_then(|i| self.outputs.get(i).cloned());
        self.state.monitor_device = self
            .monitor_index
            .and_then(|i| self.outputs.get(i).cloned());
        self.mark_dirty();
    }

    fn decode_library_async(&self) {
        for entry in &self.library.sounds {
            let path = self.paths.sounds_dir.join(&entry.file_name);
            let tx = self.import_tx.clone();
            let id = entry.id;
            std::thread::spawn(move || match decode_file(&path) {
                Ok(decoded) => {
                    let _ = tx.send(ImportResult::Decoded {
                        id,
                        audio: decoded.samples,
                    });
                }
                Err(e) => {
                    let _ = tx.send(ImportResult::Failed(format!("{}: {e}", path.display())));
                }
            });
        }
    }

    fn import_files(&mut self, files: Vec<PathBuf>) {
        for source in files {
            let ext = source
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default()
                .to_lowercase();
            if !zn_soundboard::SUPPORTED_EXTENSIONS.contains(&ext.as_str()) {
                self.status = format!("Skipped {} (unsupported format)", source.display());
                continue;
            }
            let sounds_dir = self.paths.sounds_dir.clone();
            let tx = self.import_tx.clone();
            std::thread::spawn(move || {
                let result = (|| -> Result<ImportResult, String> {
                    let copied = import_copy(&source, &sounds_dir)
                        .map_err(|e| format!("copy failed: {e}"))?;
                    let decoded = decode_file(&copied)?;
                    let name = source
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Sound")
                        .to_string();
                    let entry = SoundEntry {
                        id: 0,
                        name,
                        file_name: copied
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or_default()
                            .to_string(),
                        category: "General".into(),
                        volume_db: 0.0,
                        loop_playback: false,
                        routing: zn_core::Routing::both(),
                        hotkey: None,
                        duration_secs: decoded.duration_secs,
                    };
                    Ok(ImportResult::Imported {
                        entry,
                        audio: decoded.samples,
                    })
                })();
                let _ = tx.send(result.unwrap_or_else(ImportResult::Failed));
            });
        }
        self.status = "Importing…".into();
    }

    fn pick_files(&mut self) {
        #[cfg(any(windows, target_os = "macos"))]
        {
            if let Some(files) = rfd::FileDialog::new()
                .add_filter("Audio", &zn_soundboard::SUPPORTED_EXTENSIONS)
                .pick_files()
            {
                self.import_files(files);
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            self.status =
                "Drag & drop audio files onto the window to import (no file dialog on this platform)."
                    .into();
        }
    }

    fn sync_global_hotkeys(&mut self) {
        if let Some(global) = &mut self.global_hotkeys {
            let bindings: Vec<(u64, String)> = self
                .library
                .sounds
                .iter()
                .filter_map(|s| s.hotkey.clone().map(|h| (s.id, h)))
                .collect();
            let failed = global.sync(&bindings);
            if !failed.is_empty() {
                self.status = format!(
                    "Global hotkey unavailable (taken by another app?): {}",
                    failed.join(", ")
                );
            }
        }
    }

    fn engine_running(&self) -> bool {
        self.worker.is_some()
    }

    fn stop_audio(&mut self) {
        self.input_stream = None;
        self.virtual_stream = None;
        self.monitor_stream = None;
        self.command_tx = None;
        if let Some(mut worker) = self.worker.take() {
            worker.stop();
        }
        self.diagnostics = "Audio engine stopped.".into();
    }

    fn start_audio(&mut self) {
        self.stop_audio();
        self.overruns.store(0, Ordering::Relaxed);
        self.underruns.store(0, Ordering::Relaxed);
        self.stream_error.store(false, Ordering::Relaxed);

        let host = cpal::default_host();
        let input_devices: Vec<_> = host
            .input_devices()
            .map(Iterator::collect)
            .unwrap_or_default();
        let output_devices: Vec<_> = host
            .output_devices()
            .map(Iterator::collect)
            .unwrap_or_default();

        let input_device = if self.state.mic_enabled {
            input_devices.get(self.input_index)
        } else {
            None
        };
        if self.state.mic_enabled && input_device.is_none() {
            self.status =
                "No microphone selected/found. Refresh devices or disable the mic.".into();
            return;
        }
        let virtual_device = self.virtual_index.and_then(|i| output_devices.get(i));
        let monitor_device = self.monitor_index.and_then(|i| output_devices.get(i));
        if virtual_device.is_none() && monitor_device.is_none() {
            self.status = "Select a monitor output and/or a virtual-mic output first.".into();
            return;
        }

        let input_cfg = input_device.and_then(|d| d.default_input_config().ok());
        let virtual_cfg = virtual_device.and_then(|d| d.default_output_config().ok());
        let monitor_cfg = monitor_device.and_then(|d| d.default_output_config().ok());

        let (command_tx, command_rx) = channel::<SoundCommand>();
        let (mut worker, channels) = AudioWorker::start(
            input_cfg.as_ref().map(|c| c.sample_rate().0),
            virtual_cfg.as_ref().map(|c| c.sample_rate().0),
            monitor_cfg.as_ref().map(|c| c.sample_rate().0),
            Arc::clone(&self.shared),
            command_rx,
            Arc::clone(&self.overruns),
        );

        // Input stream.
        if let (Some(device), Some(supported), Some(mut tx)) =
            (input_device, input_cfg, channels.input_tx)
        {
            let channels_count = usize::from(supported.channels());
            let format = supported.sample_format();
            let config: cpal::StreamConfig = supported.into();
            let error_flag = Arc::clone(&self.stream_error);
            let on_error = move |e| {
                error_flag.store(true, Ordering::Relaxed);
                eprintln!("ZeroNoise input stream error: {e}");
            };
            macro_rules! build_input {
                ($t:ty, $convert:expr) => {
                    device.build_input_stream(
                        &config,
                        move |data: &[$t], _| {
                            for frame in data.chunks(channels_count) {
                                if frame.is_empty() {
                                    continue;
                                }
                                let convert: fn(&$t) -> f32 = $convert;
                                let value =
                                    frame.iter().map(convert).sum::<f32>() / frame.len() as f32;
                                let _ = tx.try_push(value);
                            }
                        },
                        on_error,
                        None,
                    )
                };
            }
            let result = match format {
                cpal::SampleFormat::F32 => build_input!(f32, |v: &f32| *v),
                cpal::SampleFormat::I16 => build_input!(i16, |v: &i16| f32::from(*v) / 32_768.0),
                cpal::SampleFormat::U16 => {
                    build_input!(u16, |v: &u16| (f32::from(*v) - 32_768.0) / 32_768.0)
                }
                other => {
                    worker.stop();
                    self.status = format!("Unsupported microphone format: {other:?}");
                    return;
                }
            };
            match result {
                Ok(stream) => {
                    if stream.play().is_err() {
                        worker.stop();
                        self.status = "Could not start microphone stream.".into();
                        return;
                    }
                    self.input_stream = Some(stream);
                }
                Err(e) => {
                    worker.stop();
                    self.status = format!("Microphone stream: {e}");
                    return;
                }
            }
        }

        // Output streams (virtual mic + monitor share the builder).
        let build_output = |device: Option<&cpal::Device>,
                            supported: Option<cpal::SupportedStreamConfig>,
                            rx: Option<ringbuf::HeapCons<f32>>|
         -> Result<Option<cpal::Stream>, String> {
            let (Some(device), Some(supported), Some(mut rx)) = (device, supported, rx) else {
                return Ok(None);
            };
            let channels_count = usize::from(supported.channels());
            let format = supported.sample_format();
            let config: cpal::StreamConfig = supported.into();
            let underruns = Arc::clone(&self.underruns);
            let error_flag = Arc::clone(&self.stream_error);
            let on_error = move |e| {
                error_flag.store(true, Ordering::Relaxed);
                eprintln!("ZeroNoise output stream error: {e}");
            };
            macro_rules! build {
                ($t:ty, $convert:expr) => {
                    device.build_output_stream(
                        &config,
                        move |data: &mut [$t], _| {
                            for frame in data.chunks_mut(channels_count) {
                                let value = rx.try_pop().unwrap_or_else(|| {
                                    underruns.fetch_add(1, Ordering::Relaxed);
                                    0.0
                                });
                                let convert: fn(f32) -> $t = $convert;
                                for channel in frame {
                                    *channel = convert(value.clamp(-1.0, 1.0));
                                }
                            }
                        },
                        on_error,
                        None,
                    )
                };
            }
            let stream = match format {
                cpal::SampleFormat::F32 => build!(f32, |v: f32| v),
                cpal::SampleFormat::I16 => {
                    build!(i16, |v: f32| (v * f32::from(i16::MAX)) as i16)
                }
                cpal::SampleFormat::U16 => {
                    build!(u16, |v: f32| (v * 32_767.0 + 32_768.0) as u16)
                }
                other => return Err(format!("Unsupported output format: {other:?}")),
            }
            .map_err(|e| e.to_string())?;
            stream.play().map_err(|e| e.to_string())?;
            Ok(Some(stream))
        };

        match build_output(virtual_device, virtual_cfg, channels.virtual_rx) {
            Ok(stream) => self.virtual_stream = stream,
            Err(e) => {
                worker.stop();
                self.status = format!("Virtual-mic output: {e}");
                return;
            }
        }
        match build_output(monitor_device, monitor_cfg, channels.monitor_rx) {
            Ok(stream) => self.monitor_stream = stream,
            Err(e) => {
                worker.stop();
                self.status = format!("Monitor output: {e}");
                return;
            }
        }

        self.worker = Some(worker);
        self.command_tx = Some(command_tx);
        self.diagnostics = format!(
            "Mic: {}\nVirtual mic out: {}\nMonitor out: {}\nEngine: 48 kHz mono · RNNoise worker · soundboard mixed after denoise",
            if self.state.mic_enabled {
                self.inputs
                    .get(self.input_index)
                    .map(String::as_str)
                    .unwrap_or("-")
            } else {
                "disabled (soundboard only)"
            },
            self.virtual_index
                .and_then(|i| self.outputs.get(i))
                .map(String::as_str)
                .unwrap_or("none selected"),
            self.monitor_index
                .and_then(|i| self.outputs.get(i))
                .map(String::as_str)
                .unwrap_or("none selected"),
        );
        self.status = "Engine running: denoised mic + soundboard.".into();
    }

    fn playing_ids(&self) -> Vec<u64> {
        self.shared
            .playing
            .lock()
            .map(|p| p.clone())
            .unwrap_or_default()
    }

    fn toggle_sound(&mut self, id: u64) {
        if self.playing_ids().contains(&id) {
            self.send_command(SoundCommand::Stop { id });
            return;
        }
        if !self.engine_running() {
            self.start_audio();
            if !self.engine_running() {
                return;
            }
        }
        let Some(entry) = self.library.sounds.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        match self.audio_cache.get(&id) {
            Some(audio) => {
                let audio = Arc::clone(audio);
                self.send_command(SoundCommand::Play { entry, audio });
            }
            None => {
                // Decode on demand, play when ready.
                self.pending_play = Some(id);
                let path = self.paths.sounds_dir.join(&entry.file_name);
                let tx = self.import_tx.clone();
                std::thread::spawn(move || match decode_file(&path) {
                    Ok(decoded) => {
                        let _ = tx.send(ImportResult::Decoded {
                            id,
                            audio: decoded.samples,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(ImportResult::Failed(e));
                    }
                });
                self.status = format!("Loading {}…", entry.name);
            }
        }
    }

    fn send_command(&mut self, command: SoundCommand) {
        if let Some(tx) = &self.command_tx {
            let _ = tx.send(command);
        }
    }

    fn drain_imports(&mut self) {
        while let Ok(result) = self.import_rx.try_recv() {
            match result {
                ImportResult::Imported { entry, audio } => {
                    let name = entry.name.clone();
                    let id = self.library.add(entry);
                    self.audio_cache.insert(id, audio);
                    self.selected_sound = Some(id);
                    self.status = format!("Imported {name}");
                    self.mark_dirty();
                }
                ImportResult::Decoded { id, audio } => {
                    self.audio_cache.insert(id, audio);
                    if self.pending_play == Some(id) {
                        self.pending_play = None;
                        self.toggle_sound(id);
                    }
                }
                ImportResult::Failed(message) => {
                    self.status = format!("Import/decode failed: {message}");
                }
            }
        }
    }
}

fn looks_like_virtual_cable(name: &str) -> bool {
    let lower = name.to_lowercase();
    [
        "cable",
        "vb-audio",
        "voicemeeter",
        "virtual",
        "blackhole",
        "loopback",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn meter(ui: &mut egui::Ui, label: &str, peak: f32) {
    let db = linear_to_db(peak);
    ui.horizontal(|ui| {
        ui.label(format!("{label:<14}"));
        let fraction = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let color = if db > -3.0 {
            egui::Color32::from_rgb(220, 60, 60)
        } else if db > -12.0 {
            egui::Color32::from_rgb(230, 180, 60)
        } else {
            egui::Color32::from_rgb(70, 200, 120)
        };
        ui.add(
            egui::ProgressBar::new(fraction)
                .desired_width(220.0)
                .fill(color)
                .text(format!("{db:.0} dB")),
        );
    });
}

impl ZeroNoiseApp {
    fn soundboard_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("＋ Import sounds").clicked() {
                self.pick_files();
            }
            if ui.button("■ Stop all").clicked() {
                self.send_command(SoundCommand::StopAll);
            }
            ui.label("Search:");
            ui.text_edit_singleline(&mut self.search);
            let categories = self.library.categories();
            egui::ComboBox::from_label("Category")
                .selected_text(self.category_filter.as_deref().unwrap_or("All"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.category_filter, None, "All");
                    for category in &categories {
                        ui.selectable_value(
                            &mut self.category_filter,
                            Some(category.clone()),
                            category,
                        );
                    }
                });
            let mut settings = self.shared.settings();
            ui.label("Board volume");
            if ui
                .add(
                    egui::Slider::new(&mut settings.soundboard_volume_db, -36.0..=12.0)
                        .suffix(" dB"),
                )
                .changed()
            {
                self.apply_settings(settings);
            }
        });
        ui.weak(if hotkeys::GLOBAL_SUPPORTED {
            "Drag & drop audio files to import. Hotkeys work globally, even in-game."
        } else {
            "Drag & drop audio files to import. Hotkeys work while this window is focused."
        });
        ui.separator();

        let playing = self.playing_ids();
        let entries: Vec<SoundEntry> = self
            .library
            .filtered(&self.search, self.category_filter.as_deref())
            .into_iter()
            .cloned()
            .collect();
        if entries.is_empty() {
            ui.label("No sounds yet. Import wav / mp3 / ogg / flac files to build your board.");
        }
        egui::ScrollArea::vertical()
            .max_height(330.0)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for entry in &entries {
                        let is_playing = playing.contains(&entry.id);
                        let selected = self.selected_sound == Some(entry.id);
                        egui::Frame::group(ui.style())
                            .fill(if is_playing {
                                egui::Color32::from_rgb(24, 60, 40)
                            } else {
                                egui::Color32::from_rgb(32, 32, 38)
                            })
                            .show(ui, |ui| {
                                ui.set_width(168.0);
                                ui.vertical(|ui| {
                                    if ui
                                        .selectable_label(selected, format!("♪ {}", entry.name))
                                        .clicked()
                                    {
                                        self.selected_sound = Some(entry.id);
                                    }
                                    ui.weak(format!(
                                        "{} · {:.1}s{}",
                                        entry.category,
                                        entry.duration_secs,
                                        if entry.loop_playback { " · loop" } else { "" }
                                    ));
                                    ui.horizontal(|ui| {
                                        let label =
                                            if is_playing { "■ Stop" } else { "▶ Play" };
                                        if ui.button(label).clicked() {
                                            self.toggle_sound(entry.id);
                                        }
                                        if let Some(hotkey) = &entry.hotkey {
                                            ui.weak(hotkey);
                                        }
                                    });
                                    ui.weak(format!(
                                        "{}{}",
                                        if entry.routing.virtual_mic {
                                            "→Virtual "
                                        } else {
                                            ""
                                        },
                                        if entry.routing.monitor {
                                            "→Monitor"
                                        } else {
                                            ""
                                        }
                                    ));
                                });
                            });
                    }
                });
            });

        ui.separator();
        self.sound_editor(ui);
    }

    fn sound_editor(&mut self, ui: &mut egui::Ui) {
        let Some(selected) = self.selected_sound else {
            ui.weak("Select a sound to edit its volume, routing, loop and hotkey.");
            return;
        };
        let Some(index) = self.library.sounds.iter().position(|s| s.id == selected) else {
            self.selected_sound = None;
            return;
        };
        let mut entry = self.library.sounds[index].clone();
        let mut changed = false;
        ui.heading(format!("Edit: {}", entry.name));
        ui.horizontal_wrapped(|ui| {
            ui.label("Name");
            changed |= ui.text_edit_singleline(&mut entry.name).changed();
            ui.label("Category");
            changed |= ui.text_edit_singleline(&mut entry.category).changed();
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Volume");
            changed |= ui
                .add(egui::Slider::new(&mut entry.volume_db, -36.0..=12.0).suffix(" dB"))
                .changed();
            changed |= ui.checkbox(&mut entry.loop_playback, "Loop").changed();
            changed |= ui
                .checkbox(&mut entry.routing.virtual_mic, "→ Virtual mic")
                .changed();
            changed |= ui
                .checkbox(&mut entry.routing.monitor, "→ Monitor")
                .changed();
        });
        ui.horizontal_wrapped(|ui| {
            let hotkey_label = entry.hotkey.clone().unwrap_or_else(|| "none".into());
            ui.label(format!("Hotkey: {hotkey_label}"));
            if self.assigning_hotkey == Some(selected) {
                ui.label("Press a key combo… (Esc cancels)");
            } else if ui.button("Assign hotkey").clicked() {
                self.assigning_hotkey = Some(selected);
            }
            if entry.hotkey.is_some() && ui.button("Clear hotkey").clicked() {
                entry.hotkey = None;
                changed = true;
            }
            if ui.button("🗑 Delete sound").clicked() {
                if let Some(removed) = self.library.remove(selected) {
                    let _ = std::fs::remove_file(self.paths.sounds_dir.join(&removed.file_name));
                    self.audio_cache.remove(&selected);
                    self.send_command(SoundCommand::Stop { id: selected });
                    self.selected_sound = None;
                    self.mark_dirty();
                    self.sync_global_hotkeys();
                    self.status = format!("Deleted {}", removed.name);
                }
                return;
            }
        });
        if changed {
            let entry = entry.sanitized();
            self.library.sounds[index] = entry.clone();
            self.send_command(SoundCommand::Update { entry });
            self.mark_dirty();
        }
    }

    fn microphone_tab(&mut self, ui: &mut egui::Ui) {
        let mut settings = self.shared.settings();
        let mut changed = false;

        ui.horizontal_wrapped(|ui| {
            ui.label("Preset:");
            for preset in MicPreset::ALL {
                if ui.button(preset.label()).clicked() {
                    settings = preset.apply(&settings);
                    changed = true;
                }
            }
        });
        ui.separator();
        let peak =
            |slot: &std::sync::atomic::AtomicU32| f32::from_bits(slot.load(Ordering::Relaxed));
        meter(ui, "Microphone", peak(&self.shared.input_peak));
        meter(ui, "Virtual mic", peak(&self.shared.virtual_peak));
        meter(ui, "Monitor", peak(&self.shared.monitor_peak));
        ui.weak(format!(
            "Compressor gain reduction: {:.1} dB",
            f32::from_bits(self.shared.gain_reduction_db.load(Ordering::Relaxed))
        ));
        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("Noise removal");
            changed |= ui
                .checkbox(
                    &mut settings.denoise_enabled,
                    "AI noise suppression (RNNoise)",
                )
                .changed();
            ui.horizontal(|ui| {
                ui.label("Strength");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.denoise_strength, 0.0..=1.0)
                            .text("wet/dry"),
                    )
                    .changed();
            });
            changed |= ui
                .checkbox(
                    &mut settings.echo_cancel_enabled,
                    "Echo cancellation (experimental, uses monitor as reference)",
                )
                .changed();

            ui.heading("Input");
            ui.horizontal(|ui| {
                ui.label("Mic gain");
                changed |= ui
                    .add(egui::Slider::new(&mut settings.input_gain_db, -24.0..=24.0).suffix(" dB"))
                    .changed();
            });
            ui.horizontal(|ui| {
                ui.label("Low-cut");
                changed |= ui
                    .add(egui::Slider::new(&mut settings.low_cut_hz, 0.0..=400.0).suffix(" Hz"))
                    .changed();
            });

            ui.heading("Equalizer");
            changed |= ui
                .checkbox(&mut settings.eq.enabled, "EQ enabled")
                .changed();
            for (i, freq) in zn_audio::EQ_FREQUENCIES.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!("{freq:.0} Hz"));
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut settings.eq.bands_db[i], -12.0..=12.0)
                                .suffix(" dB"),
                        )
                        .changed();
                });
            }

            ui.heading("Noise gate");
            changed |= ui
                .checkbox(&mut settings.gate_enabled, "Gate enabled")
                .changed();
            ui.horizontal(|ui| {
                ui.label("Threshold");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.gate_threshold_db, -80.0..=-10.0)
                            .suffix(" dB"),
                    )
                    .changed();
            });
            ui.horizontal(|ui| {
                ui.label("Attack / Release");
                changed |= ui
                    .add(egui::Slider::new(&mut settings.gate_attack_ms, 0.1..=100.0).suffix(" ms"))
                    .changed();
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.gate_release_ms, 10.0..=1_000.0)
                            .suffix(" ms"),
                    )
                    .changed();
            });

            ui.heading("Compressor");
            changed |= ui
                .checkbox(&mut settings.compressor_enabled, "Compressor enabled")
                .changed();
            ui.horizontal(|ui| {
                ui.label("Threshold");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.compressor_threshold_db, -48.0..=0.0)
                            .suffix(" dB"),
                    )
                    .changed();
            });
            ui.horizontal(|ui| {
                ui.label("Ratio / Makeup");
                changed |= ui
                    .add(egui::Slider::new(&mut settings.compressor_ratio, 1.0..=20.0).suffix(":1"))
                    .changed();
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.compressor_makeup_db, 0.0..=24.0)
                            .suffix(" dB"),
                    )
                    .changed();
            });
            ui.horizontal(|ui| {
                ui.label("Attack / Release");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.compressor_attack_ms, 0.1..=100.0)
                            .suffix(" ms"),
                    )
                    .changed();
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.compressor_release_ms, 10.0..=1_000.0)
                            .suffix(" ms"),
                    )
                    .changed();
            });

            ui.heading("Output");
            ui.horizontal(|ui| {
                ui.label("Limiter ceiling");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.limiter_ceiling_db, -12.0..=0.0)
                            .suffix(" dB"),
                    )
                    .changed();
            });
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .checkbox(&mut settings.mic_routing.virtual_mic, "Mic → Virtual mic")
                    .changed();
                changed |= ui
                    .checkbox(&mut settings.mic_routing.monitor, "Mic → Monitor")
                    .changed();
                changed |= ui
                    .checkbox(&mut settings.monitor_enabled, "Monitor on")
                    .changed();
            });
            ui.horizontal(|ui| {
                ui.label("Monitor volume");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.monitor_volume_db, -48.0..=6.0)
                            .suffix(" dB"),
                    )
                    .changed();
            });
            ui.horizontal(|ui| {
                ui.label("Virtual volume");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.virtual_volume_db, -48.0..=6.0)
                            .suffix(" dB"),
                    )
                    .changed();
            });
        });
        if changed {
            self.apply_settings(settings.sanitized());
        }
    }

    fn devices_tab(&mut self, ui: &mut egui::Ui) {
        let mut device_changed = false;
        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut self.state.mic_enabled, "Microphone enabled")
                .changed()
            {
                device_changed = true;
            }
            if ui.button("↻ Refresh devices").clicked() {
                let was_running = self.engine_running();
                self.stop_audio();
                self.refresh_lists();
                self.restore_device_selection();
                self.status = "Device list refreshed.".into();
                if was_running {
                    self.start_audio();
                }
            }
        });

        ui.heading("Microphone (input)");
        if self.inputs.is_empty() {
            ui.label("No input devices detected.");
        } else {
            egui::ComboBox::from_label("Microphone")
                .selected_text(
                    self.inputs
                        .get(self.input_index)
                        .map(String::as_str)
                        .unwrap_or("Select"),
                )
                .show_ui(ui, |ui| {
                    for (i, name) in self.inputs.iter().enumerate() {
                        if ui
                            .selectable_value(&mut self.input_index, i, name)
                            .changed()
                        {
                            device_changed = true;
                        }
                    }
                });
        }

        ui.heading("Virtual microphone (output to cable)");
        ui.weak("Pick your virtual cable input (e.g. \"CABLE Input\" from VB-CABLE). Discord/OBS then select the matching cable output as their microphone.");
        device_changed |=
            output_combo(ui, "Virtual output", &self.outputs, &mut self.virtual_index);

        ui.heading("Monitor (headphones / speakers)");
        device_changed |=
            output_combo(ui, "Monitor output", &self.outputs, &mut self.monitor_index);

        if self.virtual_index.is_some() && self.virtual_index == self.monitor_index {
            ui.colored_label(
                egui::Color32::from_rgb(230, 180, 60),
                "⚠ Virtual and monitor use the same device — expect feedback/echo. Pick different devices.",
            );
        }
        ui.separator();
        ui.label(format!(
            "Queue overruns: {} · Playback underruns: {}",
            self.overruns.load(Ordering::Relaxed),
            self.underruns.load(Ordering::Relaxed)
        ));
        ui.collapsing("Audio diagnostics", |ui| {
            ui.label(&self.diagnostics);
            ui.weak("RNNoise runs on a dedicated worker at 48 kHz mono. Soundboard is mixed after denoising. Device-rate conversion is lightweight zero-order hold in this phase.");
        });
        if device_changed {
            self.remember_devices();
            if self.engine_running() {
                self.start_audio();
            }
        }
    }
}

fn output_combo(
    ui: &mut egui::Ui,
    label: &str,
    outputs: &[String],
    selected: &mut Option<usize>,
) -> bool {
    let mut changed = false;
    let text = selected
        .and_then(|i| outputs.get(i))
        .map(String::as_str)
        .unwrap_or("None");
    egui::ComboBox::from_label(label)
        .selected_text(text)
        .show_ui(ui, |ui| {
            if ui.selectable_value(selected, None, "None").changed() {
                changed = true;
            }
            for (i, name) in outputs.iter().enumerate() {
                let display = if looks_like_virtual_cable(name) {
                    format!("🔌 {name}")
                } else {
                    name.clone()
                };
                if ui.selectable_value(selected, Some(i), display).changed() {
                    changed = true;
                }
            }
        });
    changed
}

impl eframe::App for ZeroNoiseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(50));
        self.drain_imports();
        self.save_if_dirty();

        // Drag & drop import.
        let dropped: Vec<PathBuf> = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            self.import_files(dropped);
        }

        // Hotkey assignment capture.
        if let Some(sound_id) = self.assigning_hotkey {
            if let Some(label) = hotkeys::capture_label(ctx) {
                self.assigning_hotkey = None;
                if !label.is_empty() {
                    if let Some(entry) = self.library.sounds.iter_mut().find(|s| s.id == sound_id) {
                        entry.hotkey = Some(label);
                    }
                    self.mark_dirty();
                    self.sync_global_hotkeys();
                }
            }
        } else {
            // In-app hotkeys.
            let bindings: Vec<(u64, String)> = self
                .library
                .sounds
                .iter()
                .filter_map(|s| s.hotkey.clone().map(|h| (s.id, h)))
                .collect();
            for (id, label) in bindings {
                if hotkeys::pressed(ctx, &label) {
                    self.toggle_sound(id);
                }
            }
            // Global hotkeys.
            if let Some(global) = &self.global_hotkeys {
                for id in global.poll() {
                    self.toggle_sound(id);
                }
            }
        }

        if self.stream_error.load(Ordering::Relaxed) {
            self.status = "Audio driver error. Stop, refresh devices, then Start again.".into();
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("ZeroNoise");
                ui.weak("Soundpad + AI noise removal");
                ui.separator();
                if self.engine_running() {
                    if ui.button("■ Stop engine").clicked() {
                        self.stop_audio();
                        self.status = "Engine stopped.".into();
                    }
                    ui.colored_label(egui::Color32::from_rgb(70, 200, 120), "● live");
                } else if ui.button("▶ Start engine").clicked() {
                    self.start_audio();
                }
            });
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Soundboard, "🎛 Soundboard");
                ui.selectable_value(&mut self.tab, Tab::Microphone, "🎙 Microphone");
                ui.selectable_value(&mut self.tab, Tab::Devices, "🔌 Devices & Routing");
            });
            ui.separator();
            match self.tab {
                Tab::Soundboard => self.soundboard_tab(ui),
                Tab::Microphone => self.microphone_tab(ui),
                Tab::Devices => self.devices_tab(ui),
            }
            ui.separator();
            ui.label(&self.status);
        });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.state.settings = self.shared.settings();
        self.state.save(&self.paths);
        persistence::save_library(&self.paths, &self.library);
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 760.0])
            .with_min_inner_size([720.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ZeroNoise",
        options,
        Box::new(|_| Ok(Box::new(ZeroNoiseApp::new()))),
    )
}
