//! `gentle-view` drives and screenshots any unmodified GPUI desktop app from
//! the outside, so an agent can review the visual changes of a pull request
//! without a human clicking through the app first.
//!
//! This crate is early: [`backend`] defines the OS layer, [`dpi`] makes the
//! process report physical pixels, [`encode`] writes a capture as a PNG,
//! [`keys`] parses the chords the `key` command presses and [`doctor`] reports
//! what works on the current platform.

pub mod backend;
pub mod doctor;
pub mod dpi;
pub mod encode;
pub mod keys;
pub mod parse;
