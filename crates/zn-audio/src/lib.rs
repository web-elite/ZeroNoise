//! Platform-independent audio graph and real-time processing contracts.
//!
//! Platform capture/output backends and model runtimes will be added behind
//! explicit adapters. Keep blocking work out of real-time render callbacks.
