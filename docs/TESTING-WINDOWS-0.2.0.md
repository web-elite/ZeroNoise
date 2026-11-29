# Windows preview 0.2.0

This preview adds live microphone-to-output monitoring to the device-capture foundation.

## Included
- Input and output device enumeration and selection.
- Live microphone capture with an RMS level meter.
- Direct live playback from the selected microphone to the selected output device.
- A bounded, preallocated mono-frame ring buffer between capture and playback callbacks.
- Silence is emitted on playback underrun; new input frames are dropped if the queue is full.
- Stop and refresh controls.

## Known limitations
- The input and output devices must currently report the same default sample rate. Sample-rate conversion is planned for a later audio-engine milestone.
- Input is downmixed to mono and duplicated to the output channels.
- This is raw monitoring: no AI noise suppression, echo cancellation, gain control, virtual microphone, or soundboard yet.
- Use headphones and start with a low playback volume. Do not monitor through speakers near the microphone; acoustic feedback can become loud.
- This preview is not a production low-latency audio engine.

## Test checklist
1. Extract and launch `ZeroNoise.exe`.
2. Select your normal microphone as Input device.
3. Select your headphones as Output device.
4. Lower headphone volume before starting.
5. Click **Start live monitoring** and speak. You should hear your own voice in the headphones and see the meter move.
6. Confirm the sound stops after clicking **Stop**.
7. Try another input/output pair. If sample rates differ, the app should show a clear message instead of starting.
8. Test for crackling, dropouts, excessive delay, or a stuck stream.
9. Send the exact status text and note whether playback was clean.

The application does not save or transmit microphone audio.