//! `gentle-view` drives and screenshots any unmodified GPUI desktop app from
//! the outside, so an agent can review the visual changes of a pull request
//! without a human clicking through the app first.
//!
//! This crate is early: [`backend`] defines the OS layer and [`doctor`] reports
//! what works on the current platform. Every backend method still returns
//! [`backend::Error::NotImplemented`]; the Windows commands land in later tasks.

pub mod backend;
pub mod doctor;
