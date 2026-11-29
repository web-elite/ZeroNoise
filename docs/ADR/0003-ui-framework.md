# ADR 0003: Cross-platform UI and native glass

- **Status:** Proposed
- **Decision:** Prototype GPUI first to match the rustyfiles reference and keep UI code Rust-first.
- **Constraint:** Native Windows backdrops and macOS Liquid Glass are platform APIs. Shared layout and design tokens are expected; identical glass rendering is not.
- **Fallback:** If GPUI cannot expose the required macOS native glass and accessibility behavior, use a thin AppKit shell while retaining the shared Rust core and design system.
- **Acceptance tests:** Windows 11 backdrop, macOS Liquid Glass on supported macOS, menus, dialogs, drag-and-drop, hotkeys, accessibility, and device selection.