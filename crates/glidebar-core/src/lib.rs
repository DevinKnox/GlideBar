//! Core platform-independent logic for GlideBar.
//!
//! Cleanly separates:
//! - [`motion`]: Taskbar glide physics and cursor zone classification
//! - [`state`]: Interaction phases, IPC settings encoding, and occlusion z-order policy
//! - [`preferences`]: Persistent `data/settings.json` management
//! - [`desktop_icons`]: Dual-state desktop icon coordinate snapshot store and restore planner
//! - [`distribution`]: Release version, repository constants, and file manifest
//! - [`pe_version`]: Pure-Rust Windows PE `VS_VERSION_INFO` and export table reader
//! - [`updater`]: GitHub Release validation, SHA-256 verification, and atomic rollback install
//! - [`runtime`]: Windhawk portable runtime manifest, NSIS extraction, ABI preflight, atomic backup/rollback, and startup diagnostics
//! - [`icon`]: Procedural high-DPI GlideBar emblem renderer and PNG/ICO encoder

pub mod desktop_icons;
pub mod distribution;
pub mod icon;
pub mod motion;
pub mod pe_version;
pub mod preferences;
pub mod runtime;
pub mod state;
pub mod updater;
