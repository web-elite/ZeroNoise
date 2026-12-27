# ZeroNoise

A cross-platform AI audio workstation for Windows and macOS, built around a low-latency Rust audio engine: a Soundpad-style soundboard combined with AI noise removal and a full microphone processing chain.

## Current status — Soundpad + microphone phase

Implemented and unit-tested (DSP/library), pending Windows hardware QA:

**Soundboard**
- Import wav / mp3 / ogg / flac (file dialog or drag & drop); files are copied into the app library and decoded to 48 kHz mono on import threads.
- Grid library with search, categories, play/stop, retrigger, loop, stop-all, per-sound volume.
- Per-sound routing: virtual microphone, local monitor, or both.
- Hotkeys per sound — OS-global on Windows/macOS (works in-game), in-app elsewhere.
- Library + settings persist as JSON in the OS config/data directories.

**Microphone**
- RNNoise neural noise suppression (`nnnoiseless`, pure Rust) with on/off and wet/dry strength.
- Input gain, low-cut, 5-band EQ, noise gate, compressor with gain-reduction meter, master limiter.
- Experimental NLMS echo cancellation using the monitor bus as reference (off by default).
- Presets: Gaming, Streaming, Meeting, Soft/ASMR, Raw.
- Independent virtual-mic and monitor buses with their own volumes and level meters.

**Routing rule (ADR 0002):** the denoiser runs before the soundboard mixer; sounds are injected after denoising so music/effects are never removed as "noise".

**Virtual microphone:** ZeroNoise does not yet bundle a signed virtual-audio driver. Install a virtual cable (e.g. VB-CABLE), select its input as the "Virtual microphone output" in ZeroNoise, and select its output as the microphone in Discord/OBS. See `docs/TESTING-WINDOWS-SOUNDPAD.md`.

**Honest gaps:** mono 48 kHz engine, zero-order-hold device-rate conversion (preview quality), echo cancellation without delay alignment, macOS hardware QA outstanding, signed driver is a later phase.

## Product principles

1. Rust-first core and platform adapters.
2. Device callbacks must not run neural inference, disk/network I/O, or blocking operations.
3. Bounded queues and explicit overflow/underflow diagnostics.
4. Model-neutral adapter boundaries; model-specific code stays outside the mixer.
5. Native platform integration: WASAPI/Windows virtual audio and CoreAudio/macOS virtual audio.
6. macOS hardware audio and driver QA must be performed on real Apple hardware.

## Target platforms

- Windows 11 x64 first.
- macOS Apple Silicon next, with Intel support subject to runtime validation.
- Linux is out of scope for the initial product.

## Build

```sh
cargo build --release -p zn-app
```

## Windows preview

Download the latest build from [GitHub Releases](https://github.com/web-elite/ZeroNoise/releases). Follow the version-specific test notes under `docs/`.

## License

To be decided before the first public release.
