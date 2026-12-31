use assert_cmd::Command;

#[test]
fn screenshot_requires_both_options_before_window_lookup() {
    for flags in [&["--size", "640x480"][..], &["--capture-dir", "."], &[]] {
        Command::cargo_bin("gentle-view")
            .unwrap()
            .args(["scenario", "1", "examples/visual-scenario.json", "--json"])
            .args(flags)
            .assert()
            .code(1)
            .stdout("")
            .stderr("gentle-view: step 4: screenshot requires --capture-dir and --size\n");
    }
}
