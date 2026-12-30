//! Windows backend: window enumeration, launching, focus, resizing, capture,
//! input and the UI Automation accessibility tree. Every call returns an
//! [`Error`] for anything it cannot do, never a panic.
//!
//! Every number here is a physical pixel: `gentle-view` marks its process
//! per-monitor DPI aware (v2) at start (see [`crate::dpi`]), so a window on a
//! 150% monitor reports the same coordinates a screenshot would have.

use std::ffi::c_void;
use std::mem::size_of;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::{IDirect3DDevice, IDirect3DSurface};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{
    CloseHandle, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, HMODULE, HWND, LPARAM, POINT, RECT,
    SetHandleInformation, TRUE,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice};
use windows::Win32::Graphics::Gdi::ClientToScreen;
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
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetClientRect, GetForegroundWindow, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetForegroundWindow,
    SetWindowPos, ShowWindow,
};
use windows::core::{BOOL, Interface, PWSTR};

use super::windows_accessibility;
use super::windows_input;
use super::{
    AccessibilityTree, Backend, Capability, CapabilityStatus, Capture, CaptureArea, CaptureRequest,
    ClickRequest, DragRequest, Error, Image, InputDelivery, KeyChord, LaunchRequest,
    LaunchedWindow, Point, Rect, Result, ScrollRequest, Size, TreeRequest, WindowGeometry,
    WindowHandle, WindowInfo,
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

/// How long `capture` waits between two looks for a frame.
const CAPTURE_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// How long `capture` keeps collecting frames before it returns the newest one.
/// The first frame of a window can arrive before the window is painted, so a
/// capture is the last frame of this short window, not only the first one.
const CAPTURE_SETTLE: Duration = Duration::from_millis(150);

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
            Capability::WindowListing
            | Capability::Launch
            | Capability::WindowControl
            | Capability::Capture
            | Capability::Input
            | Capability::Accessibility => CapabilityStatus::Implemented,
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
        existing(hwnd, handle)?;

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

    fn capture(&self, request: &CaptureRequest) -> Result<Capture> {
        let hwnd = to_hwnd(request.window);
        let handle = request.window.0;
        // SAFETY: both calls only query the handle.
        unsafe {
            existing(hwnd, handle)?;
            if IsIconic(hwnd).as_bool() {
                return Err(Error::Failed(format!(
                    "window {handle} is minimized: a minimized window has nothing to draw, so \
                     Windows Graphics Capture would return an empty image: restore it with \
                     `gentle-view focus {handle}`"
                )));
            }
        }

        let mut warnings = Vec::new();
        let whole = capture_window(hwnd, handle, request.timeout, &mut warnings)?;
        let image = match request.area {
            CaptureArea::Frame => whole,
            CaptureArea::Client => client_area(hwnd, handle, whole)?,
        };
        Ok(Capture { image, warnings })
    }

    fn type_text(&self, window: WindowHandle, text: &str, delivery: InputDelivery) -> Result<()> {
        windows_input::type_text(self, window, text, delivery)
    }

    fn press_key(
        &self,
        window: WindowHandle,
        chord: KeyChord,
        delivery: InputDelivery,
    ) -> Result<()> {
        windows_input::press_key(Some(self), window, chord, delivery)
    }

    fn press_next_key(
        &self,
        window: WindowHandle,
        chord: KeyChord,
        delivery: InputDelivery,
    ) -> Result<()> {
        windows_input::press_key(None, window, chord, delivery)
    }

    fn click(&self, request: &ClickRequest) -> Result<()> {
        windows_input::click(self, request)
    }

    fn hover(&self, window: WindowHandle, position: Point, delivery: InputDelivery) -> Result<()> {
        windows_input::hover(self, window, position, delivery)
    }

    fn drag(&self, request: &DragRequest) -> Result<()> {
        windows_input::drag(self, request)
    }

    fn scroll(&self, request: &ScrollRequest) -> Result<Point> {
        windows_input::scroll(self, request)
    }

    fn accessibility_tree(&self, request: &TreeRequest) -> Result<AccessibilityTree> {
        windows_accessibility::tree(request)
    }

    fn invoke_element(&self, window: WindowHandle, path: &[usize]) -> Result<()> {
        windows_accessibility::invoke(window, path)
    }

    fn invoke_selected(
        &self,
        request: &TreeRequest,
        selector: &str,
        nth: Option<usize>,
        warn: fn(&[String]),
    ) -> Result<super::AccessibilityNode> {
        windows_accessibility::invoke_selected(request, selector, nth, warn)
    }
}

/// The error every command reports for a window id that no longer exists.
fn missing_window(handle: i64) -> Error {
    Error::Failed(format!(
        "window {handle} does not exist (find the ids with `gentle-view windows`)"
    ))
}

/// Fail with [`missing_window`] unless Windows still knows `hwnd`.
pub(super) fn existing(hwnd: HWND, handle: i64) -> Result<()> {
    // SAFETY: only queries the handle.
    if unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        Ok(())
    } else {
        Err(missing_window(handle))
    }
}

pub(super) fn to_hwnd(handle: WindowHandle) -> HWND {
    HWND(handle.0 as *mut c_void)
}

pub(super) fn from_hwnd(hwnd: HWND) -> WindowHandle {
    WindowHandle(hwnd.0 as i64)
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
pub(super) fn geometry_of(hwnd: HWND) -> Result<WindowGeometry> {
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

/// The window as Windows Graphics Capture composes it, frame included.
///
/// WGC hands back the window content whether or not another window covers it,
/// which is exactly why `gentle-view` uses it here.
fn capture_window(
    hwnd: HWND,
    handle: i64,
    timeout: Duration,
    warnings: &mut Vec<String>,
) -> Result<Image> {
    // SAFETY: every call below works on the handle and the Direct3D device
    // created here, and nothing outlives this function except owned COM
    // pointers, which release their references when they drop.
    unsafe {
        // WinRT needs an apartment on this thread. The CLI already initialized
        // COM for its own calls, so a failure here (including "changed mode")
        // is not a reason to stop.
        let _ = RoInitialize(RO_INIT_MULTITHREADED);

        let (device, context) = create_d3d_device(handle)?;
        let dxgi_device: IDXGIDevice = device.cast().map_err(|error| failed(handle, error))?;
        // The window interop hangs off the `GraphicsCaptureItem` activation
        // factory, not off the DXGI factory.
        let interop: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(|error| failed(handle, error))?;
        let item: GraphicsCaptureItem = interop
            .CreateForWindow(hwnd)
            .map_err(|error| failed(handle, error))?;

        let size = item.Size().map_err(|error| failed(handle, error))?;
        if size.Width <= 0 || size.Height <= 0 {
            return Err(Error::Failed(format!(
                "window {handle} has no drawable area ({}x{}), so there is nothing to capture",
                size.Width, size.Height
            )));
        }

        let render_device: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
            .and_then(|device| device.cast())
            .map_err(|error| failed(handle, error))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &render_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(|error| failed(handle, error))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|error| failed(handle, error))?;

        // Both are best effort: Windows only lets an app hide the cursor and
        // the yellow capture border when it holds the matching capability, so a
        // refusal is reported with the screenshot instead of failing it.
        if let Err(error) = session.SetIsCursorCaptureEnabled(false) {
            warnings.push(format!(
                "Windows kept the mouse cursor in the capture ({error})"
            ));
        }
        if let Err(error) = session.SetIsBorderRequired(false) {
            warnings.push(format!(
                "Windows kept the yellow capture border around the window ({error})"
            ));
        }
        session
            .StartCapture()
            .map_err(|error| failed(handle, error))?;

        let started = Instant::now();
        let deadline = started + timeout;
        let settle = started + CAPTURE_SETTLE;
        let mut newest = None;
        loop {
            if let Ok(frame) = pool.TryGetNextFrame() {
                let surface = frame.Surface().map_err(|error| failed(handle, error))?;
                newest = Some(read_surface(&device, &context, &surface, handle)?);
                let _ = frame.Close();
            }
            let now = Instant::now();
            if now >= deadline || (now >= settle && newest.is_some()) {
                break;
            }
            thread::sleep(CAPTURE_POLL_INTERVAL);
        }
        newest.ok_or_else(|| {
            Error::Failed(format!(
                "window {handle} produced no frame within {}s: Windows Graphics Capture only \
                 draws a window while it is on screen (bring it up with `gentle-view focus {handle}`)",
                timeout.as_secs()
            ))
        })
    }
}

/// A Direct3D 11 device and its immediate context. BGRA support is what lets
/// Windows hand a frame over without a conversion shader.
///
/// # Safety
///
/// Calls into the graphics stack; the returned device keeps its own references.
unsafe fn create_d3d_device(handle: i64) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    // SAFETY: the two out-parameters point at locals that outlive the call.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .map_err(|error| failed(handle, error))?;
    match (device, context) {
        (Some(device), Some(context)) => Ok((device, context)),
        _ => Err(Error::Failed(format!(
            "cannot capture window {handle}: Direct3D returned no device"
        ))),
    }
}

/// Copy one capture frame into RGBA pixels through a staging texture, the only
/// texture kind Windows lets the CPU read.
///
/// # Safety
///
/// `device` and `context` must belong to the same Direct3D device, and
/// `surface` must be a frame of that device.
unsafe fn read_surface(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    surface: &IDirect3DSurface,
    handle: i64,
) -> Result<Image> {
    // SAFETY: the surface comes from a frame of this device, and the buffer read
    // below is bounded by the row pitch and height Windows reports.
    unsafe {
        let access: IDirect3DDxgiInterfaceAccess =
            surface.cast().map_err(|error| failed(handle, error))?;
        let texture: ID3D11Texture2D = access
            .GetInterface()
            .map_err(|error| failed(handle, error))?;

        let mut source = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut source);
        // Same pixels, but readable from the CPU and on a single mip level, so
        // one map call hands over the whole image.
        // A staging texture is private to this process: the shared-resource
        // flags of a capture frame are invalid on it.
        let staging_description = D3D11_TEXTURE2D_DESC {
            MipLevels: 1,
            ArraySize: 1,
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..source
        };
        let mut staging = None;
        device
            .CreateTexture2D(&staging_description, None, Some(&mut staging))
            .map_err(|error| failed(handle, error))?;
        let staging = staging.ok_or_else(|| {
            Error::Failed(format!(
                "cannot capture window {handle}: Direct3D returned no staging texture"
            ))
        })?;

        context.CopyResource(&staging, &texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|error| failed(handle, error))?;
        let pitch = mapped.RowPitch as usize;
        let rows =
            std::slice::from_raw_parts(mapped.pData as *const u8, pitch * source.Height as usize);
        let image = Image::from_bgra_rows(rows, pitch, source.Width, source.Height);
        context.Unmap(&staging, 0);

        image.ok_or_else(|| {
            Error::Failed(format!(
                "cannot capture window {handle}: the frame is {}x{} with a {pitch} byte row",
                source.Width, source.Height
            ))
        })
    }
}

/// Cut the client area out of the whole-window capture.
///
/// GPUI apps draw their own title bar inside the client area, so the captured
/// client area is what a reviewer compares; `--frame` keeps the whole window.
fn client_area(hwnd: HWND, handle: i64, whole: Image) -> Result<Image> {
    let geometry = geometry_of(hwnd)?;
    let client = geometry.client_size;
    if client.width == 0 || client.height == 0 {
        return Err(Error::Failed(format!(
            "window {handle} has an empty client area ({}x{}): nothing to capture",
            client.width, client.height
        )));
    }
    // Some Windows versions already hand back the client area alone.
    if whole.width == client.width && whole.height == client.height {
        return Ok(whole);
    }
    let mut origin = POINT::default();
    // SAFETY: `hwnd` was validated by `geometry_of` above.
    unsafe { ClientToScreen(hwnd, &mut origin) }
        .ok()
        .map_err(|error| failed(handle, error))?;
    // The capture starts where the compositor draws the window, which is the
    // extended frame DWM reports, not the outer rect `GetWindowRect` gives (that
    // one includes borders the user cannot see).
    let (left, top) = composited_origin(hwnd, geometry.bounds);
    Ok(whole.crop(Rect {
        x: origin.x - left,
        y: origin.y - top,
        width: client.width,
        height: client.height,
    }))
}

/// Top-left corner of the window as the compositor draws it, in screen
/// coordinates; `outer` is the fallback when DWM is not running.
fn composited_origin(hwnd: HWND, outer: Rect) -> (i32, i32) {
    let mut frame = RECT::default();
    // SAFETY: the attribute is a `RECT` and `frame` is large enough for it.
    let queried = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut frame).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
    };
    if queried.is_ok() {
        (frame.left, frame.top)
    } else {
        (outer.x, outer.y)
    }
}

/// The error `capture` reports for a failure inside the graphics stack.
fn failed(handle: i64, error: impl std::fmt::Display) -> Error {
    Error::Failed(format!("cannot capture window {handle}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Key, Modifiers, MouseButton, ScrollRequest};

    #[test]
    fn window_and_input_commands_are_reported_as_implemented() {
        let backend = WindowsBackend::new();

        assert_eq!(backend.name(), "windows");
        for capability in Capability::ALL {
            assert_eq!(
                backend.capability_status(capability),
                CapabilityStatus::Implemented,
                "{capability:?} must be reported as implemented"
            );
        }
    }

    #[test]
    fn accessibility_of_a_window_that_does_not_exist_fails_before_reading_anything() {
        let backend = WindowsBackend::new();
        let missing = Error::Failed(
            "window 1 does not exist (find the ids with `gentle-view windows`)".to_string(),
        );

        let request = TreeRequest {
            window: WindowHandle(1),
            depth: 8,
            max_nodes: 2000,
        };
        let tree = backend
            .accessibility_tree(&request)
            .expect_err("window 1 does not exist on a test desktop");
        assert_eq!(tree, missing);

        assert_eq!(
            backend.invoke_element(request.window, &[0]),
            Err(missing.clone())
        );
        let invoked = backend
            .invoke_selected(&request, "button", None, |_| {})
            .expect_err("window 1 does not exist on a test desktop");
        assert_eq!(invoked, missing);
    }

    #[test]
    fn a_tree_that_may_hold_nothing_is_rejected() {
        let backend = WindowsBackend::new();

        let error = backend
            .accessibility_tree(&TreeRequest {
                window: WindowHandle(2),
                depth: 8,
                max_nodes: 0,
            })
            .expect_err("a tree needs at least the window element");

        assert_eq!(
            error,
            Error::Failed(
                "max nodes must be one or more: the tree always holds the window element"
                    .to_string()
            )
        );
    }

    #[test]
    fn input_of_a_window_that_does_not_exist_fails_before_sending_anything() {
        let backend = WindowsBackend::new();
        let window = WindowHandle(1);
        let expected = Error::Failed(
            "window 1 does not exist (find the ids with `gentle-view windows`)".to_string(),
        );

        for delivery in [InputDelivery::Focus, InputDelivery::PostMessage] {
            let errors = [
                backend.type_text(window, "hola", delivery).err(),
                backend
                    .press_key(
                        window,
                        KeyChord {
                            key: Key::Virtual(b'A' as u16),
                            modifiers: Modifiers::default(),
                        },
                        delivery,
                    )
                    .err(),
                backend.hover(window, Point { x: 1, y: 1 }, delivery).err(),
                backend
                    .click(&ClickRequest {
                        window,
                        position: Point { x: 1, y: 1 },
                        button: MouseButton::Left,
                        count: 1,
                        delivery,
                    })
                    .err(),
                backend
                    .drag(&DragRequest {
                        window,
                        from: Point { x: 1, y: 1 },
                        to: Point { x: 2, y: 2 },
                        delivery,
                    })
                    .err(),
                backend
                    .scroll(&ScrollRequest {
                        window,
                        delta_x: 0,
                        delta_y: -3,
                        at: None,
                        delivery,
                    })
                    .err(),
            ];

            for error in errors {
                assert_eq!(
                    error.expect("input to a window that does not exist must fail"),
                    expected,
                    "{delivery} must report the missing window before it sends anything"
                );
            }
        }
    }

    #[test]
    fn capture_of_a_window_that_does_not_exist_is_an_error_not_a_panic() {
        let backend = WindowsBackend::new();

        let error = backend
            .capture(&CaptureRequest {
                window: WindowHandle(1),
                area: CaptureArea::Client,
                timeout: Duration::from_secs(1),
            })
            .expect_err("window 1 does not exist on a test desktop");

        assert_eq!(
            error,
            Error::Failed(
                "window 1 does not exist (find the ids with `gentle-view windows`)".to_string()
            )
        );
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
