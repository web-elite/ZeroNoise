//! Sound library, voice scheduling, playback controls, and routing policy.
//!
//! Decode compressed audio on worker threads and feed prebuffered PCM to
//! the audio engine. Never decode files in the real-time render callback.
