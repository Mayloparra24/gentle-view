//! Behaviour of the `gentle-view` binary as agents and humans use it.

use std::process::Output;

use assert_cmd::cargo::CommandCargoExt;
use predicates::prelude::*;
use serde_json::Value;

/// Capabilities `doctor` reports, as they appear in the plain-text output.
const CAPABILITIES: [&str; 5] = [
    "window listing",
    "launch",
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
