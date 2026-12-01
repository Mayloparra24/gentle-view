//! Windows backend: Win32 window handles, Windows Graphics Capture and UI
//! Automation land here in tasks T2-T5.
//!
//! Every method is a stub today: it returns [`Error::NotImplemented`] with the
//! operation it could not perform, never a panic.

use std::path::Path;

use super::{
    AccessibilityNode, Backend, Error, Image, KeyChord, Result, Size, WindowHandle, WindowInfo,
};

/// Win32 implementation of [`Backend`].
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsBackend;

impl WindowsBackend {
    /// Create the Windows backend.
    pub fn new() -> Self {
        Self
    }
}

impl Backend for WindowsBackend {
    fn name(&self) -> &'static str {
        "windows"
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        not_implemented("listing windows")
    }

    fn find_window(&self, _selector: &str) -> Result<WindowInfo> {
        not_implemented("finding a window")
    }

    fn launch(&self, _executable: &Path, _args: &[String]) -> Result<WindowInfo> {
        not_implemented("launching an app")
    }

    fn focus(&self, _window: WindowHandle) -> Result<()> {
        not_implemented("focusing a window")
    }

    fn resize(&self, _window: WindowHandle, _size: Size) -> Result<()> {
        not_implemented("resizing a window")
    }

    fn capture(&self, _window: WindowHandle) -> Result<Image> {
        not_implemented("capturing a window")
    }

    fn type_text(&self, _window: WindowHandle, _text: &str) -> Result<()> {
        not_implemented("typing text")
    }

    fn press_key(&self, _window: WindowHandle, _chord: KeyChord) -> Result<()> {
        not_implemented("pressing a key")
    }

    fn click(&self, _window: WindowHandle, _x: i32, _y: i32) -> Result<()> {
        not_implemented("clicking")
    }

    fn scroll(&self, _window: WindowHandle, _delta_x: i32, _delta_y: i32) -> Result<()> {
        not_implemented("scrolling")
    }

    fn accessibility_tree(&self, _window: WindowHandle) -> Result<AccessibilityNode> {
        not_implemented("reading the accessibility tree")
    }
}

fn not_implemented<T>(operation: &'static str) -> Result<T> {
    Err(Error::NotImplemented(operation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Capability, CapabilityStatus, Modifiers};

    #[test]
    fn every_stub_reports_not_implemented_instead_of_panicking() {
        let backend = WindowsBackend::new();
        let window = WindowHandle(1);
        let chord = KeyChord {
            virtual_key: b'A' as u16,
            modifiers: Modifiers::default(),
        };

        let errors = [
            backend.list_windows().err(),
            backend.find_window("gentle-view").err(),
            backend.launch(Path::new("app.exe"), &[]).err(),
            backend.focus(window).err(),
            backend
                .resize(
                    window,
                    Size {
                        width: 1280,
                        height: 720,
                    },
                )
                .err(),
            backend.capture(window).err(),
            backend.type_text(window, "hola").err(),
            backend.press_key(window, chord).err(),
            backend.click(window, 10, 20).err(),
            backend.scroll(window, 0, -3).err(),
            backend.accessibility_tree(window).err(),
        ];

        assert_eq!(backend.name(), "windows");
        for error in errors {
            let error = error.expect("a stub must fail instead of pretending it worked");
            assert!(
                matches!(error, Error::NotImplemented(_)),
                "a stub must report NotImplemented, got: {error}"
            );
            assert!(
                error.to_string().ends_with("is not implemented yet"),
                "the error must say it is not implemented, got: {error}"
            );
        }

        for capability in Capability::ALL {
            assert_eq!(
                backend.capability_status(capability),
                CapabilityStatus::NotImplementedYet,
                "{capability:?} must be reported as not implemented yet"
            );
        }
    }
}
