//! A minimal pure-Win32 window, used by the tests in `tests/desktop.rs` as the
//! app `gentle-view` drives.
//!
//! It deliberately has no UI framework and no code of the target app: the tests
//! exercise the CLI against a real `HWND` created by a process `gentle-view`
//! starts, exactly like it would with an unmodified GPUI binary.
//!
//! Usage: `test_window [title]`. `--help` prints the usage and exits without
//! opening a window, so the tests can drive the `launch` timeout path.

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
        PostQuitMessage, RegisterClassW, SW_SHOW, ShowWindow, TranslateMessage, WINDOW_EX_STYLE,
        WM_DESTROY, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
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
        if message == WM_DESTROY {
            // SAFETY: posting the quit message is the documented way out of the
            // message loop below; it does not depend on the window.
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        // SAFETY: every other message goes to the default handler, which owns
        // the real behaviour of a bare top-level window.
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    let title = match std::env::args().nth(1) {
        Some(argument) if argument == "--help" || argument == "-h" => {
            println!("usage: test_window [title]");
            return ExitCode::SUCCESS;
        }
        Some(argument) => argument,
        None => String::from("gentle-view test window"),
    };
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
        let _ = ShowWindow(hwnd, SW_SHOW);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    ExitCode::SUCCESS
}
