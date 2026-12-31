//! Behaviour of the `gentle-view` binary as agents and humans use it.

use std::process::Output;

use assert_cmd::cargo::CommandCargoExt;
use predicates::prelude::*;
use serde_json::Value;

/// Capabilities `doctor` reports, as they appear in the plain-text output.
const CAPABILITIES: [&str; 6] = [
    "window listing",
    "launch",
    "focus/resize",
    "capture",
    "input",
    "accessibility",
];

fn run(args: &[&str]) -> Output {
    let mut command = std::process::Command::cargo_bin("gentle-view").expect("binary is built");
    command
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("failed to run gentle-view {args:?}: {error}"))
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn version_prints_name_and_version_and_exits_zero() {
    let output = run(&["--version"]);

    assert!(
        output.status.success(),
        "--version exited with {}, stderr: {}",
        output.status,
        stderr(&output)
    );
    assert_eq!(
        stdout(&output).trim(),
        format!("gentle-view {}", env!("CARGO_PKG_VERSION")),
        "--version must print the package name and version"
    );
}

#[test]
fn help_exits_zero_and_lists_the_doctor_command() {
    let output = run(&["--help"]);

    assert!(
        output.status.success(),
        "--help exited with {}, stderr: {}",
        output.status,
        stderr(&output)
    );
    assert!(
        stdout(&output).contains("doctor"),
        "--help must document the doctor command, got:\n{}",
        stdout(&output)
    );
}

#[test]
fn doctor_exits_zero_and_mentions_every_capability() {
    let output = run(&["doctor"]);

    assert!(
        output.status.success(),
        "doctor exited with {}, stderr: {}",
        output.status,
        stderr(&output)
    );

    let text = stdout(&output);
    for capability in CAPABILITIES {
        assert!(
            text.contains(capability),
            "doctor output does not mention the {capability} capability, got:\n{text}"
        );
    }
}

#[test]
fn doctor_reports_os_arch_and_backend() {
    let output = run(&["doctor"]);

    assert!(
        output.status.success(),
        "doctor exited with {}, stderr: {}",
        output.status,
        stderr(&output)
    );

    let text = stdout(&output);
    for field in ["os", "arch", "backend"] {
        assert!(
            text.contains(field),
            "doctor output has no {field} line, got:\n{text}"
        );
    }
}

#[test]
fn doctor_json_prints_one_object_with_os_arch_backend_and_capabilities() {
    let output = run(&["doctor", "--json"]);

    assert!(
        output.status.success(),
        "doctor --json exited with {}, stderr: {}",
        output.status,
        stderr(&output)
    );

    let text = stdout(&output);
    let value: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("doctor --json printed invalid JSON: {error}\n{text}"));
    let object = value
        .as_object()
        .unwrap_or_else(|| panic!("doctor --json must print one JSON object, got:\n{text}"));

    for key in ["os", "arch", "backend", "capabilities"] {
        assert!(
            object.contains_key(key),
            "doctor --json object has no {key} key, got:\n{text}"
        );
    }

    let capabilities = object["capabilities"]
        .as_array()
        .unwrap_or_else(|| panic!("capabilities must be a JSON array, got:\n{text}"));
    assert_eq!(
        capabilities.len(),
        CAPABILITIES.len(),
        "capabilities must have one entry per reported capability, got:\n{text}"
    );
    for capability in capabilities {
        let entry = capability
            .as_object()
            .unwrap_or_else(|| panic!("each capability must be an object, got:\n{text}"));
        for key in ["name", "status"] {
            assert!(
                entry.contains_key(key),
                "capability entry has no {key} key, got:\n{text}"
            );
        }
    }
}

#[test]
fn unknown_subcommand_exits_non_zero_with_a_message_on_stderr() {
    let output = run(&["not-a-command"]);

    assert!(
        !output.status.success(),
        "an unknown subcommand must fail, but it exited with {}",
        output.status
    );
    assert!(
        predicate::str::is_empty().not().eval(&stderr(&output)),
        "an unknown subcommand must explain itself on stderr"
    );
}

#[test]
fn doctor_reports_every_capability_as_implemented() {
    let output = run(&["doctor"]);

    assert!(
        output.status.success(),
        "doctor exited with {}, stderr: {}",
        output.status,
        stderr(&output)
    );

    let text = stdout(&output);
    for capability in CAPABILITIES {
        assert!(
            text.contains(&format!("  {capability}: implemented")),
            "doctor must report {capability} as implemented, got:\n{text}"
        );
    }
}

#[test]
fn doctor_json_reports_the_status_of_every_capability() {
    let output = run(&["doctor", "--json"]);

    assert!(
        output.status.success(),
        "doctor --json exited with {}, stderr: {}",
        output.status,
        stderr(&output)
    );

    let text = stdout(&output);
    let report: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("doctor --json printed invalid JSON: {error}\n{text}"));
    let capabilities = report["capabilities"]
        .as_array()
        .unwrap_or_else(|| panic!("capabilities must be a JSON array, got:\n{text}"));

    let status = |name: &str| -> String {
        capabilities
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap_or_else(|| panic!("doctor --json has no {name} capability, got:\n{text}"))["status"]
            .as_str()
            .unwrap_or_else(|| panic!("the status must be a string, got:\n{text}"))
            .to_string()
    };

    for name in [
        "window_listing",
        "launch",
        "window_control",
        "capture",
        "input",
        "accessibility",
    ] {
        assert_eq!(status(name), "implemented", "{name} must be implemented");
    }
}

#[cfg(windows)]
#[test]
fn doctor_distinguishes_backend_support_from_live_readiness() {
    let plain = run(&["doctor"]);
    let json = run(&["doctor", "--json"]);
    for output in [&plain, &json] {
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(stderr(output), "");
    }
    let report: Value = serde_json::from_slice(&json.stdout).unwrap();
    let scope = "Backend support only; desktop session and target window not checked.";
    assert_eq!(report["scope"], scope);
    assert_eq!(report["mcp_server"], "stdio");
    let mut expected = format!(
        "os: windows\narch: {}\nbackend: windows\nmcp_server: stdio\ncapabilities:\n",
        std::env::consts::ARCH
    );
    for label in CAPABILITIES {
        expected.push_str(&format!("  {label}: implemented\n"));
    }
    expected.push_str(&format!("scope: {scope}\nnext steps:\n"));
    let steps = [
        "Run `gentle-view windows` on the interactive desktop to find the target id.",
        "Check the program path and run `gentle-view launch -- <program>`.",
        "Use the current window id for `gentle-view focus <id>` or `resize`.",
        "Restore a minimized window before running `gentle-view screenshot <id>`.",
        "For foreground input, keep the target uncovered and leave the desktop alone.",
        "Run `gentle-view tree <id>` to check which controls the app exposes.",
    ];
    for (index, step) in steps.iter().enumerate() {
        assert_eq!(report["capabilities"][index]["next_step"], *step);
        expected.push_str(&format!("  {}: {step}\n", CAPABILITIES[index]));
    }
    assert_eq!(stdout(&plain), expected);
}

// Exercise the real fallback even on Windows, where every capability is implemented.
use gentle_view::{backend::*, select};
#[path = "../src/backend/unsupported.rs"]
mod unsupported;

#[test]
fn doctor_explains_unsupported_capabilities_in_both_formats() {
    let report = gentle_view::doctor::DoctorReport::detect(&unsupported::UnsupportedBackend);
    let text = report.render_text();
    let json = serde_json::to_value(&report).unwrap();
    let step = "Unsupported on this backend. Run gentle-view on an interactive Windows desktop.";
    for (index, capability) in Capability::ALL.into_iter().enumerate() {
        let label = capability.label();
        assert!(text.contains(&format!("  {label}: not implemented yet\n")));
        assert!(text.contains(&format!("  {label}: {step}\n")));
        let entry = &json["capabilities"][index];
        assert_eq!(entry["name"], capability.id());
        assert_eq!(entry["status"], "not_implemented_yet");
        assert_eq!(entry["next_step"], step);
    }
}

#[test]
fn help_lists_every_window_command() {
    let output = run(&["--help"]);

    assert!(
        output.status.success(),
        "--help exited with {}, stderr: {}",
        output.status,
        stderr(&output)
    );

    let text = stdout(&output);
    for command in [
        "windows",
        "launch",
        "focus",
        "resize",
        "screenshot",
        "type",
        "key",
        "click",
        "hover",
        "drag",
        "scroll",
        "tree",
        "find",
        "invoke",
    ] {
        assert!(
            text.contains(command),
            "--help must document the {command} command, got:\n{text}"
        );
    }
}

#[test]
fn tree_help_documents_the_depth_and_node_limits() {
    let output = run(&["tree", "--help"]);

    assert!(
        output.status.success(),
        "tree --help exited with {}, stderr: {}",
        output.status,
        stderr(&output)
    );
    let text = stdout(&output);
    for option in ["--depth", "--max-nodes"] {
        assert!(
            text.contains(option),
            "tree --help must document {option}, got:\n{text}"
        );
    }
}

#[test]
fn tree_rejects_a_window_id_that_is_not_a_number() {
    let output = run(&["tree", "abc"]);

    assert!(!output.status.success(), "an invalid window id must fail");
    assert!(
        stderr(&output).contains("expected the decimal window id"),
        "tree must explain which id it accepts, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn tree_reports_a_window_id_that_does_not_exist() {
    let output = run(&["tree", "12"]);

    assert!(
        !output.status.success(),
        "tree of a window that does not exist must fail, but it exited with {} and printed:\n{}",
        output.status,
        stdout(&output)
    );
    assert!(
        stderr(&output).contains("window 12 does not exist"),
        "tree must say which window it could not read, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn find_rejects_a_selector_it_cannot_read_and_says_what_works() {
    let output = run(&["find", "123", "[id=\"save\"]"]);

    assert!(!output.status.success(), "an unknown attribute must fail");
    assert!(
        stderr(&output).contains("unknown attribute \"id\"")
            && stderr(&output).contains("name and automation_id"),
        "find must explain the selector grammar it accepts, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn find_reports_a_window_id_that_does_not_exist() {
    let output = run(&["find", "12", "button"]);

    assert!(
        !output.status.success(),
        "find in a window that does not exist must fail"
    );
    assert!(
        stderr(&output).contains("window 12 does not exist"),
        "find must say which window it could not read, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn click_needs_a_point_or_a_selector() {
    let output = run(&["click", "123"]);

    assert!(
        !output.status.success(),
        "a click without a target must fail"
    );
    assert!(
        stderr(&output).contains("click needs a point (x y) or --selector"),
        "click must say which target it accepts, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn click_takes_a_point_or_a_selector_but_not_both() {
    let output = run(&["click", "123", "10", "10", "--selector", "button"]);

    assert!(
        !output.status.success(),
        "a click with two targets must fail"
    );
    assert!(
        stderr(&output).contains("either a point (x y) or --selector"),
        "click must say it takes one target, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn click_selector_reports_a_window_id_that_does_not_exist() {
    let output = run(&["click", "12", "--selector", "button[name=\"Save\"]"]);

    assert!(
        !output.status.success(),
        "a selector click on a window that does not exist must fail"
    );
    assert!(
        stderr(&output).contains("window 12 does not exist"),
        "click must say which window it could not read, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn invoke_reports_a_window_id_that_does_not_exist() {
    let output = run(&["invoke", "12", "button"]);

    assert!(
        !output.status.success(),
        "invoke on a window that does not exist must fail"
    );
    assert!(
        stderr(&output).contains("window 12 does not exist"),
        "invoke must say which window it could not read, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn resize_rejects_a_size_without_the_width_x_height_shape() {
    let output = run(&["resize", "123", "640"]);

    assert!(!output.status.success(), "an invalid size must fail");
    assert!(
        stderr(&output).contains("expected <width>x<height>"),
        "resize must explain the expected shape, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn resize_rejects_a_zero_client_size() {
    let output = run(&["resize", "123", "0x480"]);

    assert!(!output.status.success(), "a zero height must fail");
    assert!(
        stderr(&output).contains("positive integers"),
        "resize must explain that width and height must be positive, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn focus_rejects_a_window_id_that_is_not_a_number() {
    let output = run(&["focus", "abc"]);

    assert!(!output.status.success(), "an invalid window id must fail");
    assert!(
        stderr(&output).contains("expected the decimal window id"),
        "focus must explain which id it accepts, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn launch_reports_a_program_it_cannot_start() {
    let output = run(&["launch", "--timeout", "1", "--", "no-such-program-4f1d.exe"]);

    assert!(
        !output.status.success(),
        "a program that cannot start must fail"
    );
    assert!(
        stderr(&output).contains("cannot start no-such-program-4f1d.exe"),
        "launch must say which program it could not start, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn screenshot_rejects_a_window_id_that_is_not_a_number() {
    let output = run(&["screenshot", "abc"]);

    assert!(!output.status.success(), "an invalid window id must fail");
    assert!(
        stderr(&output).contains("expected the decimal window id"),
        "screenshot must explain which id it accepts, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn screenshot_reports_a_window_id_that_does_not_exist() {
    let output = run(&["screenshot", "12"]);

    assert!(
        !output.status.success(),
        "screenshot of a window that does not exist must fail, but it exited with {} and printed:\n{}",
        output.status,
        stdout(&output)
    );
    assert!(
        stderr(&output).contains("window 12 does not exist"),
        "screenshot must say which window it could not capture, got stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn background_key_rejects_unsupported_input_before_window_lookup() {
    for chords in [
        "a",
        "ctrl+shift+p",
        "ctrl+shift+a",
        "ctrl+alt+a",
        "win+ctrl+a",
        "ctrl+a ctrl+a",
    ] {
        let output = run(&["key", "1", chords, "--no-focus"]);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert_eq!(
            stderr(&output),
            "gentle-view: unsupported background shortcut: only a single Ctrl+A on a native Windows Edit HWND is supported\n"
        );
    }
}

#[test]
fn key_rejects_an_unknown_key_name_and_lists_the_valid_ones() {
    let output = run(&["key", "123", "ctrl+foo"]);

    assert!(
        !output.status.success(),
        "an unknown key name must fail before anything is sent"
    );
    let text = stderr(&output);
    assert!(
        text.contains("unknown key \"foo\""),
        "key must say which name it does not know, got stderr:\n{text}"
    );
    for name in ["enter", "pagedown", "f1-f24", "a-z", "0-9"] {
        assert!(
            text.contains(name),
            "key must list {name} among the valid keys, got stderr:\n{text}"
        );
    }
}

#[test]
fn click_rejects_a_count_of_zero() {
    let output = run(&["click", "123", "10", "10", "--count", "0"]);

    assert!(!output.status.success(), "--count 0 must fail");
    assert!(
        stderr(&output).contains("--count 1 or more"),
        "click must explain that it needs at least one press, got stderr:\n{}",
        stderr(&output)
    );
}
