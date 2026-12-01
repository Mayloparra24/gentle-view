//! Process-wide DPI awareness.
//!
//! Every coordinate and size `gentle-view` prints or accepts is a physical
//! pixel, so a window keeps the same numbers whatever the display scaling is
//! and a later screenshot can be compared pixel by pixel. That only holds when
//! the process declares itself per-monitor DPI aware (v2) before it creates or
//! inspects a window, which is what [`init`] does at process start. Without it
//! Windows silently scales the numbers of a non-aware process by the scaling
//! factor of its monitor.

/// Make this process per-monitor DPI aware (v2).
///
/// The failure is reported rather than hidden: a process that keeps running
/// without awareness may print scaled coordinates, and the caller has to be
/// able to say so. A process that is already aware — because a manifest set it
/// — reports success, since that is the state this function asks for.
#[cfg(windows)]
pub fn init() -> Result<(), String> {
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, GetLastError};
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };

    // SAFETY: the call changes one process-wide setting and touches no memory
    // of ours; it is documented to be called once, at process start.
    let result =
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    match result {
        Ok(()) => Ok(()),
        // SAFETY: `GetLastError` reads the calling thread's last error.
        Err(_) if unsafe { GetLastError() } == ERROR_ACCESS_DENIED => Ok(()),
        Err(error) => Err(format!(
            "cannot make the process per-monitor DPI aware, so coordinates may be scaled: {error}"
        )),
    }
}

/// Other operating systems have no DPI awareness to declare.
#[cfg(not(windows))]
pub fn init() -> Result<(), String> {
    Ok(())
}
