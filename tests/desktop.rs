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
use std::path::PathBuf;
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
    let example = example_exe();
    let example = example.to_str().expect("the example path is valid utf-8");
    let launched = run(&["launch", "--json", "--", example, title]);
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
