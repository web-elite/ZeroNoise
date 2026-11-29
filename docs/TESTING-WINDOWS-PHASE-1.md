# Windows Phase 1 test — v0.3.0

## What is included
- Microphone and output device selection.
- Real-time microphone capture and output playback.
- RNNoise neural noise suppression, enabled by default.
- Dedicated CPU inference worker, outside device callbacks.
- Input and output sample-rate conversion to/from the model's 48 kHz mono format.
- Live denoising enable/disable and output gain (-24 dB to +12 dB).
- Input level meter and audio queue/stream diagnostics.

## Test procedure
1. Extract the ZIP and run `ZeroNoise.exe`.
2. Connect headphones. Select the intended microphone and headphones.
3. Keep headphone volume low, leave AI Noise Suppression enabled, and press **Start AI processing**.
4. Speak normally, then test steady background noise (fan/air conditioning) and keyboard typing. Listen for speech artifacts as well as noise reduction.
5. Toggle AI Noise Suppression off and on while audio is running. Confirm the processed sound changes without restarting.
6. Move Output gain from 0 dB to -6 dB and +3 dB. Confirm the loudness changes smoothly.
7. Test a microphone/output pair that use different sample rates if available.
8. Leave it running for at least 3 minutes. Watch for crackling, dropouts, increasing queue counters, or device errors.
9. Press Stop and confirm playback stops. Refresh devices and start again.

## Known limitations
- RNNoise is the first integrated neural model; DeepFilterNet and Inworld backends are not part of this build.
- The current sample-rate converter is zero-order hold. It is functional for device-rate bridging but is not a high-quality band-limited resampler.
- Mono processing; stereo spatial information is not preserved.
- The first RNNoise frame is discarded to avoid startup artifacts.
- No Virtual Microphone, Soundboard, echo cancellation, persistent settings, or signed installer yet.
- This is a CPU processing preview, not a production low-latency driver.
- Use headphones. Do not monitor through speakers near the microphone.

The application processes microphone audio locally and does not upload or save it.
