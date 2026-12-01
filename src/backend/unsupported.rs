//! Fallback backend for every OS other than Windows.
//!
//! It reports that the platform is unsupported instead of failing later with a
//! panic or a confusing Win32 error, so `gentle-view doctor` stays honest on
//! Linux and macOS until those backends exist.

use super::{
    AccessibilityNode, Backend, Capture, CaptureRequest, Error, KeyChord, LaunchRequest,
    LaunchedWindow, Result, Size, WindowGeometry, WindowHandle, WindowInfo,
};

/// Backend used when no platform backend exists for the current OS.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnsupportedBackend;

impl Backend for UnsupportedBackend {
    fn name(&self) -> &'static str {
        std::env::consts::OS
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        unsupported()
    }

    fn find_window(&self, _selector: &str) -> Result<WindowInfo> {
        unsupported()
    }

    fn launch(&self, _request: &LaunchRequest) -> Result<LaunchedWindow> {
        unsupported()
    }

    fn focus(&self, _window: WindowHandle) -> Result<()> {
        unsupported()
    }

    fn resize(&self, _window: WindowHandle, _size: Size) -> Result<WindowGeometry> {
        unsupported()
    }

    fn capture(&self, _request: &CaptureRequest) -> Result<Capture> {
        unsupported()
    }

    fn type_text(&self, _window: WindowHandle, _text: &str) -> Result<()> {
        unsupported()
    }

    fn press_key(&self, _window: WindowHandle, _chord: KeyChord) -> Result<()> {
        unsupported()
    }

    fn click(&self, _window: WindowHandle, _x: i32, _y: i32) -> Result<()> {
        unsupported()
    }

    fn scroll(&self, _window: WindowHandle, _delta_x: i32, _delta_y: i32) -> Result<()> {
        unsupported()
    }

    fn accessibility_tree(&self, _window: WindowHandle) -> Result<AccessibilityNode> {
        unsupported()
    }
}

fn unsupported<T>() -> Result<T> {
    Err(Error::UnsupportedPlatform(std::env::consts::OS))
}
