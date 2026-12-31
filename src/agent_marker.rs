//! A static visual preview only: never inject input or raise the target.
//! A covered center, hidden window or changed screen position interrupts it.
//! Visibility checks are sampled, not a guarantee for a subsequent action.

#[cfg(windows)]
#[path = "agent_marker/windows.rs"]
mod windows;
#[cfg(all(windows, test))]
pub(crate) use windows::on_monitor;
#[cfg(windows)]
pub(crate) use windows::uncovered;

use gentle_view::backend::{Rect, WindowHandle};
use std::time::Duration;

/// Mark the center of client-relative physical bounds. Call after DPI init.
pub fn preview(
    window: WindowHandle,
    child: WindowHandle,
    bounds: Rect,
    duration: Duration,
    check: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    #[cfg(windows)]
    return windows::show(window, child, center(bounds)?, duration, check);

    #[cfg(not(windows))]
    {
        let _ = (window, child, bounds, duration, check);
        Err("agent marker requires Windows".into())
    }
}

#[cfg(any(windows, test))]
fn center(bounds: Rect) -> Result<(i32, i32), String> {
    fn middle(start: i32, length: u32) -> Result<i32, String> {
        if length == 0 || start.checked_add_unsigned(length).is_none() {
            return Err("invalid agent marker bounds".into());
        }
        Ok(start + (length / 2) as i32)
    }
    Ok((
        middle(bounds.x, bounds.width)?,
        middle(bounds.y, bounds.height)?,
    ))
}

// Premultiplied BGRA on Windows. Leave the actual target pixel visible.
#[cfg(any(windows, test))]
fn pixel(x: i32, y: i32) -> u32 {
    let along = x.abs().max(y.abs());
    let across = x.abs().min(y.abs());
    if (6..=14).contains(&along) && across <= 1 {
        0xff00ffff
    } else if (4..=16).contains(&along) && across <= 3 {
        0xff000000
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: Rect = Rect {
        x: 8,
        y: 5,
        width: 10,
        height: 7,
    };

    #[test]
    fn marks_client_center_including_single_pixel_targets() {
        assert_eq!(center(TARGET), Ok((13, 8)));
        assert_eq!(
            center(Rect {
                width: 1,
                height: 1,
                ..TARGET
            }),
            Ok((8, 5))
        );
    }

    #[test]
    fn rejects_empty_and_unrepresentable_targets() {
        for bounds in [
            Rect { width: 0, ..TARGET },
            Rect {
                height: 0,
                ..TARGET
            },
            Rect {
                x: i32::MAX,
                ..TARGET
            },
            Rect {
                height: u32::MAX,
                ..TARGET
            },
        ] {
            assert_eq!(center(bounds).unwrap_err(), "invalid agent marker bounds");
        }
    }

    #[test]
    fn transparent_center_and_corners_with_outlined_cyan_arms() {
        assert_eq!(pixel(0, 0), 0);
        assert_eq!(pixel(16, 16), 0);
        for (x, y) in [(10, 0), (-10, 0), (0, 10), (0, -10)] {
            assert_eq!(pixel(x, y), 0xff00ffff);
            assert_eq!(pixel(x + 3, y + 3), 0xff000000);
        }
    }
}
