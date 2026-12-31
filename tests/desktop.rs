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

mod common;

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use assert_cmd::cargo::CommandCargoExt;
use base64::Engine as _;
use common::mcp::McpClient;
use serde_json::{Value, json};

/// Deadline for one `gentle-view` call: a test fails instead of hanging.
const CLI_TIMEOUT: Duration = Duration::from_secs(60);

/// How long a test waits for the window to log the input it should have
/// received: the window processes the messages after `gentle-view` returned.
const LOG_DEADLINE: Duration = Duration::from_secs(10);

/// Counter that keeps the scratch file names of parallel tests apart.
static SCRATCH: AtomicU32 = AtomicU32::new(0);

/// Serializes the desktop tests: they all share one desktop.
///
/// The desktop has one foreground window, one mouse cursor and one Z-order, and
/// these tests create and raise real windows and send real input, so two of them
/// at the same time would take the foreground from each other, cover each
/// other's windows and send input to the wrong app. Each test takes this guard
/// first and keeps it until it ends.
static DESKTOP: Mutex<()> = Mutex::new(());

fn desktop_guard() -> MutexGuard<'static, ()> {
    DESKTOP
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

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
    // Cargo may place the test runner outside `deps`. The CLI and examples
    // still share the same profile directory.
    let path = PathBuf::from(env!("CARGO_BIN_EXE_gentle-view"))
        .with_file_name("examples")
        .join(example_name());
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

#[test]
fn desktop_scenario_replays_the_documented_flow_twice() {
    let _desktop = desktop_guard();
    for _ in 0..2 {
        let (_app, launched) = launch_window("Scenario replay", &["--controls"]);
        let id = window_id(&launched);
        let output = run(&["scenario", &id, "examples/scenario.json", "--json"]);
        assert_eq!(output.status.code(), Some(0), "{}", output.stderr);
        assert_eq!(output.stderr, "");
        assert_eq!(
            serde_json::from_str::<Value>(&output.stdout).unwrap(),
            serde_json::json!({"window_id": launched["window"]["id"], "steps": 6})
        );
    }
}

#[test]
fn desktop_scenario_captures_saved_at_the_requested_size_without_overwriting() {
    let _desktop = desktop_guard();
    let (_app, launched) = launch_window("Scenario capture", &["--controls"]);
    let id = window_id(&launched);

    struct CaptureDir(PathBuf);
    impl Drop for CaptureDir {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0.join("saved.png"));
            let _ = fs::remove_dir(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!(
        "gentle-view-capture-{}-{}",
        std::process::id(),
        SCRATCH.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    let dir = CaptureDir(path);
    let args = [
        "scenario",
        &id,
        "examples/visual-scenario.json",
        "--capture-dir",
        dir.0.to_str().unwrap(),
        "--size",
        "640x480",
        "--json",
    ];
    let output = run(&args);
    assert_eq!(output.status.code(), Some(0), "{}", output.stderr);
    assert_eq!(
        serde_json::from_str::<Value>(&output.stdout).unwrap(),
        json!({"window_id": launched["window"]["id"], "steps": 4})
    );
    let saved = dir.0.join("saved.png");
    let bytes = fs::read(&saved).unwrap();
    let image = decode_png_bytes(&bytes);
    assert_eq!((image.width, image.height), (640, 480));

    let retry = run(&args);
    assert_eq!(retry.status.code(), Some(1));
    assert_eq!(retry.stdout, "");
    assert_eq!(
        retry.stderr,
        format!("gentle-view: step 4: {} already exists\n", saved.display())
    );
    assert_eq!(fs::read(saved).unwrap(), bytes);
}

#[test]
fn desktop_scenario_failed_assertion_leaves_save_untouched() {
    let _desktop = desktop_guard();
    let (_app, launched) = launch_window("Scenario failure", &["--controls"]);
    let id = window_id(&launched);
    let source = include_str!("../examples/scenario.json").replace("Cancel", "Missing");
    let file = std::env::temp_dir().join(format!("gentle-view-{}.json", std::process::id()));
    use std::io::Write;
    fs::File::create_new(&file)
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    let output = run(&["scenario", &id, file.to_str().unwrap()]);
    std::fs::remove_file(file).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, "");
    assert_eq!(
        output.stderr,
        "gentle-view: step 2: assertion failed: expected button[name=\"Missing\"] to be present\n"
    );
    let save = run(&["find", &id, r#"button[name="Save"]"#]);
    assert!(save.status.success(), "{}", save.stderr);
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
    decode_png_bytes(&data)
}

/// Decode the bytes of a PNG, whatever encoder wrote it.
fn decode_png_bytes(data: &[u8]) -> Captured {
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

/// The file `examples/test_window.rs --log` appends one line per received input
/// to.
struct ScratchLog {
    path: PathBuf,
}

impl ScratchLog {
    fn new() -> Self {
        Self {
            path: std::env::temp_dir().join(format!(
                "gentle-view-input-{}-{}.log",
                std::process::id(),
                SCRATCH.fetch_add(1, Ordering::Relaxed)
            )),
        }
    }

    fn as_arg(&self) -> &str {
        self.path.to_str().expect("the scratch path is valid utf-8")
    }

    /// Every line the window has logged so far.
    fn lines(&self) -> Vec<String> {
        fs::read_to_string(&self.path)
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// What every line starting with `prefix` says after it, in the order the
    /// window received them.
    fn payloads(&self, prefix: &str) -> Vec<String> {
        self.lines()
            .iter()
            .filter_map(|line| line.strip_prefix(prefix).map(str::to_string))
            .collect()
    }

    /// The characters the window received, joined in the order it got them.
    fn characters(&self) -> String {
        self.payloads("char ").concat()
    }

    /// The input lines, without the mouse moves the cursor makes on its way.
    fn input_lines(&self) -> Vec<String> {
        self.lines()
            .into_iter()
            .filter(|line| !line.starts_with("mouse move"))
            .collect()
    }

    /// Wait until the window logged what `done` accepts, then return every line.
    fn wait_for(&self, what: &str, done: impl Fn(&ScratchLog) -> bool) -> Vec<String> {
        let deadline = Instant::now() + LOG_DEADLINE;
        loop {
            if done(self) {
                return self.lines();
            }
            let lines = self.lines();
            if Instant::now() >= deadline {
                panic!(
                    "waited {LOG_DEADLINE:?} for {what}, but the window logged:\n{}",
                    lines.join("\n")
                );
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for ScratchLog {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// The window Windows has in the foreground right now.
#[cfg(windows)]
fn foreground_window() -> i64 {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    // SAFETY: `GetForegroundWindow` only queries the window manager.
    unsafe { GetForegroundWindow().0 as i64 }
}

#[cfg(not(windows))]
fn foreground_window() -> i64 {
    panic!("the desktop tests need Windows")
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
    let _desktop = desktop_guard();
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
    let _desktop = desktop_guard();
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
    let _desktop = desktop_guard();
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
    let _desktop = desktop_guard();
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
    let _desktop = desktop_guard();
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
    let _desktop = desktop_guard();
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
    let _desktop = desktop_guard();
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
    let _desktop = desktop_guard();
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
    let _desktop = desktop_guard();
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

#[test]
fn desktop_type_sends_unicode_text_exactly() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, launched) = launch_window("gentle-view type test", &["--log", log.as_arg()]);
    let id = window_id(&launched);
    let typed = "hola ñandú áé 🚀";

    let output = run(&["type", &id, typed]);
    assert!(
        output.status.success(),
        "type exited with {}, stderr: {}",
        output.status,
        output.stderr
    );
    assert!(
        output.stdout.contains("delivery: focus"),
        "type must report how it delivered the text, got:\n{}",
        output.stdout
    );
    log.wait_for("the typed text", |log| log.characters() == typed);
}

#[test]
fn desktop_type_json_describes_the_text_it_sent() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, launched) = launch_window("gentle-view type json test", &["--log", log.as_arg()]);
    let id = window_id(&launched);

    let output = run(&["type", &id, "hola", "--json"]);
    assert!(
        output.status.success(),
        "type --json exited with {}, stderr: {}",
        output.status,
        output.stderr
    );
    let text = output.stdout;
    let printed: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("type --json printed invalid JSON: {error}\n{text}"));
    assert_eq!(printed["action"], "type", "{text}");
    assert_eq!(printed["window_id"], id.parse::<i64>().unwrap(), "{text}");
    assert_eq!(printed["text"], "hola", "{text}");
    assert_eq!(printed["delivery"], "focus", "{text}");
    log.wait_for("the typed text", |log| log.characters() == "hola");
}

#[test]
fn desktop_type_turns_a_newline_into_enter() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, launched) = launch_window("gentle-view type enter test", &["--log", log.as_arg()]);
    let id = window_id(&launched);
    // Windows hands the app `\r` for the Enter key, and the log escapes it.
    let expected = format!("uno{}dos", '\r'.escape_debug());

    let output = run(&["type", &id, "uno\ndos"]);
    assert!(
        output.status.success(),
        "type exited with {}, stderr: {}",
        output.status,
        output.stderr
    );
    let lines = log.wait_for("the newline as Enter", |log| {
        log.characters() == expected && log.payloads("key vk=13 ").len() == 1
    });
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("key vk=13 ") && line.contains("alt=0")),
        "a newline must arrive as the Enter key, got:\n{}",
        lines.join("\n")
    );
}

#[test]
fn desktop_key_ctrl_shift_p_arrives_as_vk_p_with_both_modifiers_down() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, launched) = launch_window("gentle-view key test", &["--log", log.as_arg()]);
    let id = window_id(&launched);

    let output = run(&["key", &id, "ctrl+shift+p"]);
    assert!(
        output.status.success(),
        "key exited with {}, stderr: {}",
        output.status,
        output.stderr
    );
    assert!(
        output.stdout.contains("chords: ctrl+shift+p"),
        "key must report the chord it pressed, got:\n{}",
        output.stdout
    );
    log.wait_for("the chord", |log| !log.payloads("key vk=80 ").is_empty());
    assert_eq!(
        log.payloads("key vk=80 "),
        ["ctrl=1 shift=1 alt=0"],
        "ctrl+shift+p must arrive as VK P with ctrl and shift held"
    );
}

#[test]
fn desktop_key_sequence_arrives_in_order() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, launched) = launch_window("gentle-view key sequence test", &["--log", log.as_arg()]);
    let id = window_id(&launched);

    let output = run(&["key", &id, "ctrl+k ctrl+s"]);
    assert!(
        output.status.success(),
        "key exited with {}, stderr: {}",
        output.status,
        output.stderr
    );
    assert!(
        output.stdout.contains("chords: ctrl+k ctrl+s"),
        "key must report the sequence it pressed, got:\n{}",
        output.stdout
    );
    let lines = log.wait_for("both chords", |log| {
        log.payloads("key vk=75 ").len() == 1 && log.payloads("key vk=83 ").len() == 1
    });

    let pressed: Vec<u16> = lines
        .iter()
        .filter_map(|line| line.strip_prefix("key vk="))
        .filter_map(|line| line.split(' ').next())
        .filter_map(|virtual_key| virtual_key.parse().ok())
        .collect();
    let first = pressed
        .iter()
        .position(|virtual_key| *virtual_key == 75)
        .expect("ctrl+k arrived");
    let second = pressed
        .iter()
        .position(|virtual_key| *virtual_key == 83)
        .expect("ctrl+s arrived");
    assert!(
        first < second,
        "the sequence must arrive in order, but the window received:\n{}",
        lines.join("\n")
    );
}

#[test]
fn desktop_click_arrives_at_the_client_point_with_its_button_and_count() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, launched) = launch_window("gentle-view click test", &["--log", log.as_arg()]);
    let id = window_id(&launched);
    let resized = run(&["resize", &id, "640x480"]);
    assert!(
        resized.status.success(),
        "resize exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );

    let output = run(&[
        "click", &id, "200", "150", "--button", "right", "--count", "2",
    ]);
    assert!(
        output.status.success(),
        "click exited with {}, stderr: {}",
        output.status,
        output.stderr
    );
    assert!(
        output.stdout.contains("x: 200")
            && output.stdout.contains("y: 150")
            && output.stdout.contains("button: right")
            && output.stdout.contains("count: 2"),
        "click must report the point, button and count it sent, got:\n{}",
        output.stdout
    );
    log.wait_for("the two right clicks", |log| {
        log.payloads("mouse down right ").len() == 2
    });
    assert_eq!(
        log.payloads("mouse down right "),
        ["x=200 y=150", "x=200 y=150"],
        "both presses must arrive at the client point the command named"
    );
    assert_eq!(
        log.payloads("mouse up right "),
        ["x=200 y=150", "x=200 y=150"],
        "both releases must arrive at the client point the command named"
    );
}

#[test]
fn desktop_hover_and_drag_move_the_mouse_inside_the_window() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, launched) = launch_window("gentle-view drag test", &["--log", log.as_arg()]);
    let id = window_id(&launched);
    let resized = run(&["resize", &id, "640x480"]);
    assert!(
        resized.status.success(),
        "resize exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );

    // Move away first: Windows only posts a mouse move when the cursor actually
    // changes position, and the cursor may still be where a previous test left
    // it.
    let away = run(&["hover", &id, "20", "20"]);
    assert!(
        away.status.success(),
        "hover exited with {}, stderr: {}",
        away.status,
        away.stderr
    );
    let hovered = run(&["hover", &id, "60", "70"]);
    assert!(
        hovered.status.success(),
        "hover exited with {}, stderr: {}",
        hovered.status,
        hovered.stderr
    );
    assert!(
        hovered.stdout.contains("x: 60") && hovered.stdout.contains("y: 70"),
        "hover must report the point it moved to, got:\n{}",
        hovered.stdout
    );
    log.wait_for("the mouse to move to the point", |log| {
        log.payloads("mouse move ")
            .contains(&"x=60 y=70".to_string())
    });

    let dragged = run(&["drag", &id, "100", "120", "300", "220"]);
    assert!(
        dragged.status.success(),
        "drag exited with {}, stderr: {}",
        dragged.status,
        dragged.stderr
    );
    assert!(
        dragged.stdout.contains("from: x=100 y=120") && dragged.stdout.contains("to: x=300 y=220"),
        "drag must report where it started and ended, got:\n{}",
        dragged.stdout
    );
    log.wait_for("the drag", |log| {
        !log.payloads("mouse down left ").is_empty() && !log.payloads("mouse up left ").is_empty()
    });
    assert_eq!(
        log.payloads("mouse down left "),
        ["x=100 y=120"],
        "the drag must press at the point it was given"
    );
}

#[test]
fn desktop_scroll_arrives_with_the_expected_delta_at_the_client_center() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, launched) = launch_window("gentle-view scroll test", &["--log", log.as_arg()]);
    let id = window_id(&launched);
    let resized = run(&["resize", &id, "640x480"]);
    assert!(
        resized.status.success(),
        "resize exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );

    let output = run(&["scroll", &id, "-3"]);
    assert!(
        output.status.success(),
        "scroll exited with {}, stderr: {}",
        output.status,
        output.stderr
    );
    assert!(
        output.stdout.contains("delta_y: -3")
            && output.stdout.contains("x: 320")
            && output.stdout.contains("y: 240"),
        "scroll must report the notches and the point it scrolled at, which is the \
         middle of the 640x480 client area by default, got:\n{}",
        output.stdout
    );
    log.wait_for("the wheel", |log| !log.payloads("wheel dy=").is_empty());
    assert_eq!(
        log.payloads("wheel dy="),
        ["-360"],
        "three notches down are 3 * 120 wheel delta units"
    );
}

#[test]
fn desktop_click_outside_the_client_area_is_rejected_and_sends_nothing() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, launched) = launch_window("gentle-view click bounds test", &["--log", log.as_arg()]);
    let id = window_id(&launched);
    let resized = run(&["resize", &id, "640x480"]);
    assert!(
        resized.status.success(),
        "resize exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );

    for (x, y) in [
        ("10000", "10000"),
        ("-1", "10"),
        ("10", "-1"),
        ("640", "0"),
        ("0", "480"),
    ] {
        let output = run(&["click", &id, x, y]);
        assert!(
            !output.status.success(),
            "click at ({x}, {y}) is outside the 640x480 client area and must fail, but it \
             exited with {} and printed:\n{}",
            output.status,
            output.stdout
        );
        assert!(
            output.stderr.contains("outside the client area of window")
                && output.stderr.contains("640x480"),
            "click must say the point is outside the client area and how large it is, \
             got stderr:\n{}",
            output.stderr
        );
    }

    let output = run(&["scroll", &id, "-3", "--at", "640", "480"]);
    assert!(
        !output.status.success(),
        "scroll at a point outside the client area must fail"
    );
    assert!(
        output.stderr.contains("outside the client area of window"),
        "scroll must say the point is outside the client area, got stderr:\n{}",
        output.stderr
    );

    thread::sleep(Duration::from_millis(200));
    let input = log.input_lines();
    assert!(
        input.is_empty(),
        "a rejected point must send nothing, but the window received:\n{}",
        input.join("\n")
    );
}

#[test]
fn desktop_next_chord_does_not_reclaim_focus() {
    use gentle_view::backend::{InputDelivery, WindowHandle, active};
    let _desktop = desktop_guard();
    let (_app, target) = launch_example("gentle-view chord target");
    let (_other, other) = launch_example("gentle-view chord other");
    let other_id = window_id(&other);
    assert!(run(&["focus", &other_id]).status.success());
    let foreground = other_id.parse::<i64>().unwrap();
    assert_eq!(foreground_window(), foreground);
    let result = active().press_next_key(
        WindowHandle(window_id(&target).parse().unwrap()),
        gentle_view::keys::parse_chords("f8").unwrap()[0],
        InputDelivery::Focus,
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("stopped being the foreground window")
    );
    assert_eq!(foreground_window(), foreground);
}

#[test]
fn desktop_no_focus_input_reaches_the_window_and_keeps_the_other_foreground() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, launched) = launch_window("gentle-view no focus test", &["--log", log.as_arg()]);
    let id = window_id(&launched);
    // The window the user is working in: it keeps the focus while gentle-view
    // drives the other one.
    let (_other, other) = launch_example("gentle-view no focus other");
    let other_id = window_id(&other);
    let focused = run(&["focus", &other_id]);
    assert!(
        focused.status.success(),
        "focus exited with {}, stderr: {}",
        focused.status,
        focused.stderr
    );
    let other_handle: i64 = other_id.parse().expect("a window id is a number");
    assert_eq!(
        foreground_window(),
        other_handle,
        "the other window owns the focus"
    );

    let typed = run(&["type", &id, "hola", "--no-focus"]);
    assert!(
        typed.status.success(),
        "type --no-focus exited with {}, stderr: {}",
        typed.status,
        typed.stderr
    );
    assert!(
        typed.stdout.contains("delivery: post-message"),
        "type --no-focus must report that it posted the input, got:\n{}",
        typed.stdout
    );
    log.wait_for("the typed text", |log| log.characters() == "hola");
    assert_eq!(
        foreground_window(),
        other_handle,
        "typing without focus must not take the foreground"
    );

    let key = run(&["key", &id, "ctrl+shift+p", "--no-focus"]);
    assert_eq!(key.status.code(), Some(1));
    assert!(key.stdout.is_empty());
    assert!(key.stderr.contains("unsupported background shortcut"));
    assert_eq!(
        foreground_window(),
        other_handle,
        "a key without focus must not take the foreground"
    );

    let click = run(&["click", &id, "120", "90", "--no-focus"]);
    assert!(
        click.status.success(),
        "click --no-focus exited with {}, stderr: {}",
        click.status,
        click.stderr
    );
    log.wait_for("the click", |log| {
        !log.payloads("mouse down left ").is_empty()
    });
    // The later posted click has drained any earlier posted keys or text.
    assert!(log.payloads("key ").is_empty());
    assert_eq!(log.characters(), "hola");
    assert!(
        log.payloads("mouse down left ")
            .contains(&"x=120 y=90".to_string()),
        "the click must arrive at the client point it named, got:\n{}",
        log.lines().join("\n")
    );
    assert_eq!(
        foreground_window(),
        other_handle,
        "a click without focus must not take the foreground"
    );

    let hovered = run(&["hover", &id, "80", "60", "--no-focus"]);
    assert!(
        hovered.status.success(),
        "hover --no-focus exited with {}, stderr: {}",
        hovered.status,
        hovered.stderr
    );
    log.wait_for("the hover", |log| {
        log.payloads("mouse move ")
            .contains(&"x=80 y=60".to_string())
    });

    let dragged = run(&["drag", &id, "30", "40", "90", "110", "--no-focus"]);
    assert!(
        dragged.status.success(),
        "drag --no-focus exited with {}, stderr: {}",
        dragged.status,
        dragged.stderr
    );
    log.wait_for("the drag", |log| {
        log.payloads("mouse down left ")
            .contains(&"x=30 y=40".to_string())
            && log
                .payloads("mouse up left ")
                .contains(&"x=90 y=110".to_string())
    });

    let scrolled = run(&["scroll", &id, "-2", "--at", "100", "100", "--no-focus"]);
    assert!(
        scrolled.status.success(),
        "scroll --no-focus exited with {}, stderr: {}",
        scrolled.status,
        scrolled.stderr
    );
    log.wait_for("the wheel", |log| log.payloads("wheel dy=") == ["-240"]);
    assert_eq!(
        foreground_window(),
        other_handle,
        "input without focus must never take the foreground"
    );
}

/// The node of a `tree --json` answer whose role and name are the given ones.
fn tree_node<'a>(node: &'a Value, role: &str, name: &str) -> Option<&'a Value> {
    if node["role"].as_str() == Some(role) && node["name"].as_str() == Some(name) {
        return Some(node);
    }
    node["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|child| tree_node(child, role, name))
}

/// Launch the test window with the controls `tree` and a selector need, and
/// resize it to a known client area.
fn launch_controls(title: &str, extra: &[&str]) -> (LaunchedApp, Value, String) {
    let mut arguments = vec!["--controls"];
    arguments.extend_from_slice(extra);
    let (app, launched) = launch_window(title, &arguments);
    let id = window_id(&launched);
    let resized = run(&["resize", &id, "640x480"]);
    assert!(
        resized.status.success(),
        "resize exited with {}, stderr: {}",
        resized.status,
        resized.stderr
    );
    (app, launched, id)
}

#[cfg(windows)]
mod desktop_cooperate {
    use super::*;
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GetDlgItem, GetPhysicalCursorPos, GetWindow, GetWindowRect, HWND_TOP,
        IsWindowVisible, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WindowFromPoint,
    };

    const SAVE: &str = r#"button[name="Save"]"#;
    const SAVED: &str = r#"button[name="Saved"]"#;

    fn position(id: &str, x: i32) -> HWND {
        let window = HWND(id.parse::<isize>().unwrap() as *mut _);
        // SAFETY: only reposition the fixture launched by this test.
        unsafe {
            SetWindowPos(
                window,
                None,
                x,
                40,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
            )
            .unwrap();
        }
        window
    }

    fn focus(id: &str) {
        let result = run(&["focus", id]);
        assert!(result.status.success(), "{}", result.stderr);
        assert_eq!(foreground_window(), id.parse::<i64>().unwrap());
    }

    fn cursor() -> POINT {
        let mut point = POINT::default();
        // SAFETY: the output points to a live local.
        unsafe { GetPhysicalCursorPos(&mut point).unwrap() };
        point
    }

    fn preview_line(id: &str) -> String {
        format!("gentle-view: preview window {id} at x=8 y=8 width=88 height=26\n")
    }

    fn verified(id: &str, result: CliRun) {
        assert_eq!(result.status.code(), Some(0), "{}", result.stderr);
        assert_eq!(result.stderr, preview_line(id));
        let expected = json!({"window_id": id.parse::<i64>().unwrap(), "verified": true});
        assert_eq!(result.stdout, format!("{expected:#}\n"));
        let saved = run(&["find", id, SAVED]);
        assert!(saved.status.success(), "{}", saved.stderr);
    }

    // Observe the popup immediately above our fixture, not arbitrary desktop
    // pixels. Hit-test an opaque arm rather than the marker's transparent hole.
    fn during_preview(window: HWND, args: &[&str], observe: impl FnOnce(POINT)) -> CliRun {
        // SAFETY: compare physical window rectangles on this test thread only.
        let prior =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let mut bounds = RECT::default();
        // SAFETY: query only our fixture's native Save button and its geometry.
        let button = unsafe { GetDlgItem(Some(window), 1001).unwrap() };
        unsafe { GetWindowRect(button, &mut bounds).unwrap() };
        let x = (bounds.left + bounds.right) / 2;
        let y = (bounds.top + bounds.bottom) / 2;
        let visible = || unsafe {
            let Ok(popup) = GetWindow(window, GW_HWNDPREV) else {
                return false;
            };
            let mut rect = RECT::default();
            IsWindowVisible(popup).as_bool()
                && GetWindowRect(popup, &mut rect).is_ok()
                && (rect.left, rect.top, rect.right, rect.bottom)
                    == (x - 16, y - 16, x + 17, y + 17)
        };
        let before = cursor();
        let result = thread::scope(|scope| {
            let cli = scope.spawn(|| run(args));
            while !cli.is_finished() && !visible() {
                thread::sleep(Duration::from_millis(10));
            }
            let seen = visible();
            if seen {
                // SAFETY: read-only Z-order and hit tests on the fixture.
                let popup = unsafe { GetWindow(window, GW_HWNDPREV).unwrap() };
                assert_ne!(foreground_window(), popup.0 as i64, "marker took focus");
                assert_eq!(unsafe { WindowFromPoint(POINT { x: x + 10, y }) }, button);
                observe(before);
            }
            let result = cli.join().unwrap();
            assert!(seen, "missing preview: {}", result.stderr);
            assert!(!visible(), "preview remained after exit");
            result
        });
        unsafe { SetThreadDpiAwarenessContext(prior) };
        result
    }

    #[test]
    fn background_save_preserves_foreground_and_pointer() {
        let _desktop = desktop_guard();
        let (_app, _, id) = launch_controls("Cooperative Save", &[]);
        let window = position(&id, 20);
        let (_other, launched) = launch_example("Cooperative foreground");
        let front = window_id(&launched);
        position(&front, 360);
        focus(&front);
        let before = cursor();
        let args = ["cooperate", &id, SAVE, "--expect", SAVED, "--json"];
        let result = during_preview(window, &args, |physical_before| {
            assert_eq!(foreground_window(), front.parse::<i64>().unwrap());
            assert_eq!(cursor(), physical_before);
        });
        assert_eq!(foreground_window(), front.parse::<i64>().unwrap());
        assert_eq!(cursor(), before);
        verified(&id, result);
    }

    #[test]
    fn covered_button_pauses_without_dispatch() {
        let _desktop = desktop_guard();
        let (_app, _, id) = launch_controls("Covered Save", &[]);
        position(&id, 20);
        let (_other, launched) = launch_example("Covering Save");
        let front = window_id(&launched);
        position(&front, 20);
        focus(&front);
        let result = run(&["cooperate", &id, SAVE, "--expect", SAVED, "--json"]);
        assert_covered(&id, result);
    }

    #[test]
    fn foreground_takeover_interrupts_background_save() {
        let _desktop = desktop_guard();
        let log = ScratchLog::new();
        let (_app, _, id) = launch_controls("Interrupted Save", &["--log", log.as_arg()]);
        let window = position(&id, 20);
        let (_other, launched) = launch_example("Initial foreground");
        let front = window_id(&launched);
        position(&front, 360);
        focus(&front);
        let args = ["cooperate", &id, SAVE, "--expect", SAVED, "--json"];
        let result = during_preview(window, &args, |_| {
            focus(&id);
            thread::sleep(Duration::from_millis(100));
            focus(&front);
        });
        assert_activity(&id, result);
        assert!(!log.lines().iter().any(|line| line.starts_with("command ")));
    }

    #[test]
    fn sibling_covering_save_during_preview_pauses_without_dispatch() {
        check_sibling(false);
        check_sibling(true);
    }

    fn check_sibling(disabled: bool) {
        let _desktop = desktop_guard();
        let log = ScratchLog::new();
        let (_app, _, id) = launch_controls("Sibling over Save", &["--log", log.as_arg()]);
        let window = position(&id, 20);
        focus(&id);
        let args = ["cooperate", &id, SAVE, "--expect", SAVED, "--json"];
        let result = during_preview(window, &args, |_| {
            // SAFETY: move only our fixture's Cancel button to Save's client origin.
            unsafe {
                let cancel = GetDlgItem(Some(window), 1002).unwrap();
                if disabled {
                    use windows::Win32::UI::Input::KeyboardAndMouse::{
                        EnableWindow, IsWindowEnabled,
                    };
                    let _ = EnableWindow(cancel, false);
                    assert!(!IsWindowEnabled(cancel).as_bool());
                }
                SetWindowPos(
                    cancel,
                    Some(HWND_TOP),
                    8,
                    8,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE,
                )
                .unwrap();
            }
        });
        assert_covered(&id, result);
        assert!(!log.lines().iter().any(|line| line.starts_with("command ")));
    }

    fn assert_covered(id: &str, result: CliRun) {
        assert_eq!(result.status.code(), Some(1), "{}", result.stderr);
        assert_eq!(result.stdout, "");
        assert_eq!(
            result.stderr,
            format!(
                "{}gentle-view: paused before dispatch: agent marker target is covered or off screen; inspect and explicitly rerun to resume\n",
                preview_line(id)
            )
        );
        let untouched = run(&["find", id, SAVE]);
        assert!(untouched.status.success(), "{}", untouched.stderr);
    }

    #[test]
    fn shared_activity_pauses_until_explicit_rerun() {
        let _desktop = desktop_guard();
        let (_app, _, id) = launch_controls("Cooperative shared Save", &[]);
        let window = position(&id, 20);
        focus(&id);
        let args = [
            "cooperate",
            &id,
            SAVE,
            "--expect",
            SAVED,
            "--json",
            "--shared",
        ];
        let moved = run(&["hover", &id, "180", "180"]);
        assert!(moved.status.success(), "{}", moved.stderr);
        let result = during_preview(window, &args, |_| {
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput,
            };
            // SetCursorPos alone need not advance the Windows last-input time.
            // Send one small mouse movement over the empty fixture client area.
            let movement = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 1,
                        dwFlags: MOUSEEVENTF_MOVE,
                        ..Default::default()
                    },
                },
            };
            assert_eq!(foreground_window(), id.parse::<i64>().unwrap());
            // SAFETY: the event array is initialized; check the recipient first.
            unsafe {
                assert_eq!(WindowFromPoint(cursor()), window);
                assert_eq!(SendInput(&[movement], size_of::<INPUT>() as i32), 1);
            }
        });
        assert_activity(&id, result);
        verified(&id, run(&args));
    }

    fn assert_activity(id: &str, result: CliRun) {
        assert_eq!(result.status.code(), Some(1), "{}", result.stderr);
        assert_eq!(result.stdout, "");
        assert_eq!(
            result.stderr,
            format!(
                "{}gentle-view: paused before dispatch: input activity or target changed; inspect and explicitly rerun to resume\n",
                preview_line(id)
            )
        );
        let untouched = run(&["find", id, SAVE]);
        assert!(untouched.status.success(), "{}", untouched.stderr);
    }
}

#[cfg(windows)]
#[test]
fn desktop_no_focus_select_all_in_an_explicit_edit_via_cli_and_mcp() {
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
    use windows::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RMENU,
        VK_RSHIFT, VK_RWIN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetCursorPos, GetDlgItem, GetGUIThreadInfo, SMTO_ABORTIFHUNG,
        SendMessageTimeoutW, WM_GETTEXT, WM_SETTEXT,
    };

    let _desktop = desktop_guard();
    let (_back, _, back) = launch_controls("gentle-view background Edit", &[]);
    let (_front, _, front) = launch_controls("gentle-view foreground Edit", &[]);
    let mut client = McpClient::start();
    let clicked = run(&["click", &front, "50", "55"]);
    assert!(clicked.status.success(), "{}", clicked.stderr);

    // SAFETY: only address our two fixtures. Windows marshals the system
    // messages across processes; buffers live through each synchronous call.
    let edit = |id: &str| unsafe {
        GetDlgItem(Some(HWND(id.parse::<isize>().unwrap() as *mut _)), 1003).unwrap()
    };
    let target = edit(&back);
    let active = edit(&front);
    let id = target.0 as i64;
    let message = |hwnd, msg, w, l| {
        let mut result = 0;
        let sent = unsafe {
            SendMessageTimeoutW(
                hwnd,
                msg,
                WPARAM(w),
                LPARAM(l),
                SMTO_ABORTIFHUNG,
                1000,
                Some(&mut result),
            )
        };
        assert_ne!(sent.0, 0);
        result
    };
    let state = |hwnd| {
        let mut text = [0u16; 64];
        let n = message(hwnd, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize);
        let selection = message(hwnd, EM_GETSEL, 0, 0);
        (String::from_utf16(&text[..n]).unwrap(), selection)
    };
    let foreground = || {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let mut cursor = POINT::default();
        let keys = [
            VK_LCONTROL,
            VK_RCONTROL,
            VK_LSHIFT,
            VK_RSHIFT,
            VK_LMENU,
            VK_RMENU,
            VK_LWIN,
            VK_RWIN,
        ];
        // SAFETY: query only the foreground thread and desktop input state.
        unsafe {
            GetGUIThreadInfo(0, &mut info).unwrap();
            GetCursorPos(&mut cursor).unwrap();
            assert_eq!(foreground_window(), front.parse::<i64>().unwrap());
            assert_eq!(info.hwndFocus, active);
            let held = keys.map(|key| GetAsyncKeyState(key.0 as i32) < 0);
            (state(active), cursor.x, cursor.y, held)
        }
    };
    let empty = run(&["key", &id.to_string(), "ctrl+a", "--no-focus"]);
    assert_eq!(empty.status.code(), Some(1));
    assert!(empty.stderr.contains("cannot verify select-all"));
    assert_eq!(state(target), (String::new(), 0));

    for (hwnd, value) in [(active, "front"), (target, "behind")] {
        let text: Vec<_> = value.encode_utf16().chain([0]).collect();
        assert_ne!(message(hwnd, WM_SETTEXT, 0, text.as_ptr() as isize), 0);
    }
    message(active, EM_SETSEL, 1, 3);
    let before = foreground();
    assert_eq!(before.0, ("front".into(), 1 | (3 << 16)));

    for mcp in [false, true] {
        message(target, EM_SETSEL, 2, 2);
        let initial = state(target);
        assert_eq!(initial, ("behind".into(), 2 | (2 << 16)));
        for (window, chords, success) in [
            (back.parse::<i64>().unwrap(), "ctrl+a", false),
            (id, "ctrl+a enter", false),
            (id, "ctrl+shift+p", false),
            (id, "ctrl+a", true),
        ] {
            let output = if mcp {
                let result = client.call_tool(
                    "press_keys",
                    json!({"window_id": window, "chords": chords, "no_focus": true}),
                );
                assert_eq!(result["isError"], !success, "{result}");
                tool_text(&result)
            } else {
                let result = run(&["key", &window.to_string(), chords, "--no-focus"]);
                assert_eq!(result.status.success(), success, "{}", result.stderr);
                if success {
                    result.stdout
                } else {
                    result.stderr
                }
            };
            if success {
                assert!(output.contains("delivery: edit-select-all"), "{output}");
                assert_eq!(state(target), ("behind".into(), 6 << 16));
            } else {
                assert!(
                    output.contains("unsupported background shortcut"),
                    "{output}"
                );
                assert_eq!(state(target), initial);
            }
            assert_eq!(foreground(), before);
        }
    }
}

#[test]
fn desktop_tree_lists_the_controls_with_their_role_name_and_client_bounds() {
    let _desktop = desktop_guard();
    let (_app, _launched, id) = launch_controls("gentle-view controls tree test", &[]);

    let printed = run(&["tree", &id, "--json"]);
    assert!(
        printed.status.success(),
        "tree --json exited with {}, stderr: {}",
        printed.status,
        printed.stderr
    );
    let text = printed.stdout;
    let tree: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("tree --json printed invalid JSON: {error}\n{text}"));

    assert_eq!(tree["window_id"], id.parse::<i64>().unwrap(), "{text}");
    assert_eq!(
        tree["truncated"], false,
        "a small window has a complete tree, got:\n{text}"
    );
    assert!(
        tree["nodes"].as_u64().unwrap_or(0) >= 5,
        "the tree holds the window element and its four controls, got:\n{text}"
    );
    assert_eq!(
        tree["root"]["role"], "Window",
        "the root of the tree is the window element, got:\n{text}"
    );

    let save = tree_node(&tree["root"], "Button", "Save")
        .unwrap_or_else(|| panic!("tree must list the Save button, got:\n{text}"));
    assert_eq!(save["enabled"], true, "the button is enabled:\n{text}");
    assert_eq!(save["focused"], false, "nothing has the focus:\n{text}");
    assert_eq!(save["offscreen"], false, "the button is on screen:\n{text}");
    assert!(
        save["automation_id"].is_string() && save["class_name"].is_string(),
        "every element reports its automation id and class name, got:\n{text}"
    );
    assert!(
        save["class_name"]
            .as_str()
            .is_some_and(|name| !name.is_empty()),
        "a Win32 button reports its window class, got:\n{text}"
    );
    assert!(
        tree_node(&tree["root"], "CheckBox", "Enable").is_some(),
        "the checkbox is exposed as a checkbox, got:\n{text}"
    );
    assert!(
        tree_node(&tree["root"], "Edit", "").is_some(),
        "the text field is exposed as an edit, got:\n{text}"
    );

    // Bounds are client-area physical pixels: the same numbers a screenshot of
    // the client area has, so a selector and a click agree.
    let bounds = &save["bounds"];
    let (x, y, width, height) = (
        bounds["x"].as_i64().expect("a numeric x"),
        bounds["y"].as_i64().expect("a numeric y"),
        bounds["width"].as_u64().expect("a numeric width"),
        bounds["height"].as_u64().expect("a numeric height"),
    );
    assert!(
        width > 0 && height > 0,
        "the button has a size, got:\n{text}"
    );
    assert!(
        x >= 0 && y >= 0 && x + width as i64 <= 640 && y + height as i64 <= 480,
        "the bounds of the button must be inside the 640x480 client area, got x={x} y={y} \
         width={width} height={height}"
    );

    let shot = ScratchPng::new();
    let captured = screenshot_to(&id, &shot, &[]);
    assert!(
        captured.status.success(),
        "screenshot exited with {}, stderr: {}",
        captured.status,
        captured.stderr
    );
    let image = decode_png(&shot.path);
    assert!(
        x + width as i64 <= image.width as i64 && y + height as i64 <= image.height as i64,
        "the reported bounds must fit in the {}x{} screenshot, got x={x} y={y} width={width} \
         height={height}",
        image.width,
        image.height
    );

    // The plain text form is an indented outline.
    let outline = run(&["tree", &id]);
    assert!(
        outline.status.success(),
        "tree exited with {}, stderr: {}",
        outline.status,
        outline.stderr
    );
    let outline = outline.stdout;
    let line = outline
        .lines()
        .find(|line| line.contains("Button \"Save\""))
        .unwrap_or_else(|| panic!("the outline must hold the Save button, got:\n{outline}"));
    assert!(
        line.starts_with("  "),
        "a control of the window is indented under it, got:\n{outline}"
    );
    assert!(
        line.contains(&format!(
            "bounds: x={x} y={y} width={width} height={height}"
        )),
        "the outline prints the same bounds as the JSON, got:\n{outline}"
    );
    assert!(
        !outline.contains("truncated"),
        "a complete tree is not reported as truncated, got:\n{outline}"
    );
}

#[test]
fn desktop_tree_reports_truncation_instead_of_dropping_elements_silently() {
    let _desktop = desktop_guard();
    let (_app, _launched, id) = launch_controls("gentle-view controls depth test", &[]);

    let shallow = run(&["tree", &id, "--depth", "0"]);
    assert!(
        shallow.status.success(),
        "tree --depth 0 exited with {}, stderr: {}",
        shallow.status,
        shallow.stderr
    );
    let outline = shallow.stdout;
    assert!(
        outline.contains("truncated: true") && outline.contains("--depth"),
        "a read that stopped at the depth limit is reported as truncated, got:\n{outline}"
    );
    assert!(
        !outline.contains("Button \"Save\""),
        "depth 0 reads the window element alone, got:\n{outline}"
    );

    let capped = run(&["tree", &id, "--max-nodes", "2", "--json"]);
    assert!(
        capped.status.success(),
        "tree --max-nodes exited with {}, stderr: {}",
        capped.status,
        capped.stderr
    );
    let text = capped.stdout;
    let tree: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("tree --max-nodes printed invalid JSON: {error}\n{text}"));
    assert_eq!(tree["nodes"], 2, "two elements were read, got:\n{text}");
    assert_eq!(
        tree["truncated"], true,
        "a read that hit the element cap is reported as truncated, got:\n{text}"
    );
}

#[test]
fn desktop_find_prints_the_matching_element_and_reports_none_or_several() {
    let _desktop = desktop_guard();
    let (_app, _launched, id) = launch_controls("gentle-view controls find test", &[]);

    let found = run(&["find", &id, "Button[name=\"Save\"]"]);
    assert!(
        found.status.success(),
        "find exited with {}, stderr: {}",
        found.status,
        found.stderr
    );
    assert!(
        found.stdout.contains("Button \"Save\"") && found.stdout.contains("bounds: x="),
        "find must print the match with its bounds, got:\n{}",
        found.stdout
    );

    let printed = run(&["find", &id, "Button[name=\"Save\"]", "--json"]);
    assert!(
        printed.status.success(),
        "find --json exited with {}, stderr: {}",
        printed.status,
        printed.stderr
    );
    let text = printed.stdout;
    let matches: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("find --json printed invalid JSON: {error}\n{text}"));
    let matches = matches
        .as_array()
        .unwrap_or_else(|| panic!("find --json must print an array, got:\n{text}"));
    assert_eq!(matches.len(), 1, "one button is called Save, got:\n{text}");
    assert_eq!(matches[0]["role"], "Button", "{text}");
    assert_eq!(matches[0]["name"], "Save", "{text}");
    assert!(
        matches[0]["bounds"]["width"]
            .as_u64()
            .is_some_and(|w| w > 0),
        "the match carries the bounds of the element, got:\n{text}"
    );

    let several = run(&["find", &id, "Button"]);
    assert!(
        several.status.success(),
        "find of a role with two matches exited with {}, stderr: {}",
        several.status,
        several.stderr
    );
    assert!(
        several.stdout.contains("Button \"Save\"") && several.stdout.contains("Button \"Cancel\""),
        "find prints every match, got:\n{}",
        several.stdout
    );

    let none = run(&["find", &id, "[name=\"no control is called this\"]"]);
    assert!(
        !none.status.success(),
        "find without a match must fail, but it printed:\n{}",
        none.stdout
    );
    assert!(
        none.stderr
            .contains(&format!("no element of window {id} matches"))
            && none.stderr.contains("the tree holds")
            && none.stderr.contains("Button \"Save\""),
        "find must say what the tree does hold, got stderr:\n{}",
        none.stderr
    );
}

#[test]
fn desktop_click_selector_clicks_the_middle_of_the_matched_element() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, _launched, id) =
        launch_controls("gentle-view click selector test", &["--log", log.as_arg()]);

    let printed = run(&["find", &id, "Button[name=\"Save\"]", "--json"]);
    assert!(
        printed.status.success(),
        "find --json exited with {}, stderr: {}",
        printed.status,
        printed.stderr
    );
    let text = printed.stdout;
    let matches: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("find --json printed invalid JSON: {error}\n{text}"));
    let bounds = &matches[0]["bounds"];
    let center = (
        bounds["x"].as_i64().expect("a numeric x") + bounds["width"].as_i64().expect("a width") / 2,
        bounds["y"].as_i64().expect("a numeric y")
            + bounds["height"].as_i64().expect("a height") / 2,
    );

    let clicked = run(&["click", &id, "--selector", "Button[name=\"Save\"]"]);
    assert!(
        clicked.status.success(),
        "click --selector exited with {}, stderr: {}",
        clicked.status,
        clicked.stderr
    );
    assert!(
        clicked
            .stdout
            .contains(&format!("x: {}\ny: {}", center.0, center.1)),
        "click --selector must report the middle of the element ({}, {}), got:\n{}",
        center.0,
        center.1,
        clicked.stdout
    );

    log.wait_for("the button press", |log| {
        log.lines().iter().any(|line| line == "command save")
    });
    assert!(
        !log.lines().iter().any(|line| line == "command cancel"),
        "only the matched element is clicked, got:\n{}",
        log.lines().join("\n")
    );
}

#[test]
fn desktop_click_selector_needs_nth_when_several_elements_match() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, _launched, id) =
        launch_controls("gentle-view click ambiguous test", &["--log", log.as_arg()]);

    let ambiguous = run(&["click", &id, "--selector", "Button"]);
    assert!(
        !ambiguous.status.success(),
        "a selector with several matches must not click anything, but it printed:\n{}",
        ambiguous.stdout
    );
    // The tree also holds the title-bar buttons of the window, so `Button`
    // matches those too; what this test needs is that every match is listed and
    // that the command refuses to guess.
    assert!(
        ambiguous.stderr.contains("elements of window")
            && ambiguous.stderr.contains("Button \"Save\"")
            && ambiguous.stderr.contains("Button \"Cancel\"")
            && ambiguous.stderr.contains("--nth"),
        "click must list what matched and how to pick one, got stderr:\n{}",
        ambiguous.stderr
    );
    thread::sleep(Duration::from_millis(200));
    assert!(
        log.input_lines().is_empty(),
        "an ambiguous selector must send nothing, but the window received:\n{}",
        log.input_lines().join("\n")
    );

    let chosen = run(&["click", &id, "--selector", "Button", "--nth", "1"]);
    assert!(
        chosen.status.success(),
        "click --nth 1 exited with {}, stderr: {}",
        chosen.status,
        chosen.stderr
    );
    log.wait_for("the second button press", |log| {
        log.lines().iter().any(|line| line == "command cancel")
    });
}

#[test]
fn desktop_invoke_presses_the_button_without_the_mouse() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let (_app, _launched, id) =
        launch_controls("gentle-view invoke test", &["--log", log.as_arg()]);

    let invoked = run(&["invoke", &id, "Button[name=\"Save\"]"]);
    assert!(
        invoked.status.success(),
        "invoke exited with {}, stderr: {}",
        invoked.status,
        invoked.stderr
    );
    assert!(
        invoked.stdout.contains("invoked: Button \"Save\""),
        "invoke must report the element it pressed, got:\n{}",
        invoked.stdout
    );
    log.wait_for("the invoked button", |log| {
        log.lines().iter().any(|line| line == "command save")
    });
    assert!(
        !log.lines()
            .iter()
            .any(|line| line.starts_with("mouse down")),
        "invoke uses the Invoke pattern, not the mouse button, but the window received:\n{}",
        log.lines().join("\n")
    );
}

#[test]
fn desktop_mcp_get_tree_find_elements_and_click_element() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let mut client = McpClient::start();
    let (_app, id) = mcp_launch(
        &mut client,
        "gentle-view mcp tree test",
        &["--controls", "--log", log.as_arg()],
    );
    let resized = client.call_tool("resize", json!({"window_id": id, "size": "640x480"}));
    assert_tool_ok(&resized, "resize");

    let tree = client.call_tool("get_tree", json!({"window_id": id}));
    assert_tool_ok(&tree, "get_tree");
    let tree = tool_json(&tree);
    assert_eq!(
        tree["truncated"], false,
        "get_tree reports whether the read was complete, got:\n{tree}"
    );
    assert!(
        tree_node(&tree["root"], "Button", "Save").is_some(),
        "get_tree must return the accessibility tree, got:\n{tree}"
    );

    let found = client.call_tool(
        "find_elements",
        json!({"window_id": id, "selector": "[name=\"Save\"]"}),
    );
    assert_tool_ok(&found, "find_elements");
    let found = tool_json(&found);
    let found = found
        .as_array()
        .unwrap_or_else(|| panic!("find_elements answers with an array, got:\n{found}"));
    assert_eq!(
        found.len(),
        1,
        "one element is called Save, got:\n{found:?}"
    );
    assert_eq!(found[0]["name"], "Save", "{found:?}");

    let clicked = client.call_tool(
        "click_element",
        json!({"window_id": id, "selector": "[name=\"Save\"]"}),
    );
    assert_tool_ok(&clicked, "click_element");
    log.wait_for("the button press", |log| {
        log.lines().iter().any(|line| line == "command save")
    });

    let invoked = client.call_tool(
        "invoke_element",
        json!({"window_id": id, "selector": "[name=\"Cancel\"]"}),
    );
    assert_tool_ok(&invoked, "invoke_element");
    log.wait_for("the invoked button", |log| {
        log.lines().iter().any(|line| line == "command cancel")
    });
}

/// Fail unless a tool call answered successfully.
fn assert_tool_ok(result: &Value, what: &str) {
    assert_eq!(
        result["isError"], false,
        "{what} must succeed, but the tool answered:\n{result}"
    );
}

/// Everything a tool result says as text.
fn tool_text(result: &Value) -> String {
    result["content"]
        .as_array()
        .unwrap_or_else(|| panic!("a tool result carries content, got:\n{result}"))
        .iter()
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<&str>>()
        .join("\n")
}

/// The JSON a tool answered with, when it describes its answer as JSON.
fn tool_json(result: &Value) -> Value {
    let text = tool_text(result);
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("the tool must answer with JSON, got:\n{text}\n({error})"))
}

/// Start the test window through the MCP `launch` tool and return the app plus
/// the window it opened, so no window outlives the test.
fn mcp_launch(client: &mut McpClient, title: &str, extra: &[&str]) -> (LaunchedApp, i64) {
    let example = example_exe();
    let example = example.to_str().expect("the example path is valid utf-8");
    let mut args: Vec<&str> = extra.to_vec();
    args.push(title);

    let launched = client.call_tool(
        "launch",
        json!({"program": example, "args": args, "timeout": 30}),
    );
    assert_tool_ok(&launched, "launch");
    let launched = tool_json(&launched);
    let pid = launched["pid"]
        .as_u64()
        .unwrap_or_else(|| panic!("launch must report the pid it started, got:\n{launched}"))
        as u32;
    let id = launched["window"]["id"]
        .as_i64()
        .unwrap_or_else(|| panic!("launch must report the window it found, got:\n{launched}"));
    assert!(
        pid > 0 && id != 0,
        "launch must report real ids, got:\n{launched}"
    );
    (LaunchedApp { pid }, id)
}

#[test]
fn desktop_mcp_screenshot_returns_the_client_area_as_an_image() {
    let _desktop = desktop_guard();
    let mut client = McpClient::start();
    let (_app, id) = mcp_launch(&mut client, "gentle-view mcp screenshot test", &[]);

    let resized = client.call_tool("resize", json!({"window_id": id, "size": "640x480"}));
    assert_tool_ok(&resized, "resize");
    let geometry = tool_json(&resized);
    assert_eq!(
        geometry["client_size"]["width"].as_u64(),
        Some(640),
        "resize must set the client width, got:\n{geometry}"
    );
    assert_eq!(
        geometry["client_size"]["height"].as_u64(),
        Some(480),
        "resize must set the client height, got:\n{geometry}"
    );

    let shot = client.call_tool("screenshot", json!({"window_id": id}));
    assert_tool_ok(&shot, "screenshot");
    let text = tool_text(&shot);
    assert!(
        text.contains(&format!("window_id: {id}"))
            && text.contains("width: 640")
            && text.contains("height: 480"),
        "screenshot must describe the window and the size it captured in the client area, got:\n{text}"
    );

    let image = shot["content"]
        .as_array()
        .expect("a tool result carries content")
        .iter()
        .find(|block| block["type"] == "image")
        .unwrap_or_else(|| panic!("screenshot must return the PNG as an image, got:\n{shot}"));
    assert_eq!(
        image["mimeType"], "image/png",
        "the image is a PNG:\n{shot}"
    );
    let data = image["data"]
        .as_str()
        .unwrap_or_else(|| panic!("the image carries its PNG data, got:\n{shot}"));
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .expect("the image data is base64");
    assert!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "the image data must be a PNG, got {} bytes instead",
        bytes.len()
    );

    let captured = decode_png_bytes(&bytes);
    assert_eq!(
        (captured.width, captured.height),
        (640, 480),
        "the image must be the client area `resize` set, but it is {}x{}",
        captured.width,
        captured.height
    );
    captured.assert_painted_regions();
}

#[test]
fn desktop_mcp_type_text_reaches_the_window() {
    let _desktop = desktop_guard();
    let log = ScratchLog::new();
    let mut client = McpClient::start();
    let (_app, id) = mcp_launch(
        &mut client,
        "gentle-view mcp type test",
        &["--log", log.as_arg()],
    );
    let typed = "hola ñandú 🚀";

    let result = client.call_tool("type_text", json!({"window_id": id, "text": typed}));
    assert_tool_ok(&result, "type_text");
    assert!(
        tool_text(&result).contains("delivery: focus"),
        "type_text must report how it delivered the text, got:\n{result}"
    );

    log.wait_for("the typed text", |log| log.characters() == typed);
}
