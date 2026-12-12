//! Core platform-independent logic for GlideBar.
//!
//! Cleanly separates:
//! - [`motion`]: Taskbar glide physics and cursor zone classification
//! - [`state`]: Interaction phases, IPC settings encoding, and occlusion z-order policy
//! - [`preferences`]: Persistent `data/settings.json` management
//! - [`distribution`]: Release version, repository constants, and file manifest
//! - [`pe_version`]: Pure-Rust Windows PE `VS_VERSION_INFO` reader
//! - [`updater`]: GitHub Release validation, SHA-256 verification, and atomic rollback install
//! - [`icon`]: Procedural high-DPI GlideBar emblem renderer and PNG/ICO encoder

pub mod distribution;
pub mod icon;
pub mod motion;
pub mod pe_version;
pub mod preferences;
pub mod state;
pub mod updater;
