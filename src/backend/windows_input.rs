//! Keyboard and mouse input for the Windows backend: `type`, `key`, `click`,
//! `hover`, `drag` and `scroll`.
//!
//! Every coordinate here is a client-area physical pixel: from `(0, 0)` at the
//! top-left corner of the client area to `(width - 1, height - 1)`, which is
//! exactly the pixel a default `capture` of the same window shows, so an agent
//! can point at what it saw in a screenshot.
//!
//! Real input checks foreground and keyboard focus before each move or batch.
//! Windows cannot make that check atomic with delivery. The experimental
//! alternative addresses the window directly without changing foreground or cursor.

use std::mem::size_of;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN,
    VK_SHIFT, VkKeyScanExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, IsChild,
    SetCursorPos, WHEEL_DELTA, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WindowFromPoint,
};

use super::windows::{WindowsBackend, existing, from_hwnd, geometry_of, to_hwnd};
use super::{
    Backend, ClickRequest, DragRequest, Error, InputDelivery, Key, KeyChord, Modifiers,
    MouseButton, Point, Result, ScrollRequest, WindowHandle,
};

/// How many `INPUT` events one `SendInput` call carries. A chord and a click
/// always fit in one call, so they stay atomic; a long text is split into
/// several, so nothing asks Windows for one huge block.
const SEND_CHUNK: usize = 64;

/// How many steps a drag takes from its start to its end. Each step moves the
/// cursor, which is what an app sees as a `WM_MOUSEMOVE` while the button is
/// down, so the drag is a movement, not a jump.
const DRAG_STEPS: i32 = 8;

/// How long the desktop gets to settle the pointer on the window under it before
/// the mouse event that depends on that position is sent.
const POINTER_SETTLE: Duration = Duration::from_millis(150);

/// How long input waits for the app to take the keyboard focus of the window it
/// brought to the foreground, and how often it looks: Windows assigns the focus
/// a moment after the window becomes the foreground one, and a mouse wheel is
/// delivered to the focused window.
const FOCUS_DEADLINE: Duration = Duration::from_millis(500);
const FOCUS_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Key states a posted mouse message carries in its `wParam`: the `MK_*` flags
/// of `WM_LBUTTONDOWN`, `WM_RBUTTONDOWN` and `WM_MBUTTONDOWN`.
const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
const MK_MBUTTON: usize = 0x0010;

/// The keys Windows reports as extended, which is how an app tells the arrow and
/// navigation keys and the right-hand modifiers apart from the numeric keypad.
const EXTENDED_KEYS: [u16; 14] = [
    0x21, // pageup
    0x22, // pagedown
    0x23, // end
    0x24, // home
    0x25, // left
    0x26, // up
    0x27, // right
    0x28, // down
    0x2D, // insert
    0x2E, // delete
    0x6F, // numpad divide
    0x90, // num lock
    0xA3, // right ctrl
    0xA5, // right alt
];

pub(super) fn type_text(
    backend: &WindowsBackend,
    window: WindowHandle,
    text: &str,
    delivery: InputDelivery,
) -> Result<()> {
    let hwnd = to_hwnd(window);
    existing(hwnd, window.0)?;
    match delivery {
        InputDelivery::Focus => {
            ensure_foreground(backend, window)?;
            let events: Vec<INPUT> = typing_steps(text)
                .into_iter()
                .flat_map(|step| match step {
                    TypingStep::Enter => vec![
                        key_event(VK_RETURN, KEYBD_EVENT_FLAGS(0)),
                        key_event(VK_RETURN, KEYEVENTF_KEYUP),
                    ],
                    // `KEYEVENTF_UNICODE` hands the app the character itself, so
                    // no keyboard layout can change what arrives; an emoji is
                    // its two surrogate code units, which the app joins back.
                    TypingStep::Unit(unit) => vec![
                        unicode_event(unit, KEYBD_EVENT_FLAGS(0)),
                        unicode_event(unit, KEYEVENTF_KEYUP),
                    ],
                })
                .collect();
            send(hwnd, &events)
        }
        InputDelivery::PostMessage => {
            for step in typing_steps(text) {
                match step {
                    TypingStep::Enter => {
                        post_key(hwnd, window.0, VK_RETURN, false)?;
                        post(hwnd, window.0, WM_CHAR, '\r' as usize, 1)?;
                        post_key(hwnd, window.0, VK_RETURN, true)?;
                    }
                    TypingStep::Unit(unit) => post(hwnd, window.0, WM_CHAR, unit as usize, 1)?,
                }
            }
            Ok(())
        }
    }
}

pub(super) fn press_key(
    focus_backend: Option<&WindowsBackend>,
    window: WindowHandle,
    chord: KeyChord,
    delivery: InputDelivery,
) -> Result<()> {
    let hwnd = to_hwnd(window);
    existing(hwnd, window.0)?;
    match delivery {
        InputDelivery::Focus => {
            if let Some(backend) = focus_backend {
                ensure_foreground(backend, window)?;
            }
            let (virtual_key, modifiers) = resolve_chord(hwnd, window.0, chord)?;
            let held = modifier_keys(modifiers);
            let mut events = Vec::new();
            for key in &held {
                events.push(key_event(*key, KEYBD_EVENT_FLAGS(0)));
            }
            events.push(key_event(VIRTUAL_KEY(virtual_key), KEYBD_EVENT_FLAGS(0)));
            events.push(key_event(VIRTUAL_KEY(virtual_key), KEYEVENTF_KEYUP));
            for key in held.iter().rev() {
                events.push(key_event(*key, KEYEVENTF_KEYUP));
            }
            send(hwnd, &events)
        }
        InputDelivery::PostMessage => {
            crate::keys::validate_background_keys(&[chord])
                .map_err(|message| Error::Failed(message.into()))?;
            select_all(hwnd, window.0)
        }
    }
}

fn select_all(hwnd: HWND, handle: i64) -> Result<()> {
    use windows::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT, SendMessageTimeoutW,
        WM_GETTEXTLENGTH,
    };

    let mut class = [0; 256];
    // SAFETY: GetClassNameW writes within the supplied slice.
    let count = unsafe { GetClassNameW(hwnd, &mut class) };
    if hwnd == HWND_BROADCAST
        || count <= 0
        || !String::from_utf16_lossy(&class[..count as usize]).eq_ignore_ascii_case("Edit")
    {
        return Err(Error::Failed(format!(
            "unsupported background shortcut target {handle}: pass the native Windows Edit HWND itself"
        )));
    }

    let send = |message, param| {
        let mut result = 0;
        // SAFETY: only scalar parameters, including null output pointers for
        // EM_GETSEL. No pointer into this process survives a timeout.
        let sent = unsafe {
            SendMessageTimeoutW(
                hwnd,
                message,
                WPARAM(0),
                LPARAM(param),
                SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                500,
                Some(&mut result),
            )
        };
        if sent.0 == 0 {
            return Err(Error::Failed(format!(
                "Edit {handle}: message {message:#x} failed or timed out; selection unverified"
            )));
        }
        Ok(result)
    };

    // EM_GETSEL packs two 16-bit offsets. Reject an empty field (zero
    // could also mean an unanswered query) or an unrepresentable end.
    let length = send(WM_GETTEXTLENGTH, 0)?;
    if !(1..=u16::MAX as usize).contains(&length) {
        return Err(Error::Failed(format!(
            "Edit {handle}: cannot verify select-all for this text length (expected 1..=65535)"
        )));
    }
    send(EM_SETSEL, -1)?;
    let selection = send(EM_GETSEL, 0)? as u32;
    if selection != (length as u32) << 16 || send(WM_GETTEXTLENGTH, 0)? != length {
        return Err(Error::Failed(format!(
            "Edit {handle}: could not verify full selection"
        )));
    }
    Ok(())
}

pub(super) fn click(backend: &WindowsBackend, request: &ClickRequest) -> Result<()> {
    let hwnd = to_hwnd(request.window);
    existing(hwnd, request.window.0)?;
    let button = ButtonEvents::of(request.button);
    match request.delivery {
        InputDelivery::Focus => {
            let hwnd = ensure_foreground(backend, request.window)?;
            let screen = client_to_screen(hwnd, request.window.0, request.position)?;
            pointer_at(hwnd, request.window.0, request.position, screen)?;
            move_cursor(hwnd, screen)?;
            let mut events = Vec::new();
            for _ in 0..request.count {
                events.push(mouse_event(button.down));
                events.push(mouse_event(button.up));
            }
            pointer_at(hwnd, request.window.0, request.position, screen)?;
            send(hwnd, &events)
        }
        InputDelivery::PostMessage => {
            check_inside(hwnd, request.window.0, request.position)?;
            post_mouse(hwnd, request.window.0, WM_MOUSEMOVE, 0, request.position)?;
            for _ in 0..request.count {
                post_mouse(
                    hwnd,
                    request.window.0,
                    button.down_message,
                    button.state,
                    request.position,
                )?;
                post_mouse(
                    hwnd,
                    request.window.0,
                    button.up_message,
                    0,
                    request.position,
                )?;
            }
            Ok(())
        }
    }
}

pub(super) fn hover(
    backend: &WindowsBackend,
    window: WindowHandle,
    position: Point,
    delivery: InputDelivery,
) -> Result<()> {
    let hwnd = to_hwnd(window);
    existing(hwnd, window.0)?;
    match delivery {
        InputDelivery::Focus => {
            let hwnd = ensure_foreground(backend, window)?;
            let screen = client_to_screen(hwnd, window.0, position)?;
            pointer_at(hwnd, window.0, position, screen)?;
            move_cursor(hwnd, screen)
        }
        InputDelivery::PostMessage => {
            check_inside(hwnd, window.0, position)?;
            post_mouse(hwnd, window.0, WM_MOUSEMOVE, 0, position)
        }
    }
}

pub(super) fn drag(backend: &WindowsBackend, request: &DragRequest) -> Result<()> {
    let hwnd = to_hwnd(request.window);
    existing(hwnd, request.window.0)?;
    match request.delivery {
        InputDelivery::Focus => {
            let hwnd = ensure_foreground(backend, request.window)?;
            let from = client_to_screen(hwnd, request.window.0, request.from)?;
            let to = client_to_screen(hwnd, request.window.0, request.to)?;
            let checked_step = |step| {
                let screen = POINT {
                    x: between(from.x, to.x, step),
                    y: between(from.y, to.y, step),
                };
                let point = Point {
                    x: between(request.from.x, request.to.x, step),
                    y: between(request.from.y, request.to.y, step),
                };
                pointer_at(hwnd, request.window.0, point, screen)?;
                Ok(screen)
            };
            start_drag(checked_step, || {
                move_cursor(hwnd, from)?;
                checked_step(0)?;
                send(hwnd, &[mouse_event(MOUSEEVENTF_LEFTDOWN)])
            })?;
            finish_drag(
                |step| {
                    move_cursor(hwnd, checked_step(step)?)?;
                    recheck_focus(hwnd)
                },
                || send_chunk(&[mouse_event(MOUSEEVENTF_LEFTUP)]),
            )
        }
        InputDelivery::PostMessage => {
            check_inside(hwnd, request.window.0, request.from)?;
            check_inside(hwnd, request.window.0, request.to)?;
            post_mouse(hwnd, request.window.0, WM_MOUSEMOVE, 0, request.from)?;
            post_mouse(
                hwnd,
                request.window.0,
                WM_LBUTTONDOWN,
                MK_LBUTTON,
                request.from,
            )?;
            for step in 1..DRAG_STEPS {
                post_mouse(
                    hwnd,
                    request.window.0,
                    WM_MOUSEMOVE,
                    MK_LBUTTON,
                    Point {
                        x: between(request.from.x, request.to.x, step),
                        y: between(request.from.y, request.to.y, step),
                    },
                )?;
            }
            post_mouse(hwnd, request.window.0, WM_MOUSEMOVE, MK_LBUTTON, request.to)?;
            post_mouse(hwnd, request.window.0, WM_LBUTTONUP, 0, request.to)
        }
    }
}

fn start_drag(
    check: impl Fn(i32) -> Result<POINT>,
    press: impl FnOnce() -> Result<()>,
) -> Result<()> {
    for step in 0..=DRAG_STEPS {
        check(step)?;
    }
    press()
}

fn finish_drag(
    move_step: impl FnMut(i32) -> Result<()>,
    release: impl FnOnce() -> Result<()>,
) -> Result<()> {
    // Once down, always attempt just the matching up, even after losing focus.
    let movement = (1..=DRAG_STEPS).try_for_each(move_step);
    movement.and(release())
}

fn wheel_delta(notches: i32) -> Result<i32> {
    // Even SendInput reaches the app as a signed 16-bit wheel distance.
    let unit = WHEEL_DELTA as i32;
    let limit = i32::from(i16::MAX) / unit;
    if !(-limit..=limit).contains(&notches) {
        return Err(Error::Failed(format!(
            "cannot scroll {notches} notches: each axis must be between -{limit} and {limit}"
        )));
    }
    Ok(notches * unit)
}

pub(super) fn scroll(backend: &WindowsBackend, request: &ScrollRequest) -> Result<Point> {
    let vertical = wheel_delta(request.delta_y)?;
    let horizontal = wheel_delta(request.delta_x)?;
    let hwnd = to_hwnd(request.window);
    existing(hwnd, request.window.0)?;
    let point = match request.at {
        Some(point) => point,
        None => client_center(hwnd, request.window.0)?,
    };
    match request.delivery {
        InputDelivery::Focus => {
            let hwnd = ensure_foreground(backend, request.window)?;
            let screen = client_to_screen(hwnd, request.window.0, point)?;
            pointer_at(hwnd, request.window.0, point, screen)?;
            move_cursor(hwnd, screen)?;
            // The wheel goes to the window under the cursor, so the cursor is
            // already there.
            let mut events = Vec::new();
            if vertical != 0 {
                events.push(wheel_event(vertical, MOUSEEVENTF_WHEEL));
            }
            if horizontal != 0 {
                events.push(wheel_event(horizontal, MOUSEEVENTF_HWHEEL));
            }
            pointer_at(hwnd, request.window.0, point, screen)?;
            send(hwnd, &events)?;
        }
        InputDelivery::PostMessage => {
            let screen = client_to_screen(hwnd, request.window.0, point)?;
            // A posted wheel message takes the screen point in `lParam` and the
            // signed distance in the high word of `wParam`.
            for (message, delta) in [(WM_MOUSEWHEEL, vertical), (WM_MOUSEHWHEEL, horizontal)] {
                if delta == 0 {
                    continue;
                }
                let state = ((delta as u32) << 16) as usize;
                post(hwnd, request.window.0, message, state, mouse_lparam(screen))?;
            }
        }
    }
    Ok(point)
}

/// Bring the window to the foreground, prove it is there and wait until the app
/// has taken the keyboard focus, all before anything is sent.
///
/// `SendInput` delivers to the foreground window, so without the first check the
/// input could land in whatever app the user is typing in. The second check waits
/// for the app to take the keyboard focus, because that is the window Windows
/// hands the keys and the mouse wheel of a foreground window to.
fn ensure_foreground(backend: &WindowsBackend, window: WindowHandle) -> Result<HWND> {
    backend.focus(window)?;
    let hwnd = to_hwnd(window);
    let deadline = Instant::now() + FOCUS_DEADLINE;
    loop {
        let focused = has_keyboard_focus(hwnd);
        // SAFETY: only queries the window manager.
        check_foreground(hwnd, unsafe { GetForegroundWindow() })?;
        if focused {
            return Ok(hwnd);
        }
        if Instant::now() >= deadline {
            return Err(Error::Failed(format!(
                "window {} is in the foreground but did not take the keyboard focus within {}ms, \
                 so no input was sent (a modal dialog of the app may be holding it)",
                window.0,
                FOCUS_DEADLINE.as_millis()
            )));
        }
        thread::sleep(FOCUS_POLL_INTERVAL);
    }
}

fn has_keyboard_focus(hwnd: HWND) -> bool {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: these queries only read window state; info has the required size.
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, None);
        thread != 0
            && GetGUIThreadInfo(thread, &mut info).is_ok()
            && (info.hwndFocus == hwnd || IsChild(hwnd, info.hwndFocus).as_bool())
    }
}

fn check_foreground(hwnd: HWND, foreground: HWND) -> Result<()> {
    if foreground != hwnd {
        let handle = from_hwnd(hwnd).0;
        return Err(Error::Failed(format!(
            "window {handle} stopped being the foreground window, so no input was sent: input must never \
             land in another app (bring the window up with `gentle-view focus {handle}` and retry, or \
             use --no-focus)"
        )));
    }
    Ok(())
}

// Never reacquire or wait for focus in the middle of an operation.
fn recheck_focus(hwnd: HWND) -> Result<()> {
    let focused = has_keyboard_focus(hwnd);
    // SAFETY: only queries the window manager.
    require_focus(hwnd, unsafe { GetForegroundWindow() }, focused)
}

fn require_focus(hwnd: HWND, foreground: HWND, focused: bool) -> Result<()> {
    let reason = if foreground != hwnd {
        "stopped being the foreground window"
    } else if !focused {
        "lost keyboard focus"
    } else {
        return Ok(());
    };
    Err(Error::Failed(format!(
        "window {} {reason}, so input stopped. Earlier input may have arrived. \
         Inspect the target before replaying input.",
        from_hwnd(hwnd).0
    )))
}

/// One step of typing: a Unicode code unit, or the Enter key.
enum TypingStep {
    Unit(u16),
    Enter,
}

/// The steps that type `text`: a newline (also `\r\n`, a file line ending) is
/// Enter, and everything else is its own UTF-16 code unit.
fn typing_steps(text: &str) -> Vec<TypingStep> {
    let mut steps = Vec::new();
    let mut characters = text.chars().peekable();
    let mut units = [0u16; 2];
    while let Some(character) = characters.next() {
        if character == '\r' && characters.peek() == Some(&'\n') {
            continue;
        }
        if character == '\n' || character == '\r' {
            steps.push(TypingStep::Enter);
            continue;
        }
        for unit in character.encode_utf16(&mut units) {
            steps.push(TypingStep::Unit(*unit));
        }
    }
    steps
}

/// The key of a chord as a virtual key, plus the modifiers the target layout
/// needs to produce it.
///
/// A letter or a digit already has a virtual-key code. Any other character is
/// only a character: `VkKeyScanExW` asks the keyboard layout of the target
/// window which key types it and which modifiers that takes, so `/` is the key
/// a Spanish layout puts `/` on, not the key a US layout would.
fn resolve_chord(hwnd: HWND, handle: i64, chord: KeyChord) -> Result<(u16, Modifiers)> {
    let character = match chord.key {
        Key::Virtual(virtual_key) => return Ok((virtual_key, chord.modifiers)),
        Key::Character(character) => character,
    };
    let Ok(code) = u16::try_from(character as u32) else {
        return Err(Error::Failed(format!(
            "cannot press '{character}': only characters up to U+FFFF have a key on a keyboard, \
             type it with `gentle-view type` instead"
        )));
    };
    // SAFETY: both calls only read the keyboard layout of a thread.
    let layout = unsafe { GetKeyboardLayout(GetWindowThreadProcessId(hwnd, None)) };
    // SAFETY: `VkKeyScanExW` only maps a character through a layout.
    let scan = unsafe { VkKeyScanExW(code, layout) };
    if scan < 0 {
        return Err(Error::Failed(format!(
            "the keyboard layout of window {handle} has no key that types '{character}'"
        )));
    }
    let mut modifiers = chord.modifiers;
    // The high byte of the answer is the shift state the layout needs: 1 shift,
    // 2 ctrl, 4 alt.
    let state = (scan as u16 >> 8) as u8;
    modifiers.shift |= state & 1 != 0;
    modifiers.control |= state & 2 != 0;
    modifiers.alt |= state & 4 != 0;
    Ok(((scan as u16) & 0xff, modifiers))
}

/// One axis of the point `step` of [`DRAG_STEPS`] from `start` to `end`.
fn between(start: i32, end: i32, step: i32) -> i32 {
    start + (end - start) * step / DRAG_STEPS
}

/// The modifier keys of a chord, in the order they are pressed down.
fn modifier_keys(modifiers: Modifiers) -> Vec<VIRTUAL_KEY> {
    let mut keys = Vec::new();
    if modifiers.control {
        keys.push(VK_CONTROL);
    }
    if modifiers.shift {
        keys.push(VK_SHIFT);
    }
    if modifiers.alt {
        keys.push(VK_MENU);
    }
    if modifiers.super_key {
        keys.push(VK_LWIN);
    }
    keys
}

/// One keyboard event for a virtual key, with the scan code and the extended
/// flag a real keyboard would send, so the app reads the same key.
fn key_event(virtual_key: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    // SAFETY: `MapVirtualKeyW` only maps a code.
    let scan = unsafe { MapVirtualKeyW(virtual_key.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let extended = if EXTENDED_KEYS.contains(&virtual_key.0) {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    keyboard_event(virtual_key, scan, flags | extended)
}

/// One keyboard event of a Unicode code unit. It carries the unit in `wScan` and
/// leaves `wVk` empty, which is what makes the text independent of the layout.
fn unicode_event(unit: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    keyboard_event(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE | flags)
}

fn keyboard_event(virtual_key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: virtual_key,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// One mouse event that acts where the cursor already is: nothing but the button
/// or the wheel moves, so the position the cursor was put at is exactly the
/// position the app sees.
fn mouse_event(flags: MOUSE_EVENT_FLAGS) -> INPUT {
    mouse_input(0, flags)
}

/// One wheel event of a distance already in wheel delta units.
fn wheel_event(delta: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    mouse_input(delta as u32, flags)
}

fn mouse_input(mouse_data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Hand the events to Windows, in order.
fn send(hwnd: HWND, events: &[INPUT]) -> Result<()> {
    for chunk in events.chunks(SEND_CHUNK) {
        recheck_focus(hwnd)?;
        send_chunk(chunk)?;
    }
    Ok(())
}

fn send_chunk(chunk: &[INPUT]) -> Result<()> {
    // SAFETY: the array is valid for the call and nothing outlives it.
    let sent = unsafe { SendInput(chunk, size_of::<INPUT>() as i32) };
    if sent as usize != chunk.len() {
        return Err(Error::Failed(format!(
            "Windows accepted {sent} of {} input events: another process may have blocked the \
             input stream (Windows only lets a process send input to windows of the same or a \
             lower integrity level)",
            chunk.len()
        )));
    }
    Ok(())
}

/// Put the cursor at a screen position and let the desktop process the move.
///
/// `SetCursorPos` takes physical pixels, while an absolute `SendInput` move is
/// normalized to a 16-bit virtual-desktop grid that can land a pixel beside the
/// point the caller asked for. The move itself is still a real one: the window
/// under it receives `WM_MOUSEMOVE`, and the button and wheel events that follow
/// through `SendInput` act on the cursor.
fn move_cursor(hwnd: HWND, screen: POINT) -> Result<()> {
    recheck_focus(hwnd)?;
    // SAFETY: only moves the cursor.
    unsafe { SetCursorPos(screen.x, screen.y) }.map_err(|error| {
        Error::Failed(format!(
            "cannot move the mouse cursor to ({}, {}) on the screen: {error}",
            screen.x, screen.y
        ))
    })?;
    // Windows routes the mouse wheel by the window it knows is under the pointer,
    // and that knowledge settles only after the move: a wheel sent in the same
    // instant can still go to the window the cursor just left, as the desktop
    // tests showed. Injected input is queued, so nothing is lost meanwhile.
    thread::sleep(POINTER_SETTLE);
    Ok(())
}

/// Fail unless `point` is inside the client area of the window. The coordinates
/// are exactly the pixels of a `screenshot` of that window.
fn check_inside(hwnd: HWND, handle: i64, point: Point) -> Result<()> {
    let size = geometry_of(hwnd)?.client_size;
    if point.x < 0 || point.y < 0 || point.x >= size.width as i32 || point.y >= size.height as i32 {
        return Err(Error::Failed(format!(
            "({}, {}) is outside the client area of window {handle}, which is {}x{} physical \
             pixels: coordinates are the pixels of a `screenshot` of that window, from (0, 0) at \
             the top-left corner of the client area",
            point.x, point.y, size.width, size.height
        )));
    }
    Ok(())
}

/// The screen position of a client point, after checking it is inside.
fn client_to_screen(hwnd: HWND, handle: i64, point: Point) -> Result<POINT> {
    check_inside(hwnd, handle, point)?;
    let mut origin = POINT::default();
    // SAFETY: `hwnd` is the window `check_inside` just read the client area of.
    unsafe { ClientToScreen(hwnd, &mut origin) }
        .ok()
        .map_err(|error| {
            Error::Failed(format!(
                "cannot map the client area of window {handle} to the screen: {error}"
            ))
        })?;
    Ok(POINT {
        x: origin.x + point.x,
        y: origin.y + point.y,
    })
}

/// The middle of the client area, which is where a scroll goes without `--at`.
fn client_center(hwnd: HWND, handle: i64) -> Result<Point> {
    let size = geometry_of(hwnd)?.client_size;
    if size.width == 0 || size.height == 0 {
        return Err(Error::Failed(format!(
            "window {handle} has an empty client area ({}x{}), so there is nowhere to scroll",
            size.width, size.height
        )));
    }
    Ok(Point {
        x: size.width as i32 / 2,
        y: size.height as i32 / 2,
    })
}

/// Fail unless input at `screen` would reach the window: a mouse event is
/// delivered to the window under the cursor, so a window covering the point
/// would receive the click or the wheel instead.
fn pointer_at(hwnd: HWND, handle: i64, point: Point, screen: POINT) -> Result<()> {
    // SAFETY: `WindowFromPoint` only queries the window manager.
    let hit = unsafe { WindowFromPoint(screen) };
    // SAFETY: both calls only compare handles.
    if hit == hwnd || unsafe { IsChild(hwnd, hit) }.as_bool() {
        return Ok(());
    }
    Err(Error::Failed(format!(
        "({}, {}) of window {handle} is covered by window {}, so the mouse input would land there \
         instead: raise the window with `gentle-view focus {handle}` and retry, or move it",
        point.x,
        point.y,
        from_hwnd(hit).0
    )))
}

/// Post one message to the window, which is how the experimental delivery
/// reaches an app without taking the foreground.
fn post(hwnd: HWND, handle: i64, message: u32, wparam: usize, lparam: isize) -> Result<()> {
    // SAFETY: posting to a window this process does not own is exactly what the
    // experimental delivery asks for, and the handle was validated by the
    // caller.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(hwnd),
            message,
            WPARAM(wparam),
            LPARAM(lparam),
        )
    }
    .map_err(|error| {
        Error::Failed(format!(
            "cannot post message {message:#06x} to window {handle}: {error}"
        ))
    })
}

/// Post one key press or its release.
fn post_key(hwnd: HWND, handle: i64, virtual_key: VIRTUAL_KEY, released: bool) -> Result<()> {
    let message = if released { WM_KEYUP } else { WM_KEYDOWN };
    post(
        hwnd,
        handle,
        message,
        virtual_key.0 as usize,
        key_lparam(virtual_key.0, released),
    )
}

/// Post one mouse message with a client point in its `lParam`.
fn post_mouse(hwnd: HWND, handle: i64, message: u32, state: usize, point: Point) -> Result<()> {
    post(
        hwnd,
        handle,
        message,
        state,
        mouse_lparam(POINT {
            x: point.x,
            y: point.y,
        }),
    )
}

/// The `lParam` of a mouse message: x in the low word, y in the high word, both
/// signed.
fn mouse_lparam(point: POINT) -> isize {
    ((point.y as isize & 0xffff) << 16) | (point.x as isize & 0xffff)
}

/// The `lParam` of a posted key message: repeat count 1 in the low word, the
/// scan code in bits 16 to 23, the extended flag in bit 24 and the transition in
/// bit 31, as `WM_KEYDOWN` documents them.
fn key_lparam(virtual_key: u16, released: bool) -> isize {
    // SAFETY: `MapVirtualKeyW` only maps a code.
    let scan = unsafe { MapVirtualKeyW(virtual_key as u32, MAPVK_VK_TO_VSC) } as isize;
    let mut lparam = 1 | (scan << 16);
    if EXTENDED_KEYS.contains(&virtual_key) {
        lparam |= 1 << 24;
    }
    if released {
        lparam |= 1 << 31;
    }
    lparam
}

/// Everything one mouse button needs: the `SendInput` flags of its press and
/// release, and the messages and key state a posted press uses.
struct ButtonEvents {
    down: MOUSE_EVENT_FLAGS,
    up: MOUSE_EVENT_FLAGS,
    down_message: u32,
    up_message: u32,
    state: usize,
}

impl ButtonEvents {
    fn of(button: MouseButton) -> Self {
        match button {
            MouseButton::Left => Self {
                down: MOUSEEVENTF_LEFTDOWN,
                up: MOUSEEVENTF_LEFTUP,
                down_message: WM_LBUTTONDOWN,
                up_message: WM_LBUTTONUP,
                state: MK_LBUTTON,
            },
            MouseButton::Right => Self {
                down: MOUSEEVENTF_RIGHTDOWN,
                up: MOUSEEVENTF_RIGHTUP,
                down_message: WM_RBUTTONDOWN,
                up_message: WM_RBUTTONUP,
                state: MK_RBUTTON,
            },
            MouseButton::Middle => Self {
                down: MOUSEEVENTF_MIDDLEDOWN,
                up: MOUSEEVENTF_MIDDLEUP,
                down_message: WM_MBUTTONDOWN,
                up_message: WM_MBUTTONUP,
                state: MK_MBUTTON,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_scroll_is_rejected_before_even_looking_up_the_window() {
        let limit = 273;
        for delivery in [InputDelivery::Focus, InputDelivery::PostMessage] {
            for delta in [i32::MIN, -limit - 1, limit + 1, i32::MAX] {
                for (delta_x, delta_y) in [(delta, 1), (1, delta)] {
                    let result = WindowsBackend.scroll(&ScrollRequest {
                        window: WindowHandle(0),
                        delta_x,
                        delta_y,
                        at: None,
                        delivery,
                    });
                    assert_eq!(
                        result,
                        Err(Error::Failed(format!(
                            "cannot scroll {delta} notches: each axis must be between -{limit} and {limit}"
                        )))
                    );
                }
            }
        }
    }

    #[test]
    fn wheel_limits_preserve_direction() {
        for sign in [-1, 1] {
            assert_eq!(wheel_delta(sign * 273), Ok(sign * 32_760));
        }
    }

    #[test]
    fn input_requires_both_foreground_and_keyboard_focus() {
        let target = to_hwnd(WindowHandle(1));
        assert_eq!(require_focus(target, target, true), Ok(()));
        assert_eq!(
            check_foreground(target, HWND::default()),
            Err(Error::Failed(
                "window 1 stopped being the foreground window, so no input was sent: input must never \
                 land in another app (bring the window up with `gentle-view focus 1` and retry, or \
                 use --no-focus)"
                    .into()
            ))
        );
    }

    #[test]
    fn focus_loss_during_delivery_warns_against_blind_replay() {
        let target = to_hwnd(WindowHandle(1));
        for (foreground, focused, reason) in [
            (HWND::default(), true, "stopped being the foreground window"),
            (target, false, "lost keyboard focus"),
        ] {
            assert_eq!(
                require_focus(target, foreground, focused),
                Err(Error::Failed(format!(
                    "window 1 {reason}, so input stopped. Earlier input may have arrived. \
                     Inspect the target before replaying input."
                )))
            );
        }
    }

    #[test]
    fn covered_drag_step_prevents_mouse_down() {
        for blocked in 0..=DRAG_STEPS {
            let mut pressed = false;
            let result = start_drag(
                |step| {
                    if step == blocked {
                        return Err(Error::Failed("covered".into()));
                    }
                    Ok(POINT::default())
                },
                || {
                    pressed = true;
                    Ok(())
                },
            );
            assert!(!pressed, "pressed despite covered step {blocked}");
            assert_eq!(result, Err(Error::Failed("covered".into())));
        }
    }

    #[test]
    fn losing_focus_stops_drag_steps_but_releases_the_button() {
        let mut steps = Vec::new();
        let mut released = false;
        let target = to_hwnd(WindowHandle(1));
        let result = finish_drag(
            |step| {
                require_focus(target, target, step != 2)?;
                steps.push(step);
                Ok(())
            },
            || {
                released = true;
                Ok(())
            },
        );
        assert_eq!(result, require_focus(target, target, false));
        assert_eq!(steps, [1]);
        assert!(released);
    }
}
