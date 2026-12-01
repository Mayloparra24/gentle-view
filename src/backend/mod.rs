//! The OS layer.
//!
//! `gentle-view` never talks to Windows, X11 or macOS directly: every
//! platform-specific operation lives behind [`Backend`], so adding Linux or
//! macOS later is a new module instead of a rewrite of the CLI. The tool works
//! on an unmodified target app, so nothing here asks the app to cooperate.

use std::error;
use std::fmt;
use std::path::Path;

use serde::Serialize;
use serde::Serializer;

#[cfg(not(windows))]
pub mod unsupported;
#[cfg(windows)]
pub mod windows;

/// A rectangle in screen coordinates, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Width and height of a window, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// Native window handle: an `HWND` on Windows, an X11 window id later on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct WindowHandle(pub i64);

/// A top-level window owned by a running process or app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WindowInfo {
    pub handle: WindowHandle,
    pub pid: u32,
    pub title: String,
    pub bounds: Rect,
}

/// A key and the modifiers held with it, addressed by virtual-key code so a
/// shortcut does not depend on the active keyboard layout (Spanish, for
/// example).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyChord {
    pub virtual_key: u16,
    pub modifiers: Modifiers,
}

/// Modifiers held down together with a [`KeyChord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
    pub super_key: bool,
}

/// A captured frame as RGBA8, rows from top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// One node of the accessibility tree the target app exposes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessibilityNode {
    pub role: String,
    pub name: String,
    pub bounds: Rect,
    pub children: Vec<AccessibilityNode>,
}

/// An OS capability `gentle-view doctor` reports on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    WindowListing,
    Launch,
    Capture,
    Input,
    Accessibility,
}

impl Capability {
    /// Every capability, in the order `doctor` prints them.
    pub const ALL: [Capability; 5] = [
        Capability::WindowListing,
        Capability::Launch,
        Capability::Capture,
        Capability::Input,
        Capability::Accessibility,
    ];

    /// Stable machine-readable id, used by `doctor --json`.
    pub fn id(self) -> &'static str {
        match self {
            Capability::WindowListing => "window_listing",
            Capability::Launch => "launch",
            Capability::Capture => "capture",
            Capability::Input => "input",
            Capability::Accessibility => "accessibility",
        }
    }

    /// Human-readable name, used by the plain-text `doctor` output.
    pub fn label(self) -> &'static str {
        match self {
            Capability::WindowListing => "window listing",
            Capability::Launch => "launch",
            Capability::Capture => "capture",
            Capability::Input => "input",
            Capability::Accessibility => "accessibility",
        }
    }
}

impl Serialize for Capability {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

/// Whether a [`Capability`] works on the active backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityStatus {
    /// The backend method exists but still returns [`Error::NotImplemented`].
    NotImplementedYet,
}

impl fmt::Display for CapabilityStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CapabilityStatus::NotImplementedYet => f.write_str("not implemented yet"),
        }
    }
}

/// What can go wrong in the OS layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The backend was asked for an operation it has no implementation for yet.
    NotImplemented(&'static str),
    /// This OS has no backend; only Windows is supported so far.
    UnsupportedPlatform(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotImplemented(operation) => write!(f, "{operation} is not implemented yet"),
            Error::UnsupportedPlatform(platform) => {
                write!(
                    f,
                    "unsupported platform: {platform} (only Windows is supported so far)"
                )
            }
        }
    }
}

impl error::Error for Error {}

/// Result of a backend operation.
pub type Result<T> = std::result::Result<T, Error>;

/// The OS layer: one method per operation the CLI and the future MCP server
/// need. Implementations must return an [`Error`] for anything they cannot do
/// yet, never panic.
pub trait Backend {
    /// Name of the platform backend, for example `windows`.
    fn name(&self) -> &'static str;

    /// Whether one capability works today; `doctor` reports this per capability.
    fn capability_status(&self, _capability: Capability) -> CapabilityStatus {
        CapabilityStatus::NotImplementedYet
    }

    /// Every top-level window the current user can see.
    fn list_windows(&self) -> Result<Vec<WindowInfo>>;

    /// Find one window by title, process name or handle.
    fn find_window(&self, selector: &str) -> Result<WindowInfo>;

    /// Start an executable and return the window it opens.
    fn launch(&self, executable: &Path, args: &[String]) -> Result<WindowInfo>;

    /// Bring a window to the foreground.
    fn focus(&self, window: WindowHandle) -> Result<()>;

    /// Resize a window.
    fn resize(&self, window: WindowHandle, size: Size) -> Result<()>;

    /// Capture a window as an image.
    fn capture(&self, window: WindowHandle) -> Result<Image>;

    /// Type Unicode text into a window.
    fn type_text(&self, window: WindowHandle, text: &str) -> Result<()>;

    /// Press one key or chord.
    fn press_key(&self, window: WindowHandle, chord: KeyChord) -> Result<()>;

    /// Click a point inside a window's client area, in physical pixels.
    fn click(&self, window: WindowHandle, x: i32, y: i32) -> Result<()>;

    /// Scroll inside a window.
    fn scroll(&self, window: WindowHandle, delta_x: i32, delta_y: i32) -> Result<()>;

    /// Read the accessibility tree of a window.
    fn accessibility_tree(&self, window: WindowHandle) -> Result<AccessibilityNode>;
}

/// The backend for the OS this binary runs on.
#[cfg(windows)]
pub fn active() -> Box<dyn Backend> {
    Box::new(windows::WindowsBackend::new())
}

/// The backend for the OS this binary runs on.
#[cfg(not(windows))]
pub fn active() -> Box<dyn Backend> {
    Box::new(unsupported::UnsupportedBackend)
}
