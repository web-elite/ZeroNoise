# Testing ZeroNoise — Soundpad + Microphone phase (Windows)

## Setup: virtual microphone (one-time)

ZeroNoise does not yet ship its own signed virtual-audio driver. Use a
virtual cable (ADR 0004: existing cable for MVP, signed driver later):

1. Install **VB-CABLE** (free, vb-audio.com) or use VoiceMeeter.
2. In ZeroNoise → **Devices & Routing**:
   - Microphone: your real mic.
   - Virtual microphone output: **CABLE Input (VB-Audio Virtual Cable)**.
   - Monitor: your headphones (never the same device as the cable).
3. In Discord/OBS/game: set the microphone to **CABLE Output**.
4. Press **▶ Start engine**. Your denoised voice + soundboard now reach
   the other app; you hear the monitor mix locally.

Use headphones. If monitor and virtual output are the same device the app
warns you — that setup feeds back.

## Soundboard checklist

- [ ] Import sounds (button and drag & drop): wav, mp3, ogg, flac.
- [ ] Play several sounds at once; retrigger restarts a sound.
- [ ] Loop a sound; Stop all fades everything out.
- [ ] Per-sound volume, category, search and category filter.
- [ ] Routing: a sound set to Virtual-only is heard in Discord but not
      locally; Monitor-only is the reverse.
- [ ] Assign a hotkey (e.g. Ctrl+Alt+1), alt-tab into a game/Discord and
      trigger it — global hotkeys work while ZeroNoise is unfocused.
- [ ] Restart the app: library, volumes, routing and hotkeys persist.

## Microphone checklist

- [ ] Presets: Gaming / Streaming / Meeting / Soft-ASMR / Raw.
- [ ] Denoise on/off and strength slider with a fan/keyboard running.
- [ ] Mic gain, low-cut, 5-band EQ (presence 3.5 kHz is the clarity band).
- [ ] Gate threshold: room noise disappears between sentences.
- [ ] Compressor: shout vs whisper levels even out; watch gain reduction.
- [ ] Meters: microphone / virtual / monitor move independently.
- [ ] Monitor off: you stop hearing yourself; Discord still hears you.
- [ ] Echo cancellation (experimental): speakers + mic, Meeting preset.

## Known limitations in this phase

- No bundled signed virtual driver yet — VB-CABLE/VoiceMeeter required.
- Engine is mono 48 kHz; device-rate conversion is zero-order hold
  (preview quality, a proper resampler is planned).
- Echo cancellation is a basic NLMS canceller without delay alignment;
  treat as experimental, headphones remain the reliable fix.
- m4a/AAC import depends on codec support in the decoder and may fail;
  wav/mp3/ogg/flac are the supported set.
- macOS global hotkeys/file dialog compile via the same crates but need
  real-hardware QA; Linux hotkeys are in-app only.
