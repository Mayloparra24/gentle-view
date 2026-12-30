//! Fallback backend for every OS other than Windows.
//!
//! It reports that the platform is unsupported instead of failing later with a
//! panic or a confusing Win32 error, so `gentle-view doctor` stays honest on
//! Linux and macOS until those backends exist.

use super::{
    AccessibilityTree, Backend, Capture, CaptureRequest, ClickRequest, DragRequest, Error,
    InputDelivery, KeyChord, LaunchRequest, LaunchedWindow, Point, Result, ScrollRequest, Size,
    TreeRequest, WindowGeometry, WindowHandle, WindowInfo,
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

    fn type_text(
        &self,
        _window: WindowHandle,
        _text: &str,
        _delivery: InputDelivery,
    ) -> Result<()> {
        unsupported()
    }

    fn press_key(
        &self,
        _window: WindowHandle,
        _chord: KeyChord,
        _delivery: InputDelivery,
    ) -> Result<()> {
        unsupported()
    }

    fn click(&self, _request: &ClickRequest) -> Result<()> {
        unsupported()
    }

    fn hover(
        &self,
        _window: WindowHandle,
        _position: Point,
        _delivery: InputDelivery,
    ) -> Result<()> {
        unsupported()
    }

    fn drag(&self, _request: &DragRequest) -> Result<()> {
        unsupported()
    }

    fn scroll(&self, _request: &ScrollRequest) -> Result<Point> {
        unsupported()
    }

    fn accessibility_tree(&self, _request: &TreeRequest) -> Result<AccessibilityTree> {
        unsupported()
    }

    fn invoke_element(&self, _window: WindowHandle, _path: &[usize]) -> Result<()> {
        unsupported()
    }

    fn invoke_selected(
        &self,
        _request: &TreeRequest,
        selector: &str,
        _nth: Option<usize>,
        _warn: fn(&[String]),
    ) -> Result<super::AccessibilityNode> {
        crate::select::parse_selector(selector).map_err(Error::Failed)?;
        unsupported()
    }
}

fn unsupported<T>() -> Result<T> {
    Err(Error::UnsupportedPlatform(std::env::consts::OS))
}
