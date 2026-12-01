//! Tests that need a real Windows desktop session.
//!
//! Every test in this file starts the Win32 window example through the real
//! `gentle-view` binary, so it needs an interactive desktop: a window station
//! with a visible desktop where a process may create and enumerate windows.
//! A headless CI must skip this whole group either by file
//! (`cargo test --test cli`) or by name (`cargo test -- --skip desktop_`):
//! every test below starts with `desktop_` for exactly that reason.
//!
//! Each test kills the app it started, also when an assertion fails, so no test
//! window survives a run, and every CLI call has a deadline, so a stuck window
//! cannot hang the suite.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use assert_cmd::cargo::CommandCargoExt;
use serde_json::Value;

/// Deadline for one `gentle-view` call: a test fails instead of hanging.
const CLI_TIMEOUT: Duration = Duration::from_secs(60);

/// Counter that keeps the scratch file names of parallel tests apart.
static SCRATCH: AtomicU32 = AtomicU32::new(0);

/// What one `gentle-view` run printed and how it ended.
struct CliRun {
    status: ExitStatus,
    stdout: String,
    stderr: String,
}

/// Run the CLI once, with a deadline and without pipes.
///
/// The output goes to scratch files instead of pipes because the app a test
/// launches outlives the CLI: were it to inherit the write end of a pipe, a
/// caller reading to the end would wait for the app to exit. The deadline makes
/// the call fail instead of blocking the suite when a window never answers.
fn run(args: &[&str]) -> CliRun {
    let scratch = std::env::temp_dir().join(format!(
        "gentle-view-tests-{}-{}",
        std::process::id(),
        SCRATCH.fetch_add(1, Ordering::Relaxed)
    ));
    let stdout_path = scratch.with_extension("stdout");
    let stderr_path = scratch.with_extension("stderr");
    let mut command = std::process::Command::cargo_bin("gentle-view").expect("binary is built");
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(fs::File::create(&stdout_path).expect("scratch file for stdout"))
        .stderr(fs::File::create(&stderr_path).expect("scratch file for stderr"))
        .spawn()
        .unwrap_or_else(|error| panic!("failed to run gentle-view {args:?}: {error}"));

    let deadline = Instant::now() + CLI_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let stdout = fs::read_to_string(&stdout_path).unwrap_or_default();
                let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
                let _ = fs::remove_file(&stdout_path);
                let _ = fs::remove_file(&stderr_path);
                panic!(
                    "gentle-view {args:?} did not finish within {CLI_TIMEOUT:?}\n\
                     stdout:\n{stdout}\nstderr:\n{stderr}"
                );
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(error) => panic!("cannot wait for gentle-view {args:?}: {error}"),
        }
    };

    let stdout = fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    let _ = fs::remove_file(&stdout_path);
    let _ = fs::remove_file(&stderr_path);
    CliRun {
        status,
        stdout,
        stderr,
    }
}

fn example_name() -> &'static str {
    if cfg!(windows) {
        "test_window.exe"
    } else {
        "test_window"
    }
}

/// Path of the compiled `examples/test_window` binary.
fn example_exe() -> PathBuf {
    let mut directory = std::env::current_exe().expect("the test binary has a path");
    directory.pop(); // the test binary file name
    directory.pop(); // the `deps` directory
    let path = directory.join("examples").join(example_name());
    assert!(
        path.is_file(),
        "the test window example is missing at {}. `cargo test` builds every example; \
         if the targets were filtered, run `cargo build --example test_window` first.",
        path.display()
    );
    path
}

/// An app this test started, killed when the test ends, even on failure.
struct LaunchedApp {
    pid: u32,
}

impl Drop for LaunchedApp {
    fn drop(&mut self) {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &self.pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Start the test window through `gentle-view launch` and return the app plus
/// the parsed `launch --json` output.
fn launch_example(title: &str) -> (LaunchedApp, Value) {
    launch_window(title, &[])
}

/// Start the test window with extra arguments of its own, for example
/// `--maximized`.
fn launch_window(title: &str, extra: &[&str]) -> (LaunchedApp, Value) {
    let example = example_exe();
    let example = example.to_str().expect("the example path is valid utf-8");
    let mut args = vec!["launch", "--json", "--", example];
    args.extend_from_slice(extra);
    args.push(title);
    let launched = run(&args);
    assert!(
        launched.status.success(),
        "launch exited with {}, stderr: {}",
        launched.status,
        launched.stderr
    );

    let text = launched.stdout;
    let parsed: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("launch --json printed invalid JSON: {error}\n{text}"));
    let pid = parsed["pid"]
        .as_u64()
        .unwrap_or_else(|| panic!("launch --json must report the pid it started, got:\n{text}"))
        as u32;
    assert!(pid > 0, "launch must report a real pid, got:\n{text}");
    assert!(
        parsed["window"]["id"].as_i64().is_some_and(|id| id != 0),
        "launch --json must report the window it found, got:\n{text}"
    );
    (LaunchedApp { pid }, parsed)
}

fn window_id(launched: &Value) -> String {
    launched["window"]["id"]
        .as_i64()
        .expect("launch reports a window id")
        .to_string()
}

/// The colors `examples/test_window.rs` paints, in RGB.
const TOP_LEFT: (u8, u8, u8) = (255, 0, 0);
const MARKER: (u8, u8, u8) = (240, 180, 40);
const BOTTOM_RIGHT: (u8, u8, u8) = (0, 200, 60);
const BACKGROUND: (u8, u8, u8) = (32, 96, 160);

/// Path of a screenshot a test writes, removed when the test ends.
struct ScratchPng {
    path: PathBuf,
}

impl ScratchPng {
    fn new() -> Self {
        Self {
            path: std::env::temp_dir().join(format!(
                "gentle-view-shot-{}-{}.png",
                std::process::id(),
                SCRATCH.fetch_add(1, Ordering::Relaxed)
            )),
        }
    }

    fn as_arg(&self) -> &str {
        self.path.to_str().expect("the scratch path is valid utf-8")
    }
}

impl Drop for ScratchPng {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// A decoded capture.
struct Captured {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Captured {
    fn pixel(&self, x: u32, y: u32) -> (u8, u8, u8) {
        assert!(
            x < self.width && y < self.height,
            "({x}, {y}) is outside the {}x{} capture",
            self.width,
            self.height
        );
        let offset = ((y * self.width + x) * 4) as usize;
        (
            self.rgba[offset],
            self.rgba[offset + 1],
            self.rgba[offset + 2],
        )
    }

    fn assert_color(&self, x: u32, y: u32, expected: (u8, u8, u8), what: &str) {
        let actual = self.pixel(x, y);
        assert_eq!(
            actual, expected,
            "{what} must be at ({x}, {y}) of the capture, but the {}x{} image has {actual:?}",
            self.width, self.height
        );
    }

    /// Sample the four regions the example paints. The blocks are at the
    /// corners and in the middle of the window, so these points hold whatever
    /// the display scaling of the app is.
    fn assert_painted_regions(&self) {
        self.assert_color(20, 20, TOP_LEFT, "the top-left block");
        self.assert_color(self.width / 2, self.height / 2, MARKER, "the middle block");
        self.assert_color(
            self.width - 20,
            self.height - 20,
            BOTTOM_RIGHT,
            "the bottom-right block",
        );
        self.assert_color(
            self.width / 8,
            self.height / 4,
            BACKGROUND,
            "the background",
        );
    }
}

/// Decode a PNG file, whatever encoder wrote it.
fn decode_png(path: &Path) -> Captured {
    let data =
        fs::read(path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let mut reader = png::Decoder::new(Cursor::new(data))
        .read_info()
        .expect("a screenshot must be a valid PNG");
    let mut buffer = vec![0; reader.output_buffer_size().expect("a known image size")];
    let info = reader
        .next_frame(&mut buffer)
        .expect("a readable PNG frame");
    assert_eq!(
        info.color_type,
        png::ColorType::Rgba,
        "a screenshot must be RGBA, got {:?}",
        info.color_type
    );
    buffer.truncate(info.buffer_size());
    Captured {
        width: info.width,
        height: info.height,
        rgba: buffer,
    }
}

/// Run `gentle-view screenshot` for window `id` into `path`.
fn screenshot_to(id: &str, path: &ScratchPng, extra: &[&str]) -> CliRun {
    let mut args = vec!["screenshot", id, "-o", path.as_arg()];
    args.extend_from_slice(extra);
    run(&args)
}

#[cfg(windows)]
fn minimize_window(id: i64) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SW_MINIMIZE, ShowWindow};

    // SAFETY: `id` is the handle of the window `gentle-view launch` reported.
    let _ = unsafe { ShowWindow(HWND(id as *mut core::ffi::c_void), SW_MINIMIZE) };
}

#[cfg(not(windows))]
fn minimize_window(_id: i64) {
    panic!("the desktop tests need Windows")
}

#[test]
fn desktop_launch_prints_the_window_of_the_process_it_started() {
    let (_app, launched) = launch_example("gentle-view launch test");
    let window = &launched["window"];

    assert_eq!(
        window["title"], "gentle-view launch test",
        "launch must report the window of the started app, got: {window}"
    );
    assert_eq!(
        window["process_name"],
        example_name(),
        "launch must report the process name of the window it found, got: {window}"
    );
    assert_eq!(
        window["pid"], launched["pid"],
        "the window belongs to the process launch started, got: {window}"
    );
    for key in ["x", "y", "width", "height"] {
        assert!(
            window["bounds"][key].is_i64() || window["bounds"][key].is_u64(),
            "the window bounds must carry a numeric {key}, got: {window}"
        );
    }

    let pid = launched["pid"].as_u64().expect("launch reports a pid");
    let listed = run(&["windows", "--json", "--pid", &pid.to_string()]);
    assert!(
        listed.status.success(),
        "windows --pid exited with {}, stderr: {}",
        listed.status,
        listed.stderr
    );
    let text = listed.stdout;
    let windows: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("windows --json printed invalid JSON: {error}\n{text}"));
    let windows = windows
        .as_array()
        .unwrap_or_else(|| panic!("windows --json must print a JSON array, got:\n{text}"));
    let id = launched["window"]["id"].as_i64();
    let same = windows
        .iter()
        .find(|entry| entry["id"].as_i64() == id)
        .unwrap_or_else(|| {
            panic!("windows --pid {pid} does not list window {id:?}:\n{text}");
        });
    assert_eq!(
        same["title"], window["title"],
        "windows and launch must report the same title, got:\n{text}"
    );
    assert_eq!(
        same["process_name"], window["process_name"],
        "windows and launch must report the same process name, got:\n{text}"
    );

    let by_title = run(&["windows", "--title", "gentle-view launch test"]);
    assert!(
        by_title.status.success(),
        "windows --title exited with {}, stderr: {}",
        by_title.status,
        by_title.stderr
    );
    assert!(
        by_title.stdout.contains(&window_id(&launched)),
        "windows --title must list window {}, got:\n{}",
        window["id"],
        by_title.stdout
    );
}

#[test]
fn desktop_resize_sets_the_client_area_to_exactly_the_requested_size() {
    let (_app, launched) = launch_example("gentle-view resize test");
    let id = window_id(&launched);

    let resized = run(&["resize", &id, "640x480"]);
    assert!(
        resized.status.success(),
        "resize exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );
    assert!(
        resized.stdout.contains("client_size: 640x480"),
        "resize must print the client size it ended up with, got:\n{}",
        resized.stdout
    );

    let resized = run(&["resize", &id, "800x600", "--json"]);
    assert!(
        resized.status.success(),
        "resize --json exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );
    let text = resized.stdout;
    let geometry: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("resize --json printed invalid JSON: {error}\n{text}"));
    assert_eq!(
        geometry["client_size"]["width"].as_u64(),
        Some(800),
        "{text}"
    );
    assert_eq!(
        geometry["client_size"]["height"].as_u64(),
        Some(600),
        "{text}"
    );
    assert!(
        geometry["bounds"]["width"]
            .as_u64()
            .is_some_and(|w| w >= 800),
        "the window is at least as wide as its client area, got:\n{text}"
    );
}

#[test]
fn desktop_focus_brings_the_window_to_the_foreground() {
    let (_app, launched) = launch_example("gentle-view focus test");
    let id = window_id(&launched);

    let focused = run(&["focus", &id]);
    assert!(
        focused.status.success(),
        "focus exited with {}, stderr: {}",
        focused.status,
        focused.stderr
    );
    assert!(
        focused.stdout.contains("focused: true"),
        "focus must report that the window is in the foreground, got:\n{}",
        focused.stdout
    );
}

#[test]
fn desktop_launch_times_out_when_the_app_opens_no_window() {
    let example = example_exe();
    let example = example.to_str().expect("the example path is valid utf-8");

    // `--help` exits without creating a window, so no window ever appears.
    let launched = run(&["launch", "--timeout", "1", "--", example, "--help"]);
    assert!(
        !launched.status.success(),
        "launch must fail when no window appears, but it exited with {} and printed:\n{}",
        launched.status,
        launched.stdout
    );
    assert!(
        launched.stderr.contains("no visible window"),
        "launch must explain that no window appeared, got stderr:\n{}",
        launched.stderr
    );
}

#[test]
fn desktop_screenshot_writes_a_png_of_the_client_area_with_the_painted_colors() {
    let (_app, launched) = launch_example("gentle-view screenshot test");
    let id = window_id(&launched);
    let resized = run(&["resize", &id, "640x480"]);
    assert!(
        resized.status.success(),
        "resize exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );

    let shot = ScratchPng::new();
    let captured = screenshot_to(&id, &shot, &[]);
    assert!(
        captured.status.success(),
        "screenshot exited with {}, stderr: {}",
        captured.status,
        captured.stderr
    );
    assert!(
        captured
            .stdout
            .contains(&format!("path: {}", shot.as_arg()))
            && captured.stdout.contains("width: 640")
            && captured.stdout.contains("height: 480"),
        "screenshot must print the path, width and height of the client capture, got:\n{}",
        captured.stdout
    );

    let image = decode_png(&shot.path);
    assert_eq!(
        (image.width, image.height),
        (640, 480),
        "a screenshot must be the client area `resize` reported, but the PNG is {}x{}",
        image.width,
        image.height
    );
    image.assert_painted_regions();
}

#[test]
fn desktop_screenshot_json_prints_the_path_size_window_and_frame_flag() {
    let (_app, launched) = launch_example("gentle-view screenshot json test");
    let id = window_id(&launched);
    let resized = run(&["resize", &id, "500x400"]);
    assert!(
        resized.status.success(),
        "resize exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );

    let captured = run(&["screenshot", &id, "--json"]);
    assert!(
        captured.status.success(),
        "screenshot --json exited with {}, stderr: {}",
        captured.status,
        captured.stderr
    );
    let text = captured.stdout;
    let printed: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("screenshot --json printed invalid JSON: {error}\n{text}"));

    assert_eq!(printed["width"].as_u64(), Some(500), "{text}");
    assert_eq!(printed["height"].as_u64(), Some(400), "{text}");
    assert_eq!(printed["frame"].as_bool(), Some(false), "{text}");
    assert_eq!(printed["window_id"], id.parse::<i64>().unwrap(), "{text}");
    let path = printed["path"]
        .as_str()
        .unwrap_or_else(|| panic!("screenshot --json must report the file it wrote, got:\n{text}"))
        .to_string();
    assert!(
        Path::new(&path).is_file(),
        "screenshot --json reported {path}, which does not exist:\n{text}"
    );

    // The image itself is the client area, painted by the example window.
    let image = decode_png(Path::new(&path));
    let _ = fs::remove_file(&path);
    assert_eq!((image.width, image.height), (500, 400), "{text}");
    image.assert_painted_regions();
}

#[test]
fn desktop_screenshot_still_shows_a_window_another_window_covers() {
    let (_app, launched) = launch_example("gentle-view screenshot covered test");
    let id = window_id(&launched);
    let resized = run(&["resize", &id, "640x480"]);
    assert!(
        resized.status.success(),
        "resize exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );

    // A maximized window covers the whole screen, so the window captured below
    // is behind another one: that is what Windows Graphics Capture is for.
    let (_cover, cover) = launch_window("gentle-view screenshot cover", &["--maximized"]);
    let focused = run(&["focus", &window_id(&cover)]);
    assert!(
        focused.status.success(),
        "focus exited with {}, stderr: {}",
        focused.status,
        focused.stderr
    );

    let shot = ScratchPng::new();
    let captured = screenshot_to(&id, &shot, &[]);
    assert!(
        captured.status.success(),
        "screenshot of a covered window exited with {}, stderr: {}",
        captured.status,
        captured.stderr
    );

    let image = decode_png(&shot.path);
    assert_eq!(
        (image.width, image.height),
        (640, 480),
        "a covered window keeps its size, got {}x{}",
        image.width,
        image.height
    );
    image.assert_painted_regions();
}

#[test]
fn desktop_screenshot_of_a_minimized_window_fails_with_a_clear_message() {
    let (_app, launched) = launch_example("gentle-view screenshot minimized test");
    let id = window_id(&launched);
    let handle = id.parse::<i64>().expect("the window id is a number");
    minimize_window(handle);
    thread::sleep(Duration::from_millis(300));

    let shot = ScratchPng::new();
    let captured = screenshot_to(&id, &shot, &[]);

    assert!(
        !captured.status.success(),
        "a minimized window cannot be captured, but screenshot exited with {} and printed:\n{}",
        captured.status,
        captured.stdout
    );
    assert!(
        captured.stderr.contains("minimized") && captured.stderr.contains("focus"),
        "screenshot must say the window is minimized and suggest focus, got stderr:\n{}",
        captured.stderr
    );
    assert!(
        !shot.path.exists(),
        "a failed capture must not leave a file behind: {}",
        shot.path.display()
    );
}

#[test]
fn desktop_screenshot_frame_is_not_smaller_than_the_client_capture() {
    let (_app, launched) = launch_example("gentle-view screenshot frame test");
    let id = window_id(&launched);
    let resized = run(&["resize", &id, "640x480"]);
    assert!(
        resized.status.success(),
        "resize exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );

    let client = ScratchPng::new();
    let client_capture = screenshot_to(&id, &client, &[]);
    assert!(
        client_capture.status.success(),
        "screenshot exited with {}, stderr: {}",
        client_capture.status,
        client_capture.stderr
    );
    let client_image = decode_png(&client.path);
    assert_eq!((client_image.width, client_image.height), (640, 480));

    let frame = ScratchPng::new();
    let frame_capture = screenshot_to(&id, &frame, &["--frame"]);
    assert!(
        frame_capture.status.success(),
        "screenshot --frame exited with {}, stderr: {}",
        frame_capture.status,
        frame_capture.stderr
    );
    let frame_image = decode_png(&frame.path);
    assert!(
        frame_image.width >= client_image.width && frame_image.height >= client_image.height,
        "the whole window is at least as large as its client area, got a {}x{} frame for a {}x{} client",
        frame_image.width,
        frame_image.height,
        client_image.width,
        client_image.height
    );
}
