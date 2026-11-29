# Windows preview 0.1.0

This first installable preview validates Windows audio-device enumeration and microphone capture.

## Included
- Native Windows x64 desktop window.
- Enumerates input and output devices.
- Selects an input device and starts/stops a CPAL capture stream.
- Displays an RMS input-level meter.

## Not included yet
- Audio passthrough/monitor routing.
- Virtual microphone driver.
- AI noise suppression.
- Soundboard.

## Test checklist
1. Launch ZeroNoise.exe.
2. Confirm your microphone and playback devices appear.
3. Select the microphone you actually use.
4. Click **Start monitoring** and speak at normal volume.
5. Confirm the level meter reacts; test silence and normal speech.
6. Click **Stop**, switch input device, then refresh and test again.
7. Send the exact Windows version, selected device names, and any error text.

The app captures microphone samples for level measurement only; it does not save or transmit audio.
