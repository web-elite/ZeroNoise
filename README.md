# ZeroNoise

A cross-platform AI audio workstation for Windows and macOS, built around a low-latency Rust audio engine.

## Phase 1 status — Windows AI processing preview

The Windows preview now includes:
- CPAL input/output device discovery and selection.
- Real-time microphone capture and live output monitoring.
- RNNoise neural noise suppression through the pure-Rust `nnnoiseless` implementation.
- A dedicated inference worker; model inference is kept out of device callbacks.
- Bounded lock-free queues between audio callbacks and the processing worker.
- 48 kHz mono model pipeline with input/output device-rate conversion.
- Live enable/disable of noise suppression and output gain control.
- Input level meter, stream-error reporting, and queue underrun/overrun counters.

**Important:** The current rate converter is a lightweight zero-order-hold implementation intended for this preview, not a high-fidelity studio resampler. RNNoise is the first integrated model; additional model backends are not yet included. The preview routes processed audio to a selected physical output. It does not yet create a Virtual Microphone, include the Soundboard, or provide echo cancellation.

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
