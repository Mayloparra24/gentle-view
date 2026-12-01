//! Values the command line accepts as text: a `WxH` client size and the decimal
//! window id `gentle-view windows` prints.
//!
//! Both are pure functions with no OS call behind them, so they are unit-tested
//! here and the integration tests stay focused on behaviour.

use crate::backend::{Size, WindowHandle};

/// Parse a `WxH` client size, for example `1280x720`.
pub fn parse_size(input: &str) -> Result<Size, String> {
    let text = input.trim();
    let (width, height) = text.split_once(['x', 'X']).ok_or_else(|| {
        format!("invalid size \"{input}\": expected <width>x<height>, for example 1280x720")
    })?;
    match (parse_positive(width), parse_positive(height)) {
        (Some(width), Some(height)) => Ok(Size { width, height }),
        _ => Err(format!(
            "invalid size \"{input}\": width and height must be positive integers, \
             for example 1280x720"
        )),
    }
}

/// A side of a size, or `None` when it is not a positive number.
fn parse_positive(side: &str) -> Option<u32> {
    side.trim().parse::<u32>().ok().filter(|value| *value > 0)
}

/// Parse the decimal window id printed by `gentle-view windows`.
pub fn parse_window_id(input: &str) -> Result<WindowHandle, String> {
    input
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|handle| *handle != 0)
        .map(WindowHandle)
        .ok_or_else(|| {
            format!(
                "invalid window id \"{input}\": expected the decimal window id printed by \
                 `gentle-view windows`, for example 131072"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_parses_width_and_height() {
        assert_eq!(
            parse_size("1280x720"),
            Ok(Size {
                width: 1280,
                height: 720
            })
        );
        assert_eq!(
            parse_size(" 640X480 "),
            Ok(Size {
                width: 640,
                height: 480
            })
        );
    }

    #[test]
    fn size_without_the_width_x_height_shape_is_rejected() {
        for input in ["640", "", "1280"] {
            let error = parse_size(input).expect_err("a size without `x` must be rejected");
            assert_eq!(
                error,
                format!(
                    "invalid size \"{input}\": expected <width>x<height>, for example 1280x720"
                )
            );
        }
    }

    #[test]
    fn size_with_a_missing_non_numeric_or_zero_side_is_rejected() {
        for input in [
            "640xabc", "abc x480", "0x480", "640x0", "-640x480", "x480", "640x",
        ] {
            let error = parse_size(input).expect_err("the sides must be positive integers");
            assert_eq!(
                error,
                format!(
                    "invalid size \"{input}\": width and height must be positive integers, \
                     for example 1280x720"
                )
            );
        }
    }

    #[test]
    fn window_id_parses_a_decimal_handle() {
        assert_eq!(parse_window_id("131072"), Ok(WindowHandle(131072)));
        assert_eq!(parse_window_id(" 42 "), Ok(WindowHandle(42)));
        // A handle is a pointer, so a high address prints as a negative number.
        assert_eq!(parse_window_id("-8"), Ok(WindowHandle(-8)));
    }

    #[test]
    fn window_id_rejects_anything_else() {
        for input in ["", "abc", "0", "0x1f"] {
            let error = parse_window_id(input).expect_err("only a decimal handle is accepted");
            assert_eq!(
                error,
                format!(
                    "invalid window id \"{input}\": expected the decimal window id printed by \
                     `gentle-view windows`, for example 131072"
                )
            );
        }
    }
}
