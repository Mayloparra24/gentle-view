//! A minimal pure-Win32 window, used by the tests in `tests/desktop.rs` as the
//! app `gentle-view` drives.
//!
//! It deliberately has no UI framework and no code of the target app: the tests
//! exercise the CLI against a real `HWND` created by a process `gentle-view`
//! starts, exactly like it would with an unmodified GPUI binary.
//!
//! The client area is painted with known colors so a screenshot test can look
//! for them: a solid background, a red block in the top-left corner, an amber
//! block in the middle and a green block in the bottom-right corner.
//!
//! Usage: `test_window [--maximized] [--log <path>] [title]`. `--help` prints
//! the usage and exits without opening a window, so the tests can drive the
//! `launch` timeout path.
//!
//! With `--log <path>` the window appends one line per input message it
//! receives, which is how the input tests check what actually arrived:
//!
//! ```text
//! char ñ
//! key vk=80 ctrl=1 shift=1 alt=0
//! mouse down right x=200 y=150
//! mouse up right x=200 y=150
//! mouse move x=200 y=150
//! wheel dy=-360
//! ```

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    windows_main()
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("test_window: this example only builds on Windows");
    ExitCode::FAILURE
}

#[cfg(windows)]
fn windows_main() -> ExitCode {
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG,
        PostQuitMessage, RegisterClassW, SW_SHOW, SW_SHOWMAXIMIZED, ShowWindow, TranslateMessage,
        WINDOW_EX_STYLE, WM_CHAR, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
        WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SIZE, WM_SYSKEYDOWN, WNDCLASSW, WS_OVERLAPPEDWINDOW,
        WS_VISIBLE,
    };
    use windows::core::PCWSTR;

    /// Class name of the test window, shared by every test process.
    const CLASS_NAME: PCWSTR = windows::core::w!("gentle_view_test_window");

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_PAINT => {
                // SAFETY: painting happens on the thread that owns the window,
                // inside the paint cycle `BeginPaint` opens here.
                unsafe { paint(hwnd) };
                LRESULT(0)
            }
            // The client area is fully painted below, so Windows need not erase
            // it first (and must not, or a capture could catch the gap).
            WM_ERASEBKGND => LRESULT(1),
            // Repaint whenever the window changes size, so the painted blocks
            // follow the client area `gentle-view resize` set.
            WM_SIZE => {
                // SAFETY: repainting a window this process owns.
                let _ = unsafe {
                    windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false)
                };
                LRESULT(0)
            }
            WM_CHAR => {
                log_character(wparam.0 as u16);
                LRESULT(0)
            }
            // Alt combinations arrive as `WM_SYSKEYDOWN`, everything else as
            // `WM_KEYDOWN`; both are logged with the modifier state Windows
            // holds when the window receives them.
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                log_key_event(wparam.0 as u16);
                // SAFETY: every other message goes to the default handler, which
                // owns the real behaviour of a bare top-level window.
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
            WM_MOUSEMOVE => {
                let (x, y) = client_point(lparam);
                log_line(&format!("mouse move x={x} y={y}"));
                LRESULT(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
            | WM_MBUTTONUP => {
                let (x, y) = client_point(lparam);
                let (state, button) = match message {
                    WM_LBUTTONDOWN => ("down", "left"),
                    WM_LBUTTONUP => ("up", "left"),
                    WM_RBUTTONDOWN => ("down", "right"),
                    WM_RBUTTONUP => ("up", "right"),
                    WM_MBUTTONDOWN => ("down", "middle"),
                    _ => ("up", "middle"),
                };
                log_line(&format!("mouse {state} {button} x={x} y={y}"));
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                // The high word of `wParam` is a signed distance in wheel delta
                // units: 120 per notch, positive away from the user.
                let delta = ((wparam.0 >> 16) & 0xffff) as u16 as i16;
                log_line(&format!("wheel dy={delta}"));
                LRESULT(0)
            }
            WM_DESTROY => {
                // SAFETY: posting the quit message is the documented way out of
                // the message loop below; it does not depend on the window.
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => {
                // SAFETY: every other message goes to the default handler, which
                // owns the real behaviour of a bare top-level window.
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
        }
    }

    // A GPUI app declares itself DPI aware, so this window does too: that is
    // what makes its client coordinates physical pixels, the same numbers a
    // screenshot of it has and the ones `gentle-view` accepts.
    if let Err(message) = gentle_view::dpi::init() {
        eprintln!("test_window: warning: {message}");
    }

    let mut title = String::from("gentle-view test window");
    let mut maximized = false;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--help" | "-h" => {
                println!("usage: test_window [--maximized] [--log <path>] [title]");
                return ExitCode::SUCCESS;
            }
            "--maximized" => maximized = true,
            "--log" => match arguments.next() {
                Some(path) => {
                    let _ = LOG_PATH.set(std::path::PathBuf::from(path));
                }
                None => {
                    eprintln!("test_window: --log needs a path");
                    return ExitCode::FAILURE;
                }
            },
            other => title = other.to_string(),
        }
    }
    let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();

    // SAFETY: the whole example is a single-threaded win32 message loop; the
    // class, the window and the message struct stay alive for the calls made.
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            eprintln!("test_window: cannot get the module handle");
            return ExitCode::FAILURE;
        };
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: HINSTANCE(instance.0),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            eprintln!("test_window: cannot register the window class");
            return ExitCode::FAILURE;
        }
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS_NAME,
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            800,
            600,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        ) {
            Ok(hwnd) => hwnd,
            Err(error) => {
                eprintln!("test_window: cannot create the window: {error}");
                return ExitCode::FAILURE;
            }
        };
        let _ = ShowWindow(hwnd, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    ExitCode::SUCCESS
}

/// File the window appends one line per received input to, when a test asks for
/// one with `--log`.
#[cfg(windows)]
static LOG_PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// High half of a surrogate pair Windows has not completed yet: a character
/// outside the basic plane (an emoji, for example) arrives as two `WM_CHAR`
/// messages, and the log holds one line per character, not per code unit.
#[cfg(windows)]
static HIGH_SURROGATE: std::sync::Mutex<Option<u16>> = std::sync::Mutex::new(None);

/// Append one line to the log, when the window was started with one.
#[cfg(windows)]
fn log_line(line: &str) {
    use std::io::Write;

    let Some(path) = LOG_PATH.get() else {
        return;
    };
    // Open, append and close per line: the test reads the file while this
    // process keeps running, so nothing may stay in a buffer.
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

/// Log one `WM_CHAR`, joining the two halves of a surrogate pair first.
#[cfg(windows)]
fn log_character(unit: u16) {
    let mut pending = HIGH_SURROGATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let character = if (0xD800..=0xDBFF).contains(&unit) {
        *pending = Some(unit);
        return;
    } else if (0xDC00..=0xDFFF).contains(&unit) {
        let high = pending.take();
        match high.and_then(|high| char::decode_utf16([high, unit]).next()) {
            Some(Ok(character)) => character,
            _ => '\u{FFFD}',
        }
    } else {
        *pending = None;
        char::from_u32(unit as u32).unwrap_or('\u{FFFD}')
    };
    drop(pending);
    log_line(&format!("char {}", escape(character)));
}

/// Log one `WM_KEYDOWN` or `WM_SYSKEYDOWN` with the virtual key and the
/// modifiers Windows reports as held down.
#[cfg(windows)]
fn log_key_event(virtual_key: u16) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};

    let held = |key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY| -> i32 {
        // SAFETY: `GetKeyState` reads the calling thread's key state; no handle
        // and no memory of anyone else is involved.
        (unsafe { GetKeyState(key.0 as i32) } & 0x8000u16 as i16 != 0) as i32
    };
    log_line(&format!(
        "key vk={virtual_key} ctrl={} shift={} alt={}",
        held(VK_CONTROL),
        held(VK_SHIFT),
        held(VK_MENU),
    ));
}

/// A character as one log token: only a character that would break the line is
/// escaped, so a space stays a space after `char `.
#[cfg(windows)]
fn escape(character: char) -> String {
    match character {
        '\r' => "\\r".to_string(),
        '\n' => "\\n".to_string(),
        '\t' => "\\t".to_string(),
        other => other.to_string(),
    }
}

/// The client coordinates a mouse message carries in its `lParam`.
#[cfg(windows)]
fn client_point(lparam: windows::Win32::Foundation::LPARAM) -> (i16, i16) {
    let low = (lparam.0 & 0xffff) as u16;
    let high = ((lparam.0 >> 16) & 0xffff) as u16;
    (low as i16, high as i16)
}

/// Color of the top-left block, in RGB.
#[cfg(windows)]
const TOP_LEFT: (u8, u8, u8) = (255, 0, 0);
/// Color of the block in the middle, in RGB.
#[cfg(windows)]
const MARKER: (u8, u8, u8) = (240, 180, 40);
/// Color of the block in the bottom-right corner, in RGB.
#[cfg(windows)]
const BOTTOM_RIGHT: (u8, u8, u8) = (0, 200, 60);
/// Color of the rest of the client area, in RGB.
#[cfg(windows)]
const BACKGROUND: (u8, u8, u8) = (32, 96, 160);

/// Side of the squares painted in the corners and of the marker block.
#[cfg(windows)]
const BLOCK: i32 = 40;

/// Paint the client area with the colors the screenshot tests look for.
///
/// # Safety
///
/// Must run inside the paint cycle of `hwnd`, on the thread that owns it.
#[cfg(windows)]
unsafe fn paint(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, HGDIOBJ, PAINTSTRUCT,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

    // SAFETY: the caller guarantees this runs in the window's paint cycle.
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut paint);
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);

        let square = |left: i32, top: i32| RECT {
            left,
            top,
            right: (left + BLOCK).min(client.right),
            bottom: (top + BLOCK).min(client.bottom),
        };
        // The middle block is centered, so a test finds it at the middle of the
        // capture whatever the display scaling of the window is.
        let center_x = (client.right - client.left) / 2;
        let center_y = (client.bottom - client.top) / 2;
        for (rect, (red, green, blue)) in [
            (
                RECT {
                    left: 0,
                    top: 0,
                    right: client.right,
                    bottom: client.bottom,
                },
                BACKGROUND,
            ),
            (square(0, 0), TOP_LEFT),
            (square(center_x - BLOCK / 2, center_y - BLOCK / 2), MARKER),
            (
                square(client.right - BLOCK, client.bottom - BLOCK),
                BOTTOM_RIGHT,
            ),
        ] {
            let brush = CreateSolidBrush(COLORREF(
                (red as u32) | (green as u32) << 8 | (blue as u32) << 16,
            ));
            FillRect(hdc, &rect, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }

        let _ = EndPaint(hwnd, &paint);
    }
}
