//! Soundboard library, decoding, voices and mixing.
//!
//! Files are decoded to 48 kHz mono PCM on import (worker/UI thread, never
//! in a device callback) and mixed into the processed-microphone bus after
//! denoising, per ADR 0002. Each sound routes independently to the virtual
//! microphone and/or the local monitor.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, formats::FormatOptions, io::MediaSourceStream,
    meta::MetadataOptions, probe::Hint,
};
use zn_core::{ENGINE_SAMPLE_RATE, Routing, db_to_linear};

/// Supported import extensions.
pub const SUPPORTED_EXTENSIONS: [&str; 6] = ["wav", "mp3", "ogg", "oga", "flac", "m4a"];

/// One library entry. Audio itself lives in the app data folder; `file_name`
/// is relative to it so the library folder can move as a whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundEntry {
    pub id: u64,
    pub name: String,
    pub file_name: String,
    pub category: String,
    pub volume_db: f32,
    pub loop_playback: bool,
    pub routing: Routing,
    /// Display label such as "Ctrl+Alt+1"; `None` = unbound.
    pub hotkey: Option<String>,
    pub duration_secs: f32,
}

impl SoundEntry {
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.volume_db = self.volume_db.clamp(-48.0, 12.0);
        if self.category.trim().is_empty() {
            self.category = "General".into();
        }
        self
    }
}

/// Persisted soundboard library (JSON in the app config directory).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub next_id: u64,
    pub sounds: Vec<SoundEntry>,
}

impl Library {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .unwrap_or_default()
    }

    /// Atomic-ish save: write temp file, then rename over the target.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        fs::rename(&tmp, path)
    }

    pub fn add(&mut self, mut entry: SoundEntry) -> u64 {
        self.next_id += 1;
        entry.id = self.next_id;
        let id = entry.id;
        self.sounds.push(entry.sanitized());
        id
    }

    pub fn remove(&mut self, id: u64) -> Option<SoundEntry> {
        let pos = self.sounds.iter().position(|s| s.id == id)?;
        Some(self.sounds.remove(pos))
    }

    #[must_use]
    pub fn categories(&self) -> Vec<String> {
        let mut cats: Vec<String> = Vec::new();
        for sound in &self.sounds {
            if !cats.contains(&sound.category) {
                cats.push(sound.category.clone());
            }
        }
        cats.sort();
        cats
    }

    #[must_use]
    pub fn filtered<'a>(&'a self, search: &str, category: Option<&str>) -> Vec<&'a SoundEntry> {
        let needle = search.trim().to_lowercase();
        self.sounds
            .iter()
            .filter(|s| category.is_none_or(|c| s.category == c))
            .filter(|s| needle.is_empty() || s.name.to_lowercase().contains(&needle))
            .collect()
    }
}

/// Decoded, engine-ready audio: 48 kHz mono f32 in [-1, 1].
#[derive(Debug, Clone)]
pub struct DecodedSound {
    pub samples: Arc<Vec<f32>>,
    pub duration_secs: f32,
}

/// Decode wav/mp3/ogg(vorbis)/flac to 48 kHz mono. Runs on import threads.
pub fn decode_file(path: &Path) -> Result<DecodedSound, String> {
    let file = fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("unsupported or corrupt audio file: {e}"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "no audio track found".to_string())?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("no decoder for this codec: {e}"))?;

    let mut mono: Vec<f32> = Vec::new();
    let mut source_rate = ENGINE_SAMPLE_RATE;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(symphonia::core::errors::Error::IoError(_)) => break, // EOF
            Err(e) => return Err(format!("decode error: {e}")),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buffer) => {
                let spec = *buffer.spec();
                source_rate = spec.rate;
                let channels = spec.channels.count().max(1);
                let mut interleaved = SampleBuffer::<f32>::new(buffer.capacity() as u64, spec);
                interleaved.copy_interleaved_ref(buffer);
                for frame in interleaved.samples().chunks(channels) {
                    mono.push(frame.iter().sum::<f32>() / channels as f32);
                }
            }
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("decode error: {e}")),
        }
    }
    if mono.is_empty() {
        return Err("file contained no audio samples".into());
    }
    let samples = zn_audio::resample_mono(&mono, source_rate, ENGINE_SAMPLE_RATE);
    let duration_secs = samples.len() as f32 / ENGINE_SAMPLE_RATE as f32;
    Ok(DecodedSound {
        samples: Arc::new(samples),
        duration_secs,
    })
}

/// Commands from the UI/hotkey layer into the engine worker.
#[derive(Debug, Clone)]
pub enum SoundCommand {
    Play {
        entry: SoundEntry,
        audio: Arc<Vec<f32>>,
    },
    Stop {
        id: u64,
    },
    StopAll,
    /// Live-update volume/routing/loop of a playing voice.
    Update {
        entry: SoundEntry,
    },
}

struct Voice {
    entry: SoundEntry,
    audio: Arc<Vec<f32>>,
    position: usize,
    /// Short fade-in/out to avoid clicks.
    fade: f32,
    stopping: bool,
}

/// Multi-voice mixer owned by the engine worker thread.
#[derive(Default)]
pub struct VoiceMixer {
    voices: HashMap<u64, Voice>,
}

impl VoiceMixer {
    pub fn apply(&mut self, command: SoundCommand) {
        match command {
            SoundCommand::Play { entry, audio } => {
                // Retriggering a sound restarts it (Soundpad behaviour).
                self.voices.insert(
                    entry.id,
                    Voice {
                        entry,
                        audio,
                        position: 0,
                        fade: 0.0,
                        stopping: false,
                    },
                );
            }
            SoundCommand::Stop { id } => {
                if let Some(voice) = self.voices.get_mut(&id) {
                    voice.stopping = true;
                }
            }
            SoundCommand::StopAll => {
                for voice in self.voices.values_mut() {
                    voice.stopping = true;
                }
            }
            SoundCommand::Update { entry } => {
                if let Some(voice) = self.voices.get_mut(&entry.id) {
                    voice.entry = entry;
                }
            }
        }
    }

    #[must_use]
    pub fn playing_ids(&self) -> Vec<u64> {
        self.voices.keys().copied().collect()
    }

    #[must_use]
    pub fn is_playing(&self, id: u64) -> bool {
        self.voices.contains_key(&id)
    }

    /// Mix all voices into the two buses. `virtual_bus` and `monitor_bus`
    /// must have equal length; existing content (the mic) is added to.
    pub fn mix_into(&mut self, virtual_bus: &mut [f32], monitor_bus: &mut [f32], master_db: f32) {
        let master = db_to_linear(master_db);
        let frames = virtual_bus.len().min(monitor_bus.len());
        let mut finished = Vec::new();
        for (id, voice) in &mut self.voices {
            let gain = db_to_linear(voice.entry.volume_db) * master;
            for i in 0..frames {
                if voice.position >= voice.audio.len() {
                    if voice.entry.loop_playback && !voice.audio.is_empty() {
                        voice.position = 0;
                    } else if voice.stopping {
                        // Keep fading out past the end of the clip.
                        voice.fade = (voice.fade - 1.0 / 240.0).max(0.0);
                        continue;
                    } else {
                        break;
                    }
                }
                // ~5 ms fade in/out at 48 kHz.
                let target = if voice.stopping { 0.0 } else { 1.0 };
                voice.fade += (target - voice.fade).clamp(-1.0 / 240.0, 1.0 / 240.0);
                let sample = voice.audio[voice.position] * gain * voice.fade;
                if voice.entry.routing.virtual_mic {
                    virtual_bus[i] += sample;
                }
                if voice.entry.routing.monitor {
                    monitor_bus[i] += sample;
                }
                voice.position += 1;
            }
            let ended = voice.position >= voice.audio.len() && !voice.entry.loop_playback;
            if ended || (voice.stopping && voice.fade <= 0.001) {
                finished.push(*id);
            }
        }
        for id in finished {
            self.voices.remove(&id);
        }
    }
}

/// Copy an imported file into the library folder with a collision-safe name.
pub fn import_copy(source: &Path, library_dir: &Path) -> std::io::Result<PathBuf> {
    fs::create_dir_all(library_dir)?;
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("sound");
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or("wav");
    let mut candidate = library_dir.join(format!("{stem}.{ext}"));
    let mut counter = 2;
    while candidate.exists() {
        candidate = library_dir.join(format!("{stem}-{counter}.{ext}"));
        counter += 1;
    }
    fs::copy(source, &candidate)?;
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, routing: Routing) -> SoundEntry {
        SoundEntry {
            id,
            name: format!("sound-{id}"),
            file_name: format!("{id}.wav"),
            category: "Test".into(),
            volume_db: 0.0,
            loop_playback: false,
            routing,
            hotkey: None,
            duration_secs: 1.0,
        }
    }

    #[test]
    fn library_persistence_round_trip() {
        let dir = std::env::temp_dir().join(format!("zn-lib-test-{}", std::process::id()));
        let path = dir.join("library.json");
        let mut library = Library::default();
        let id = library.add(entry(0, Routing::both()));
        library.save(&path).unwrap();
        let loaded = Library::load(&path);
        assert_eq!(loaded.sounds.len(), 1);
        assert_eq!(loaded.sounds[0].id, id);
        assert_eq!(loaded.categories(), vec!["Test".to_string()]);
        assert_eq!(loaded.filtered("SOUND", None).len(), 1);
        assert_eq!(loaded.filtered("", Some("Nope")).len(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mixer_respects_routing_and_volume() {
        let mut mixer = VoiceMixer::default();
        mixer.apply(SoundCommand::Play {
            entry: entry(1, Routing::virtual_only()),
            audio: Arc::new(vec![0.5; 480]),
        });
        let mut quiet = entry(2, Routing::monitor_only());
        quiet.volume_db = -6.0;
        mixer.apply(SoundCommand::Play {
            entry: quiet,
            audio: Arc::new(vec![0.5; 480]),
        });
        let (mut v, mut m) = (vec![0.0; 480], vec![0.0; 480]);
        mixer.mix_into(&mut v, &mut m, 0.0);
        // After fade-in, virtual bus has full 0.5, monitor only the -6 dB one.
        assert!((v[479] - 0.5).abs() < 0.01, "virtual {}", v[479]);
        assert!((m[479] - 0.25).abs() < 0.02, "monitor {}", m[479]);
        assert!(!mixer.is_playing(1), "finished voice removed");
    }

    #[test]
    fn loop_and_stop_all() {
        let mut mixer = VoiceMixer::default();
        let mut looping = entry(1, Routing::both());
        looping.loop_playback = true;
        mixer.apply(SoundCommand::Play {
            entry: looping,
            audio: Arc::new(vec![0.5; 100]),
        });
        let (mut v, mut m) = (vec![0.0; 480], vec![0.0; 480]);
        mixer.mix_into(&mut v, &mut m, 0.0);
        assert!(mixer.is_playing(1), "loop keeps playing");
        mixer.apply(SoundCommand::StopAll);
        let (mut v2, mut m2) = (vec![0.0; 480], vec![0.0; 480]);
        mixer.mix_into(&mut v2, &mut m2, 0.0);
        assert!(!mixer.is_playing(1), "stop-all fades out and removes");
    }

    #[test]
    fn decode_generated_wav() {
        // Minimal 16-bit PCM WAV, 0.1 s of 440 Hz at 44.1 kHz stereo.
        let dir = std::env::temp_dir().join(format!("zn-wav-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let frames = 4_410usize;
        let mut bytes: Vec<u8> = Vec::new();
        let data_len = (frames * 4) as u32;
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
        bytes.extend_from_slice(&2u16.to_le_bytes()); // stereo
        bytes.extend_from_slice(&44_100u32.to_le_bytes());
        bytes.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            let s = (0.5
                * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 44_100.0).sin()
                * i16::MAX as f32) as i16;
            bytes.extend_from_slice(&s.to_le_bytes());
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        fs::write(&path, bytes).unwrap();
        let decoded = decode_file(&path).unwrap();
        assert!((decoded.duration_secs - 0.1).abs() < 0.01);
        assert_eq!(decoded.samples.len(), 4_800);
        let _ = fs::remove_dir_all(&dir);
    }
}
