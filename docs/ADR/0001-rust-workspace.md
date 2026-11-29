# ADR 0001: Rust-first application workspace

- **Status:** Accepted
- **Decision:** Application services, audio graph, model orchestration, soundboard, persistence, and shared domain logic are Rust crates in one Cargo workspace.
- **Reason:** Low-latency audio, predictable resource use, code reuse, and a shared core for Windows/macOS.
- **Exception:** OS-mandated integration may use a thin native boundary (Windows driver code in C/C++; macOS HAL/AppKit glue in Swift/Objective-C/C). These components must not absorb product logic.
- **Consequence:** The UI framework is a separate decision gate; the audio engine must remain UI-framework independent.