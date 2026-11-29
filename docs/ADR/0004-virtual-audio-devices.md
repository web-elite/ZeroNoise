# ADR 0004: Virtual audio devices

- **Status:** Proposed
- **Decision:** A platform-neutral Rust provider API fronts separate OS implementations.
- **Windows:** Existing virtual cable for MVP; a signed driver based on a supported Windows audio driver model for production.
- **macOS:** CoreAudio for capture/playback; a virtual audio driver/HAL provider or other currently supported Apple mechanism for virtual input.
- **Constraint:** Drivers are not ordinary cross-platform Rust libraries. Keep kernel/system components thin, signed where required, separately packaged, and independently recoverable.
- **Security:** Never instruct users to disable Secure Boot or weaken system security for routine installation.