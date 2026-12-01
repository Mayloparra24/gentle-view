//! Windows backend: window enumeration, launching, focus and resizing today.
//! Windows Graphics Capture (T3), input (T4) and UI Automation (T5) land here
//! later and still return [`Error::NotImplemented`], never a panic.
//!
//! Every number here is a physical pixel: `gentle-view` marks its process
//! per-monitor DPI aware (v2) at start (see [`crate::dpi`]), so a window on a
//! 150% monitor reports the same coordinates a screenshot would have.

use std::ffi::c_void;
use std::mem::size_of;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, HWND, LPARAM, RECT, SetHandleInformation, TRUE,
};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetClientRect, GetForegroundWindow, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetForegroundWindow,
    SetWindowPos, ShowWindow,
};
use windows::core::{BOOL, PWSTR};

use super::{
    AccessibilityNode, Backend, Capability, CapabilityStatus, Error, Image, KeyChord,
    LaunchRequest, LaunchedWindow, Rect, Result, Size, WindowGeometry, WindowHandle, WindowInfo,
};

/// How long to wait between two looks for a window while `launch` waits.
const LAUNCH_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// How long `focus` waits for the foreground to actually move: the target
/// thread processes the activation, so the switch is not instant.
const FOREGROUND_DEADLINE: Duration = Duration::from_millis(500);

/// How long `focus` waits between two checks of the foreground window.
const FOREGROUND_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// How often `resize` may correct the outer size before it gives up.
const RESIZE_ATTEMPTS: usize = 4;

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

    fn capability_status(&self, capability: Capability) -> CapabilityStatus {
        match capability {
            Capability::WindowListing | Capability::Launch | Capability::WindowControl => {
                CapabilityStatus::Implemented
            }
            Capability::Capture | Capability::Input | Capability::Accessibility => {
                CapabilityStatus::NotImplementedYet
            }
        }
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        enumerate_windows()
    }

    fn find_window(&self, selector: &str) -> Result<WindowInfo> {
        let selector = selector.trim();
        let windows = enumerate_windows()?;
        if let Ok(handle) = selector.parse::<i64>()
            && let Some(window) = windows.iter().find(|window| window.handle.0 == handle)
        {
            return Ok(window.clone());
        }
        let needle = selector.to_lowercase();
        windows
            .into_iter()
            .find(|window| window.title.to_lowercase().contains(&needle))
            .ok_or_else(|| Error::Failed(format!("no visible window matches \"{selector}\"")))
    }

    fn launch(&self, request: &LaunchRequest) -> Result<LaunchedWindow> {
        // Before anything is created: the app must not keep our own handles
        // alive (see `stop_sharing_standard_handles`).
        stop_sharing_standard_handles();

        let mut command = Command::new(&request.executable);
        command.args(&request.args);
        // The app must outlive this process, so it must not inherit our pipes: a
        // caller that reads our stdout until EOF would wait for the app to exit.
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = command.spawn().map_err(|error| {
            Error::Failed(format!(
                "cannot start {}: {error}",
                request.executable.display()
            ))
        })?;
        let pid = child.id();
        // Dropping a child handle does not stop the process on Windows.
        drop(child);

        let deadline = Instant::now() + request.timeout;
        loop {
            let tree = process_tree(pid);
            if let Some(window) = first_window_of(&tree)? {
                return Ok(LaunchedWindow { pid, window });
            }
            if Instant::now() >= deadline {
                return Err(Error::Failed(format!(
                    "no visible window appeared for {} within {}s",
                    request.executable.display(),
                    request.timeout.as_secs()
                )));
            }
            thread::sleep(LAUNCH_POLL_INTERVAL);
        }
    }

    fn focus(&self, window: WindowHandle) -> Result<()> {
        let hwnd = to_hwnd(window);
        let handle = window.0;
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return Err(Error::Failed(format!(
                "window {handle} does not exist (find the ids with `gentle-view windows`)"
            )));
        }

        // SAFETY: every call below takes the handle this backend just validated
        // and writes only into locals owned here.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if GetForegroundWindow() == hwnd {
                return Ok(());
            }

            // Windows only lets the foreground process take the foreground
            // (ForegroundLockTimeout). Attaching this thread's input state to
            // the foreground thread is the documented workaround for a process
            // that is not in the foreground itself; when Windows still refuses,
            // `focus` says so below instead of claiming success.
            let foreground_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
            let our_thread = GetCurrentThreadId();
            let attached = foreground_thread != 0
                && foreground_thread != our_thread
                && AttachThreadInput(our_thread, foreground_thread, true).as_bool();
            let raised = SetForegroundWindow(hwnd).as_bool();
            let _ = BringWindowToTop(hwnd);
            if attached {
                let _ = AttachThreadInput(our_thread, foreground_thread, false);
            }

            // The switch is cooperative: the target thread handles the
            // activation, so the window is not in the foreground immediately.
            let deadline = Instant::now() + FOREGROUND_DEADLINE;
            loop {
                if GetForegroundWindow() == hwnd {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err(Error::Failed(format!(
                        "Windows kept another window in the foreground instead of window {handle}: \
                         SetForegroundWindow returned {raised} (only the foreground process may \
                         raise a window; click the app once and retry)"
                    )));
                }
                thread::sleep(FOREGROUND_POLL_INTERVAL);
            }
        }
    }

    fn resize(&self, window: WindowHandle, size: Size) -> Result<WindowGeometry> {
        if size.width == 0 || size.height == 0 {
            return Err(Error::Failed(
                "width and height must be greater than zero".to_string(),
            ));
        }
        let hwnd = to_hwnd(window);
        for _ in 0..RESIZE_ATTEMPTS {
            let geometry = geometry_of(hwnd)?;
            if geometry.client_size == size {
                return Ok(geometry);
            }
            // Grow or shrink the outer size by the difference between the
            // requested client area and the one the window has now, so the
            // client area lands on `size` whatever the frame is.
            let frame_width = geometry.bounds.width as i32 - geometry.client_size.width as i32;
            let frame_height = geometry.bounds.height as i32 - geometry.client_size.height as i32;
            // SAFETY: `hwnd` was validated by `geometry_of` above.
            unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    size.width as i32 + frame_width,
                    size.height as i32 + frame_height,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            }
            .map_err(|error| {
                Error::Failed(format!(
                    "cannot resize window {} to {}x{}: {error}",
                    window.0, size.width, size.height
                ))
            })?;
        }

        let geometry = geometry_of(hwnd)?;
        if geometry.client_size == size {
            Ok(geometry)
        } else {
            Err(Error::Failed(format!(
                "window {} kept a {}x{} client area instead of the requested {}x{}",
                window.0,
                geometry.client_size.width,
                geometry.client_size.height,
                size.width,
                size.height
            )))
        }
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

fn to_hwnd(handle: WindowHandle) -> HWND {
    HWND(handle.0 as *mut c_void)
}

/// Keep the app `launch` starts from holding our own standard handles.
///
/// `CreateProcess` copies every inheritable handle of the caller into the new
/// process, and the handles a caller hands this program for its standard output
/// and error are inheritable by construction. The app outlives this program, so
/// a caller that reads our output until it ends — a test harness, a shell
/// pipeline, an agent capturing stdout — would wait until the app exits instead
/// of until `gentle-view` exits. Clearing the inheritance flag is what keeps
/// those handles ours alone; the app gets `NUL` for its standard streams anyway.
fn stop_sharing_standard_handles() {
    for standard in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: the handles belong to this process, and clearing one flag does
        // not invalidate them for our own use.
        if let Ok(handle) = unsafe { GetStdHandle(standard) } {
            let _ = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) };
        }
    }
}

fn from_hwnd(hwnd: HWND) -> WindowHandle {
    WindowHandle(hwnd.0 as i64)
}

/// Every visible, non-cloaked top-level window of the current desktop.
fn enumerate_windows() -> Result<Vec<WindowInfo>> {
    let mut found = Enumeration {
        windows: Vec::new(),
    };
    // SAFETY: `found` outlives the synchronous enumeration, and the callback
    // only writes into it.
    let enumerated =
        unsafe { EnumWindows(Some(collect_window), LPARAM((&raw mut found) as isize)) };
    enumerated.map_err(|error| Error::Failed(format!("cannot enumerate the windows: {error}")))?;
    Ok(found.windows)
}

/// What [`collect_window`] fills while `EnumWindows` runs.
struct Enumeration {
    windows: Vec<WindowInfo>,
}

unsafe extern "system" fn collect_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the `&mut Enumeration` that `enumerate_windows` owns
    // for the whole duration of the synchronous `EnumWindows` call.
    let found = unsafe { &mut *(lparam.0 as *mut Enumeration) };
    // SAFETY: `hwnd` is the window the enumeration handed us.
    if let Some(window) = unsafe { describe_window(hwnd) } {
        found.windows.push(window);
    }
    // Keep enumerating.
    TRUE
}

/// The window as the CLI reports it, or `None` when the user cannot see it.
///
/// # Safety
///
/// `hwnd` must be a handle the caller received from Win32.
unsafe fn describe_window(hwnd: HWND) -> Option<WindowInfo> {
    // SAFETY: every call only queries `hwnd`.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        Some(WindowInfo {
            handle: from_hwnd(hwnd),
            pid,
            process_name: process_name(pid),
            title: window_title(hwnd),
            bounds: Rect {
                x: rect.left,
                y: rect.top,
                width: (rect.right - rect.left).max(0) as u32,
                height: (rect.bottom - rect.top).max(0) as u32,
            },
        })
    }
}

/// Whether Windows cloaked the window: a window of another virtual desktop or a
/// suspended UWP app is "visible" but the user cannot see it.
///
/// # Safety
///
/// `hwnd` must be a handle the caller received from Win32.
unsafe fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: the attribute is a `u32` and `cloaked` is large enough for it.
    let queried = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
    };
    // Without a compositor DWM is unavailable and nothing is cloaked.
    queried.is_ok() && cloaked != 0
}

/// Title of the window, empty when it has none.
///
/// # Safety
///
/// `hwnd` must be a handle the caller received from Win32.
unsafe fn window_title(hwnd: HWND) -> String {
    // SAFETY: both calls only read the title of `hwnd`.
    unsafe {
        let length = GetWindowTextLengthW(hwnd);
        if length <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; length as usize + 1];
        let copied = GetWindowTextW(hwnd, &mut buffer);
        String::from_utf16_lossy(&buffer[..copied.max(0) as usize])
    }
}

/// File name of the executable behind `pid`, empty when Windows does not let us
/// read it (a process of another user or a protected process, for example).
fn process_name(pid: u32) -> String {
    // SAFETY: the handle is closed before returning, and the buffer is large
    // enough for the longest path Windows accepts.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buffer = vec![0u16; 32 * 1024];
        let mut length = buffer.len() as u32;
        let named = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &raw mut length,
        );
        let _ = CloseHandle(process);
        if named.is_err() {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buffer[..length as usize]);
        std::path::Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or(path)
    }
}

/// `pid` together with every process that descends from it.
fn process_tree(root: u32) -> Vec<u32> {
    // SAFETY: the snapshot handle is closed before returning.
    let parents: Vec<(u32, u32)> = unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return vec![root];
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut parents = Vec::new();
        let mut next = Process32FirstW(snapshot, &raw mut entry);
        while next.is_ok() {
            parents.push((entry.th32ProcessID, entry.th32ParentProcessID));
            next = Process32NextW(snapshot, &raw mut entry);
        }
        let _ = CloseHandle(snapshot);
        parents
    };

    let mut tree = vec![root];
    let mut index = 0;
    while index < tree.len() {
        let parent = tree[index];
        for (pid, parent_pid) in &parents {
            if *parent_pid == parent && !tree.contains(pid) {
                tree.push(*pid);
            }
        }
        index += 1;
    }
    tree
}

/// First window the given processes own, preferring one with a title over a
/// helper window an app opens before its real window.
fn first_window_of(pids: &[u32]) -> Result<Option<WindowInfo>> {
    let mut untitled = None;
    for window in enumerate_windows()? {
        if !pids.contains(&window.pid) {
            continue;
        }
        if !window.title.is_empty() {
            return Ok(Some(window));
        }
        untitled.get_or_insert(window);
    }
    Ok(untitled)
}

/// Outer bounds and client size of the window.
fn geometry_of(hwnd: HWND) -> Result<WindowGeometry> {
    let handle = from_hwnd(hwnd).0;
    // SAFETY: both calls only read the geometry of `hwnd`.
    unsafe {
        let mut bounds = RECT::default();
        GetWindowRect(hwnd, &mut bounds)
            .map_err(|error| Error::Failed(format!("cannot read window {handle}: {error}")))?;
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client)
            .map_err(|error| Error::Failed(format!("cannot read window {handle}: {error}")))?;
        Ok(WindowGeometry {
            bounds: Rect {
                x: bounds.left,
                y: bounds.top,
                width: (bounds.right - bounds.left).max(0) as u32,
                height: (bounds.bottom - bounds.top).max(0) as u32,
            },
            client_size: Size {
                width: (client.right - client.left).max(0) as u32,
                height: (client.bottom - client.top).max(0) as u32,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Modifiers;

    #[test]
    fn window_commands_are_reported_as_implemented() {
        let backend = WindowsBackend::new();

        assert_eq!(backend.name(), "windows");
        for capability in [
            Capability::WindowListing,
            Capability::Launch,
            Capability::WindowControl,
        ] {
            assert_eq!(
                backend.capability_status(capability),
                CapabilityStatus::Implemented,
                "{capability:?} must be reported as implemented"
            );
        }
        for capability in [
            Capability::Capture,
            Capability::Input,
            Capability::Accessibility,
        ] {
            assert_eq!(
                backend.capability_status(capability),
                CapabilityStatus::NotImplementedYet,
                "{capability:?} must be reported as not implemented yet"
            );
        }
    }

    #[test]
    fn the_remaining_stubs_report_not_implemented_instead_of_panicking() {
        let backend = WindowsBackend::new();
        let window = WindowHandle(1);
        let chord = KeyChord {
            virtual_key: b'A' as u16,
            modifiers: Modifiers::default(),
        };

        let errors = [
            backend.capture(window).err(),
            backend.type_text(window, "hola").err(),
            backend.press_key(window, chord).err(),
            backend.click(window, 10, 20).err(),
            backend.scroll(window, 0, -3).err(),
            backend.accessibility_tree(window).err(),
        ];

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
    }

    #[test]
    fn a_zero_client_size_is_rejected_before_any_window_call() {
        let backend = WindowsBackend::new();

        let error = backend
            .resize(
                WindowHandle(1),
                Size {
                    width: 0,
                    height: 480,
                },
            )
            .expect_err("a zero width cannot be a client size");

        assert_eq!(
            error,
            Error::Failed("width and height must be greater than zero".to_string())
        );
    }
}
