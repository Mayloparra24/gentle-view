use std::time::{Duration, Instant};

use gentle_view::backend::WindowHandle;
use windows::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, ClientToScreen, CreateBitmap, CreateCompatibleDC,
    DeleteDC, DeleteObject, MONITOR_DEFAULTTONULL, MonitorFromPoint, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CWP_SKIPINVISIBLE, ChildWindowFromPointEx, CreateWindowExW, DestroyWindow, GW_HWNDPREV,
    GWL_EXSTYLE, GetClientRect, GetTopWindow, GetWindow, GetWindowLongW, HWND_TOP, IsIconic,
    IsWindowVisible, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetWindowPos, ULW_ALPHA, UpdateLayeredWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WindowFromPoint,
};
use windows::core::w;

const RADIUS: i32 = 16;
const SIDE: i32 = 2 * RADIUS + 1;

struct Marker(HWND);

impl Drop for Marker {
    fn drop(&mut self) {
        // SAFETY: this synchronous preview owns the popup on its creating thread.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

pub(super) fn show(
    window: WindowHandle,
    child: WindowHandle,
    center: (i32, i32),
    duration: Duration,
    check: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let target = HWND(window.0 as *mut _);
    let child = HWND(child.0 as *mut _);
    check()?;
    let point = visible_point(target, child, center)?;
    // Layered + transparent passes even opaque pixels through to other processes.
    // Create hidden and unowned: neither activation nor owner z-order propagation.
    // SAFETY: STATIC is a system class; there is no callback or creation data.
    let marker = Marker(
        unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                None,
                WS_POPUP,
                point.x - RADIUS,
                point.y - RADIUS,
                SIDE,
                SIDE,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|e| format!("cannot create agent marker: {e}"))?,
    );
    paint(marker.0)?;

    // Insert immediately above the target, below any overlapping windows. Never
    // insert after a topmost HWND: that could promote the popup to topmost too.
    // SAFETY: these queries take only handles. SetWindowPos moves our own popup.
    unsafe {
        let mut flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
        let after = match GetWindow(target, GW_HWNDPREV) {
            Ok(prev) if prev == marker.0 => {
                flags |= SWP_NOZORDER;
                None
            }
            Ok(prev) if !topmost(prev) => Some(prev),
            Ok(_) => Some(HWND_TOP),
            Err(_) if GetTopWindow(None).ok() == Some(target) => Some(HWND_TOP),
            Err(e) => return Err(format!("cannot locate agent marker target: {e}")),
        };
        if topmost(target) {
            return Err("cannot preview a topmost window".into());
        }
        SetWindowPos(marker.0, after, 0, 0, 0, 0, flags)
            .map_err(|e| format!("cannot show agent marker: {e}"))?;
    }

    let start = Instant::now();
    loop {
        check()?;
        if visible_point(target, child, center)? != point {
            return Err("agent marker target moved".into());
        }
        let remaining = duration.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Ok(());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(16)));
    }
}

fn topmost(hwnd: HWND) -> bool {
    // SAFETY: reads only the extended window style.
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

fn visible_point(target: HWND, child: HWND, (x, y): (i32, i32)) -> Result<POINT, String> {
    let mut client = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: queries only; the two out parameters are live stack locals.
    unsafe {
        if !IsWindowVisible(target).as_bool()
            || IsIconic(target).as_bool()
            || GetClientRect(target, &mut client).is_err()
            || !(0..client.right).contains(&x)
            || !(0..client.bottom).contains(&y)
            || !ClientToScreen(target, &mut origin).as_bool()
        {
            return Err("agent marker target is not visible in the client area".into());
        }
        let screen = POINT {
            x: origin.x + x,
            y: origin.y + y,
        };
        if !uncovered(target, child, POINT { x, y }, screen) {
            return Err("agent marker target is covered or off screen".into());
        }
        Ok(screen)
    }
}

pub(crate) fn on_monitor(screen: POINT) -> bool {
    // SAFETY: read-only physical monitor lookup, with no nearest-monitor fallback.
    unsafe { !MonitorFromPoint(screen, MONITOR_DEFAULTTONULL).is_invalid() }
}

pub(crate) fn uncovered(parent: HWND, child: HWND, client: POINT, screen: POINT) -> bool {
    // SAFETY: read-only hit tests. WindowFromPoint alone skips disabled siblings.
    unsafe {
        on_monitor(screen)
            && ChildWindowFromPointEx(parent, client, CWP_SKIPINVISIBLE) == child
            && WindowFromPoint(screen) == child
    }
}

fn paint(hwnd: HWND) -> Result<(), String> {
    let mut pixels = [0u32; (SIDE * SIDE) as usize];
    for (index, color) in pixels.iter_mut().enumerate() {
        *color = super::pixel(index as i32 % SIDE - RADIUS, index as i32 / SIDE - RADIUS);
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    // SAFETY: CreateBitmap copies exactly SIDE rows of SIDE 32-bit pixels.
    // UpdateLayeredWindow copies the surface synchronously; release all GDI
    // objects before propagating any failure. The system retains the image.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("cannot create agent marker drawing context".into());
        }
        let bitmap = CreateBitmap(SIDE, SIDE, 1, 32, Some(pixels.as_ptr().cast()));
        let old = SelectObject(dc, bitmap.into());
        let result = if old.is_invalid() {
            Err("cannot select agent marker bitmap".into())
        } else {
            let result = UpdateLayeredWindow(
                hwnd,
                None,
                None,
                Some(&SIZE { cx: SIDE, cy: SIDE }),
                Some(dc),
                Some(&POINT::default()),
                Default::default(),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(dc, old);
            result.map_err(|e| format!("cannot draw agent marker: {e}"))
        };
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap.into());
        result
    }
}
