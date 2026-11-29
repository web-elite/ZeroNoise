# ZeroNoise — Architecture

**Status:** Proposed architecture / initial project baseline  
**Platforms:** Windows 11 first, macOS second  
**Implementation language:** Rust for the application, shared core, audio engine, model orchestration, and services.

## 1. Product scope

ZeroNoise is one desktop application with four cooperating subsystems:

1. **AI Noise Suppression** — selectable real-time speech enhancement models.
2. **Virtual Microphone** — exposes the processed mix to Discord, OBS, games, browsers, and other apps.
3. **Full Soundboard** — library, hotkeys, multi-playback, loops, categories, per-sound gain, and routing.
4. **Audio Control Center** — devices, levels, monitoring, latency, model selection, diagnostics, and profiles.

The product must remain useful when no AI model is installed: the microphone can pass through cleanly, and the soundboard/mixer can still work.

## 2. High-level architecture

```text
                         ZERO NOISE DESKTOP
                  ┌─────────────────────────────┐
                  │ UI: shared design system    │
                  │ Dashboard / Soundboard      │
                  │ Models / Devices / Settings │
                  └──────────────┬──────────────┘
                                 │ commands / events
                  ┌──────────────▼──────────────┐
                  │ Application Services        │
                  │ profiles · settings · IPC   │
                  │ model manager · permissions │
                  └──────────────┬──────────────┘
                                 │
                  ┌──────────────▼──────────────┐
                  │ Rust Audio Engine           │
                  │ graph · clock · mixer       │
                  │ resampler · limiter         │
                  └───────┬─────────────┬───────┘
                          │             │
                ┌─────────▼──────┐  ┌───▼────────────┐
                │ Mic pipeline   │  │ Soundboard     │
                │ capture        │  │ file decode    │
                │ channel map    │  │ voices/hotkeys │
                │ resample       │  │ loop/gain      │
                │ AI suppression │  └───┬────────────┘
                └─────────┬──────┘      │
                          └──────┬──────┘
                                 ▼
                         Post-DSP Mixer
                                 │
                     limiter / output format
                                 │
                ┌────────────────┴────────────────┐
                ▼                                 ▼
       Virtual microphone                    Monitor output
       (OS audio device)                    (headphones/speakers)
```

### Critical routing rule

The Soundboard is mixed **after** the microphone's AI suppression stage. Otherwise, music and sound effects played through the soundboard may be classified as background noise and removed by the denoiser.

Provide independent routing controls:
- **Send to Virtual Mic** — include the sound in Discord/OBS/game input.
- **Monitor locally** — play it through selected headphones/speakers.
- Both, either, or neither per sound and per profile.

The monitor path must not feed back into microphone capture. Use endpoint selection, loopback protection, and clear feedback warnings.

## 3. Audio engine design

The audio engine is a standalone Rust subsystem. UI state must never own or execute the real-time audio graph.

### 3.1 Real-time rules

The real-time callback / render loop must:
- Never allocate or free heap memory.
- Never perform file, network, database, or logging I/O.
- Never load/unload a model or decode an audio file.
- Never wait on a mutex, async task, or unbounded channel.
- Use preallocated buffers, bounded queues, atomics, and lock-free or wait-free handoff where justified.
- Detect underruns/overruns and publish counters outside the callback.
- Have a deterministic fallback to dry microphone passthrough if an effect worker misses its deadline.

File decoding, model loading, resampling setup, and device enumeration run on worker threads. Keep audio blocks fixed-size internally and adapt to device callback sizes at the platform edge.

### 3.2 Signal graph

1. Capture selected physical microphone.
2. Convert channel layout and sample rate to the engine's canonical format.
3. Apply input gain and optional high-pass / basic DSP.
4. Run exactly one selected real-time denoiser by default.
5. Apply post-denoiser mic controls (gain, optional compressor).
6. Mix soundboard voices into the processed microphone bus.
7. Apply master limiter and output format conversion.
8. Send to virtual microphone and optional monitor bus.

Recommended initial internal format: float32, mono for the speech model path, with a configurable engine rate selected from the chosen backend/device constraints. Do not hard-code 48 kHz across every device; negotiate device formats and resample at boundaries. The Inworld real-time model's documented input requirement is 48 kHz mono, so its adapter must convert to that format.

### 3.3 Latency and buffering

Expose a latency panel with:
- Input device buffer / period.
- Resampler delay.
- Model look-ahead and measured inference time.
- Mixer/output buffering.
- Estimated end-to-end latency and underrun count.

Use small bounded ring buffers and benchmark block sizes on real hardware. Do not promise a fixed latency until measured on each supported backend. If the denoiser cannot meet real-time deadlines, offer a lower-cost model or bypass mode rather than silently accumulating delay.

### 3.4 Monitoring

Monitoring is a separate bus with its own device, gain, mute, and optional latency compensation. The app must prevent accidental acoustic/electrical feedback and should show a warning when the selected monitor endpoint is also the capture source.

## 4. Model system

### 4.1 Stable adapter contract

Define a Rust trait boundary conceptually equivalent to:

- `ModelDescriptor`: id, version, license, source, supported platforms, supported sample rates, channel count, realtime capability, memory estimate.
- `ModelInstaller`: download, resume, verify SHA-256, unpack, validate, remove.
- `ModelBackend`: initialize, warm-up, process audio block, reset stream, shutdown, report runtime metrics.
- `ModelFactory`: detect whether a model/runtime can run on the current machine and create the backend.

The audio engine only sees the adapter contract. It must not know whether a model uses ONNX Runtime, a native Rust implementation, a C/C++ runtime, or a separately supervised worker.

### 4.2 Initial model catalog

- **Inworld Voice Isolator Realtime** — primary quality candidate for streaming. Its adapter must honor its 48 kHz mono input and look-ahead behavior. Validate CPU performance and distribution requirements before making it the default.
- **DeepFilterNet** — candidate for efficient real-time suppression; verify the exact Rust crate/runtime, model license, and current platform support before integration.
- **RNNoise** — lightweight fallback candidate; use a maintained native/Rust binding and verify licensing and quality on speech/music/noise test sets.
- **Inworld offline model** — optional offline/file processing mode, not the live microphone path.

Do not assume every model has a supported ONNX export. Each adapter must use a verified runtime path. If a model requires Python or an unsupported runtime, treat that as a separately supervised optional backend, not as part of the real-time callback. Prefer native inference for the shipping product.

### 4.3 Model Center

- Catalog with model name, version, description, license, download size, and supported platforms.
- Download / pause / resume / retry / remove.
- SHA-256 verification and safe extraction.
- Model compatibility checks before activation.
- Hardware-aware recommendation based on actual benchmark, not GPU brand alone.
- One active denoiser at a time by default; model switching occurs outside the audio callback with a short controlled transition.
- Optional A/B sample test and benchmark mode.
- Store model files separately from app binaries; never execute downloaded model packages as code.

### 4.4 Hardware policy

CPU is a first-class inference path. CUDA support is optional for compatible NVIDIA hardware. Apple acceleration is a separate backend when supported by the selected runtime. Do not promise AMD GPU acceleration until a tested runtime path exists. Always retain a CPU fallback and expose measured CPU load, memory, and processing time.

## 5. Soundboard

### Required capabilities

- Import WAV, MP3, FLAC, and OGG (codec support depends on selected decoder).
- Searchable library, categories, tags, favorites, and recently played.
- Multiple simultaneous sounds with a configurable voice limit.
- Per-sound gain, master gain, pan where meaningful, loop, stop, fade-in, fade-out.
- Global Stop All and per-sound stop.
- Global and per-sound hotkeys; conflict detection and editable bindings.
- Push-to-play and toggle/hold behavior.
- Per-sound routing: virtual mic, local monitor, both, or muted.
- Drag-and-drop import and a compact always-on-top mode as a later milestone.
- Optional trim and preview; destructive editing is out of scope initially.

Decode audio into prebuffered PCM before playback. Do not decode compressed formats inside the real-time callback.

## 6. Virtual microphone and platform boundary

Virtual audio devices are OS-level components; they are not safely or reliably implemented as ordinary user-mode Rust code alone.

### Windows

- **MVP:** support an existing virtual cable/device as a selectable output route, with guided setup and device detection.
- **Production:** ship a signed Windows virtual audio driver based on a supported Windows audio driver model (for example, a SYSVAD-derived implementation after technical validation). The kernel/driver component may require C/C++ and the Windows Driver Kit; the rest of the product remains Rust.
- Driver installation, update, rollback, signing, and uninstall must be handled separately from the desktop app.
- Never require disabling Secure Boot or permanently weakening Windows security for normal users.

### macOS

- Use CoreAudio for capture and playback.
- A virtual input requires a macOS virtual audio driver / HAL AudioServerPlugIn or another currently supported Apple-approved mechanism. This platform component may require Swift/C/Objective-C glue; keep it thin and communicate with the Rust engine through a documented boundary.
- Sign and notarize the app and any system extension/driver components as required by the chosen implementation.
- Validate permissions, installation, removal, sleep/wake, device switching, and upgrades on real macOS hardware.

### Shared abstraction

Expose a platform-neutral `VirtualDeviceProvider` interface to the app. Windows and macOS implementations own installation state, device discovery, health checks, and user-facing recovery instructions. Do not pretend the two operating systems share one binary driver.

## 7. UI and visual system

### Design direction

Use rustyfiles as a reference for density, window composition, responsiveness, typography, and refined native desktop behavior — not as a codebase to copy.

Suggested navigation:
- **Dashboard** — current mic, active model, input/output meters, latency, quick enable.
- **Soundboard** — library, categories, playback controls, hotkey editor.
- **AI Models** — catalog, install status, benchmark, active model.
- **Audio Devices** — input/output/virtual device selection and routing.
- **Mixer** — mic, soundboard, monitor, and master buses.
- **Settings** — appearance, startup, shortcuts, profiles, diagnostics.

### Cross-platform rendering strategy

Keep one shared design system:
- tokens for colors, spacing, radii, typography, elevation, motion;
- shared view models and navigation/state logic;
- shared component behavior and accessibility;
- platform-specific window chrome, backdrop, menus, permissions, and device dialogs.

Windows: use native Windows 11 backdrop APIs (Mica/Acrylic/appropriate system backdrop) with a custom translucent surface where supported.

macOS: use native Liquid Glass APIs on supported macOS versions, with a material fallback on older supported versions.

The result should feel like the same product on both platforms, but the exact glass blur/refraction is platform-native and will differ. Avoid promising pixel-identical rendering.

### UI framework decision gate

Prototype GPUI first because it matches the rustyfiles reference and keeps UI logic in Rust. Before committing to it, run a small cross-platform spike covering:
- Windows window/backdrop and custom controls.
- macOS window/backdrop integration and accessibility.
- menus, file dialogs, global hotkeys, drag-and-drop, and audio device selection.

If GPUI cannot deliver native macOS Liquid Glass cleanly, use a thin AppKit shell for macOS while preserving the Rust core, shared design tokens, and shared application services. Do not force a webview solely to obtain blur.

## 8. Proposed repository / Cargo workspace

```text
ZeroNoise/
├── Cargo.toml
├── rust-toolchain.toml
├── README.md
├── LICENSE
├── .gitignore
├── .github/
│   └── workflows/
│       ├── ci-windows.yml
│       └── ci-macos.yml
├── docs/
│   ├── ARCHITECTURE.md
│   ├── AUDIO-ENGINE.md
│   ├── MODEL-RUNTIME.md
│   ├── PLATFORM-DRIVERS.md
│   ├── UI-DESIGN.md
│   └── ADR/
│       ├── 0001-rust-workspace.md
│       ├── 0002-audio-graph.md
│       ├── 0003-ui-framework.md
│       └── 0004-virtual-audio-devices.md
├── assets/
│   ├── branding/
│   ├── icons/
│   └── sounds/
├── crates/
│   ├── zn-app/                 # application entry point and lifecycle
│   ├── zn-ui/                  # GPUI views, navigation, shared components
│   ├── zn-design/              # design tokens, themes, icons
│   ├── zn-core/                # domain types, events, errors
│   ├── zn-audio/               # graph, mixer, clocks, buffers, routing
│   ├── zn-audio-codec/         # decode/import and resample adapters
│   ├── zn-audio-win/           # WASAPI and Windows device integration
│   ├── zn-audio-mac/           # CoreAudio integration
│   ├── zn-virtual-device/      # platform-neutral virtual device contract
│   ├── zn-virtual-win/         # Windows driver installer/provider
│   ├── zn-virtual-mac/         # macOS HAL/provider bridge
│   ├── zn-models/              # model registry and adapter contract
│   ├── zn-model-inworld/       # Inworld adapter
│   ├── zn-model-deepfilter/    # DeepFilterNet adapter
│   ├── zn-model-rnnoise/       # RNNoise adapter
│   ├── zn-soundboard/          # library, voices, playback scheduling
│   ├── zn-hotkeys/             # global hotkeys and conflict management
│   ├── zn-settings/            # config, profiles, SQLite persistence
│   ├── zn-updater/             # signed update metadata and update flow
│   └── zn-diagnostics/         # metrics, logs, support bundle
├── platform/
│   ├── windows/
│   │   ├── driver/
│   │   ├── installer/
│   │   └── resources/
│   └── macos/
│       ├── virtual-device/
│       ├── app-shell/           # only if GPUI native glass spike fails
│       └── entitlements/
├── models/
│   └── catalog.toml             # metadata only; weights downloaded separately
├── scripts/
│   ├── dev-windows.ps1
│   └── package-macos.sh
└── tests/
    ├── fixtures/
    ├── audio-quality/
    └── latency/
```

Crates should be added incrementally. Avoid creating empty crates for every planned feature in the first commit; start with the app, core, audio, platform audio, models, soundboard, settings, and UI boundaries, then split when code ownership becomes real.

## 9. Data and security

- SQLite stores settings, device preferences, sound metadata, hotkeys, and profiles.
- Sound files and model weights live in app-managed user data directories, not inside the database.
- Model downloads use HTTPS, SHA-256 verification, atomic rename, and a pinned catalog/release manifest.
- Do not run downloaded model content as executable code.
- Logs must not capture microphone audio. Diagnostics contain device metadata and performance counters only unless the user explicitly exports a test recording.
- Use least privilege; request microphone and accessibility/global-hotkey permissions only when needed.
- Protect driver installation and update paths with signatures and clear rollback behavior.

## 10. Testing and macOS constraint

The primary developer machine is Windows. That is sufficient for most Rust core and Windows audio work, but not enough to claim macOS support.

Required CI:
- Windows x64: formatting, clippy, unit tests, UI compile, packaging smoke test.
- macOS Apple Silicon runner: formatting, clippy, unit tests, compile, app bundle smoke test.
- Cross-platform tests for DSP, model adapters, soundboard scheduling, settings migrations, and audio graph behavior.

Required manual macOS QA before a release:
- microphone permissions and device changes;
- virtual device install/uninstall and signing;
- sleep/wake and sample-rate changes;
- monitoring and feedback prevention;
- actual latency and audio quality;
- Liquid Glass appearance on supported macOS versions.

Until a real Mac test pass exists, mark macOS as **build/CI verified, hardware testing pending** — never fully supported.

## 11. Delivery milestones

### M0 — Architecture and UI spike
- Lock the product identity and design tokens.
- Validate GPUI on Windows and macOS.
- Prototype native backdrop integration on both systems.
- Decide model runtime feasibility per candidate.

### M1 — Windows audio foundation
- Capture microphone through WASAPI.
- Device selection and stable audio graph.
- Dry passthrough and monitor bus.
- Latency/underrun diagnostics.

### M2 — Noise suppression
- Integrate one real-time model adapter end-to-end.
- Add model manager, checksum verification, fallback bypass.
- Benchmark on low/mid/high hardware.

### M3 — Mixer and Soundboard
- Multi-voice playback, decode workers, hotkeys.
- Post-denoiser mixing and independent monitor routing.
- Virtual mic MVP using an existing virtual cable.

### M4 — Windows production
- Driver prototype, signing and installer strategy.
- Profiles, polished UI, recovery, update pipeline.
- Windows release candidate.

### M5 — macOS
- CoreAudio capture/playback.
- Virtual device provider and native integration.
- Native Liquid Glass shell/backdrop.
- Hardware validation on a real Mac before public support.

### M6 — Hardening
- Stress, latency, audio-quality, crash recovery, security, and installer tests.
- Documentation, license audit, release automation.

## 12. Explicit non-goals for the first release

- Building a DAW or full audio editor.
- Training foundation audio models.
- Shipping an unsigned custom kernel driver.
- Guaranteeing GPU acceleration on every vendor.
- Claiming macOS support based only on cross-compilation.
- Running multiple heavy denoisers in series by default.
