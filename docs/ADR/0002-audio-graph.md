# ADR 0002: Real-time audio graph and soundboard routing

- **Status:** Accepted
- **Decision:** The microphone denoiser runs before the soundboard mixer. Soundboard audio is injected after denoising and can be routed independently to the virtual microphone and local monitor.
- **Reason:** A speech denoiser may classify music and effects as unwanted background audio if they are mixed before inference.
- **Real-time constraints:** No blocking I/O, model loading, compressed decoding, unbounded allocation, or blocking mutexes in the render callback.
- **Fallback:** If a model misses its processing deadline, the engine must bypass safely or use a defined fallback rather than building unbounded latency.