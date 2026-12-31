use gentle_view::backend::{
    AccessibilityNode, Backend, ClickRequest, InputDelivery, MouseButton, Point, WindowHandle,
};
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ClientToScreen,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetLastInputInfo, INPUT, INPUT_0, INPUT_MOUSE, IsWindowEnabled,
            LASTINPUTINFO, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
            MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput, VIRTUAL_KEY,
            VK_LBUTTON, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MBUTTON, VK_RBUTTON,
            VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_XBUTTON1, VK_XBUTTON2,
        },
        WindowsAndMessaging::{
            GA_ROOT, GUITHREADINFO, GetAncestor, GetClassNameW, GetClientRect, GetClipCursor,
            GetDlgItem, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics, GetWindowRect,
            GetWindowThreadProcessId, IsChild, IsIconic, IsWindowVisible, SM_CXVIRTUALSCREEN,
            SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        },
    },
};

#[derive(PartialEq)]
pub(super) struct Button {
    child: HWND,
    position: Point,
    screen: Point,
    shared: Option<(HWND, Point)>,
    activity: Option<u32>,
}

fn activity(foreground: bool, stamp: u32) -> Option<u32> {
    foreground.then_some(stamp)
}

fn sample(parent: HWND) -> Result<Option<u32>, String> {
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the timestamp query writes only to the initialized local.
    unsafe {
        let foreground = GetForegroundWindow() == parent;
        if foreground && !GetLastInputInfo(&mut input).as_bool() {
            return Err("cannot observe target input".into());
        }
        Ok(activity(foreground, input.dwTime))
    }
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
    final_check: bool,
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
        let covered = || {
            !crate::agent_marker::uncovered(
                parent,
                child,
                POINT {
                    x: b.x + position.x,
                    y: b.y + position.y,
                },
                POINT {
                    x: screen.x,
                    y: screen.y,
                },
            )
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
            let mut clip = RECT::default();
            if GetGUIThreadInfo(thread, &mut info).is_err()
                || !info.hwndCapture.is_invalid()
                || !(info.hwndFocus == parent || IsChild(parent, info.hwndFocus).as_bool())
                || GetClipCursor(&mut clip).is_err()
                || screen.x < clip.left
                || screen.x >= clip.right
                || screen.y < clip.top
                || screen.y >= clip.bottom
                || covered()
            {
                return Err("shared click requires foreground focus, an uncovered button and observable input".into());
            }
            if held_input(|key| GetAsyncKeyState(key.0 as i32)) {
                return Err("shared click requires released mouse buttons and modifiers".into());
            }
            Some((info.hwndFocus, Point { x, y }))
        } else {
            // The marker performs the initial background hit test after printing its location.
            if final_check && covered() {
                return Err("agent marker target is covered or off screen".into());
            }
            None
        };
        let activity = sample(parent)?;
        if shared.is_some() && activity.is_none() {
            return Err(
                "shared click requires foreground focus, an uncovered button and observable input"
                    .into(),
            );
        }
        Ok(Button {
            child,
            position,
            screen,
            activity,
            shared,
        })
    }
}

impl Button {
    pub(super) fn check_activity(&self, window: WindowHandle) -> Result<(), String> {
        if sample(HWND(window.0 as _))? != self.activity {
            return Err("input activity or target changed".into());
        }
        Ok(())
    }

    pub(super) fn handle(&self) -> WindowHandle {
        WindowHandle(self.child.0 as i64)
    }

    pub(super) fn click(self, backend: &dyn Backend) -> Result<(), String> {
        let Some((_, Point { x, y })) = self.shared else {
            return backend
                .click(&ClickRequest {
                    window: self.handle(),
                    position: self.position,
                    button: MouseButton::Left,
                    count: 1,
                    delivery: InputDelivery::PostMessage,
                })
                .map_err(|e| e.to_string());
        };
        dispatch(x, y, |events| {
            // SAFETY: dispatch supplies initialized mouse events.
            unsafe { SendInput(events, size_of::<INPUT>() as i32) }
        })
    }
}

fn dispatch(x: i32, y: i32, mut send: impl FnMut(&[INPUT]) -> u32) -> Result<(), String> {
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
    let events = [
        event(
            x,
            y,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        ),
        event(0, 0, MOUSEEVENTF_LEFTDOWN),
        event(0, 0, MOUSEEVENTF_LEFTUP),
    ];
    match send(&events) {
        3 => Ok(()),
        // Only this prefix left the button down. Never repeat the move or press.
        2 if send(&events[2..]) != 1 => {
            Err("incomplete mouse input; left button release failed".into())
        }
        _ => Err("incomplete mouse input".into()),
    }
}

fn held_input(mut state: impl FnMut(VIRTUAL_KEY) -> i16) -> bool {
    [
        VK_LBUTTON,
        VK_RBUTTON,
        VK_MBUTTON,
        VK_XBUTTON1,
        VK_XBUTTON2,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LMENU,
        VK_RMENU,
        VK_LWIN,
        VK_RWIN,
    ]
    .into_iter()
    .any(|key| state(key) < 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_nearest_monitor_fallback_for_offscreen_points() {
        assert!(!crate::agent_marker::on_monitor(POINT {
            x: i32::MAX,
            y: i32::MAX
        }));
    }

    #[test]
    fn background_watches_only_target_activity() {
        let other = activity(false, 1);
        assert_eq!(other, activity(false, 2));
        let target = activity(true, 1);
        assert_ne!(other, target);
        assert_ne!(target, activity(true, 2));
    }

    #[test]
    fn only_release_an_accepted_down_and_never_replay() {
        for (accepted, cleanup) in [(0, None), (1, None), (2, Some(1)), (2, Some(0)), (3, None)] {
            let mut calls = 0;
            let result = dispatch(12, 34, |events| {
                calls += 1;
                // SAFETY: dispatch constructs only mouse inputs.
                let flags: Vec<_> = events
                    .iter()
                    .map(|e| {
                        assert_eq!(e.r#type, INPUT_MOUSE);
                        unsafe { e.Anonymous.mi.dwFlags }
                    })
                    .collect();
                if calls == 1 {
                    assert_eq!(
                        flags,
                        [
                            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            MOUSEEVENTF_LEFTDOWN,
                            MOUSEEVENTF_LEFTUP
                        ]
                    );
                    accepted
                } else {
                    assert_eq!(flags, [MOUSEEVENTF_LEFTUP]);
                    cleanup.unwrap()
                }
            });
            assert_eq!(calls, 1 + usize::from(cleanup.is_some()));
            assert_eq!(
                result,
                match (accepted, cleanup) {
                    (3, _) => Ok(()),
                    (2, Some(0)) =>
                        Err("incomplete mouse input; left button release failed".into()),
                    _ => Err("incomplete mouse input".into()),
                }
            );
        }
    }

    #[test]
    fn checks_only_current_mouse_buttons_and_modifiers() {
        let keys = [
            VK_LBUTTON,
            VK_RBUTTON,
            VK_MBUTTON,
            VK_XBUTTON1,
            VK_XBUTTON2,
            VK_LSHIFT,
            VK_RSHIFT,
            VK_LCONTROL,
            VK_RCONTROL,
            VK_LMENU,
            VK_RMENU,
            VK_LWIN,
            VK_RWIN,
        ];
        assert!(!held_input(|key| {
            assert!(keys.contains(&key));
            1
        }));
        for held in keys {
            assert!(held_input(|key| if key == held { i16::MIN } else { 0 }));
        }
    }
}
