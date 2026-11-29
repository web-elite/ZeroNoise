# ZeroNoise

A cross-platform AI audio workstation for Windows and macOS, built around a low-latency Rust audio engine.

ZeroNoise combines:
- Real-time AI noise suppression with selectable model backends.
- A virtual microphone output for communication and streaming apps.
- A full soundboard with hotkeys, multi-playback, looping, and per-sound routing.
- A unified mixer, device management, and model manager.

 > **Project status:** Windows preview builds are available. v0.2.0 adds live microphone-to-output monitoring; AI denoising and virtual microphone support are not implemented yet.

## Product principles

1. **Rust-first core:** audio routing, device orchestration, model management, persistence, and application services are Rust.
2. **Real-time safety:** audio callbacks never perform disk/network I/O, model loading, blocking locks, or unbounded allocation.
3. **Platform adapters:** WASAPI and Windows virtual audio integration are isolated from CoreAudio and macOS virtual-device integration.
4. **Model neutrality:** models are loaded through a stable adapter interface; model-specific runtimes never leak into the mixer.
5. **One product, platform-native glass:** shared layout, typography, tokens, and components; native Windows backdrop and native macOS Liquid Glass where supported.
6. **Honest compatibility:** macOS builds are CI-checked and require real Mac hardware for final audio, driver, and visual QA.

## Architecture

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the system design, audio graph, crate layout, model strategy, platform differences, security, and milestones.

## Target platforms

- Windows 11 x64 first; Windows ARM64 can follow after dependency validation.
- macOS Apple Silicon first, then Intel if all selected audio/model runtimes support it.
- Linux is out of scope for the initial product.

## Windows preview

Download the latest tested build from [GitHub Releases](https://github.com/web-elite/ZeroNoise/releases). See the version-specific testing notes in `docs/` before use.

## License

To be decided before the first public release.