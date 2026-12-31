use gentle_view::backend::{
    AccessibilityNode, Backend, ClickRequest, InputDelivery, MouseButton, Point, WindowHandle,
};
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ClientToScreen,
    UI::{
        Input::KeyboardAndMouse::{
            GetLastInputInfo, INPUT, INPUT_0, INPUT_MOUSE, IsWindowEnabled, LASTINPUTINFO,
            MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
            MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput,
        },
        WindowsAndMessaging::{
            GA_ROOT, GUITHREADINFO, GetAncestor, GetClassNameW, GetClientRect, GetClipCursor,
            GetDlgItem, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics, GetWindowRect,
            GetWindowThreadProcessId, IsChild, IsIconic, IsWindowVisible, SM_CXVIRTUALSCREEN,
            SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WindowFromPoint,
        },
    },
};

#[derive(PartialEq)]
pub(super) struct Button {
    child: HWND,
    position: Point,
    screen: Point,
    shared: Option<(HWND, u32, Point)>,
}

pub(super) fn owner(window: WindowHandle) -> Result<(u32, u32), String> {
    let hwnd = HWND(window.0 as _);
    let mut pid = 0;
    // SAFETY: these queries write only the local process id.
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if thread == 0 || GetAncestor(hwnd, GA_ROOT) != hwnd || IsIconic(hwnd).as_bool() {
            return Err("need a live, restored top-level window".into());
        }
        Ok((thread, pid))
    }
}

pub(super) fn inspect(
    window: WindowHandle,
    node: &AccessibilityNode,
    shared: bool,
) -> Result<Button, String> {
    let unsupported = "need an enabled, visible native Button with a numeric control id";
    let id = node.automation_id.parse::<i32>().map_err(|_| unsupported)?;
    if id <= 0 || node.role != "Button" || !node.enabled || node.offscreen {
        return Err(unsupported.into());
    }
    let parent = HWND(window.0 as _);
    let (thread, _) = owner(window)?;
    let mut class = [0; 32];
    let mut origin = POINT::default();
    let mut bounds = RECT::default();
    let mut client = RECT::default();
    // SAFETY: read-only HWND queries, with correctly sized local output buffers.
    unsafe {
        let child = GetDlgItem(Some(parent), id).map_err(|_| unsupported)?;
        let len = GetClassNameW(child, &mut class);
        if !String::from_utf16_lossy(&class[..len as usize]).eq_ignore_ascii_case("Button")
            || GetWindowThreadProcessId(child, None) != thread
            || !IsWindowEnabled(parent).as_bool()
            || !IsWindowEnabled(child).as_bool()
            || !IsWindowVisible(child).as_bool()
            || !ClientToScreen(parent, &mut origin).as_bool()
            || GetClientRect(parent, &mut client).is_err()
            || GetWindowRect(child, &mut bounds).is_err()
        {
            return Err(unsupported.into());
        }
        let b = node.bounds;
        if b.x < 0
            || b.y < 0
            || b.width == 0
            || b.height == 0
            || b.x.saturating_add_unsigned(b.width) > client.right
            || b.y.saturating_add_unsigned(b.height) > client.bottom
            || bounds.left != origin.x + b.x
            || bounds.top != origin.y + b.y
            || bounds.right - bounds.left != b.width as i32
            || bounds.bottom - bounds.top != b.height as i32
        {
            return Err("native button does not match client bounds".into());
        }
        let position = Point {
            x: b.width as i32 / 2,
            y: b.height as i32 / 2,
        };
        let screen = Point {
            x: bounds.left + position.x,
            y: bounds.top + position.y,
        };
        let shared = if shared {
            let absolute = |pixel: i32, origin: i32, span: i32| {
                if !(1..=65536).contains(&span) || !(0..span).contains(&(pixel - origin)) {
                    return Err("unsupported virtual screen".to_string());
                }
                Ok((((pixel - origin) as i64 * 65536 + 32768) / span as i64) as i32)
            };
            let x = absolute(
                screen.x,
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
            )?;
            let y = absolute(
                screen.y,
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )?;
            let mut info = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            let mut input = LASTINPUTINFO {
                cbSize: size_of::<LASTINPUTINFO>() as u32,
                ..Default::default()
            };
            let mut clip = RECT::default();
            if GetGUIThreadInfo(thread, &mut info).is_err()
                || !info.hwndCapture.is_invalid()
                || !(info.hwndFocus == parent || IsChild(parent, info.hwndFocus).as_bool())
                || GetClipCursor(&mut clip).is_err()
                || screen.x < clip.left
                || screen.x >= clip.right
                || screen.y < clip.top
                || screen.y >= clip.bottom
                || WindowFromPoint(POINT {
                    x: screen.x,
                    y: screen.y,
                }) != child
                || GetForegroundWindow() != parent
                || !GetLastInputInfo(&mut input).as_bool()
            {
                return Err("shared click requires foreground focus, an uncovered button and observable input".into());
            }
            Some((info.hwndFocus, input.dwTime, Point { x, y }))
        } else {
            None
        };
        Ok(Button {
            child,
            position,
            screen,
            shared,
        })
    }
}

impl Button {
    pub(super) fn click(self, backend: &dyn Backend) -> Result<(), String> {
        let Some((_, _, Point { x, y })) = self.shared else {
            return backend
                .click(&ClickRequest {
                    window: WindowHandle(self.child.0 as i64),
                    position: self.position,
                    button: MouseButton::Left,
                    count: 1,
                    delivery: InputDelivery::PostMessage,
                })
                .map_err(|e| e.to_string());
        };
        // The regular foreground backend may activate the window. Instead submit
        // one contiguous batch without ever asking Windows to change focus.
        let event = |dx, dy, flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        // SAFETY: the input array contains three initialized mouse events.
        unsafe {
            let events = [
                event(
                    x,
                    y,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ),
                event(0, 0, MOUSEEVENTF_LEFTDOWN),
                event(0, 0, MOUSEEVENTF_LEFTUP),
            ];
            if SendInput(&events, size_of::<INPUT>() as i32) != 3 {
                return Err("incomplete mouse input".into());
            }
        }
        Ok(())
    }
}
