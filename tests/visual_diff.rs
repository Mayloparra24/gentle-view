//! Exercise the file-only comparison through the same CLI that CI calls.
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use assert_cmd::Command;
use gentle_view::{backend::Image, encode};
use predicates::str::contains;
use serde_json::json;

struct Screens(PathBuf);

impl Screens {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "gentle-view-diff-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&path).unwrap();
        let screens = Self(path);
        screens.write("base.png", 2, &[0; 16]);
        screens.write("head.png", 2, &[0; 16]);
        screens
    }

    fn write(&self, name: &str, width: u32, pixels: &[u8]) {
        let bytes = encode::png(&Image {
            width,
            height: pixels.len() as u32 / 4 / width,
            rgba: pixels.to_vec(),
        })
        .unwrap();
        fs::write(self.0.join(name), bytes).unwrap();
    }

    fn command(&self, output: &str) -> Command {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("gentle-view"));
        cmd.current_dir(&self.0)
            .args(["diff", "base.png", "head.png", "--output", output]);
        cmd
    }

    fn compare(&self, output: &str, args: &[&str], tolerance: u8, changed: u32) -> Vec<u8> {
        let result = self.command(output).args(args).arg("--json").assert();
        let report = json!({
            "base": "base.png", "head": "head.png", "diff": output,
            "width": 2, "height": 2, "tolerance": tolerance,
            "changed_pixels": changed, "total_pixels": 4,
            "changed_percent": f64::from(changed) * 25.0
        });
        result.success().stderr("").stdout(format!(
            "{}\n",
            serde_json::to_string_pretty(&report).unwrap()
        ));
        let bytes = fs::read(self.0.join(output)).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut pixels = vec![0; 16];
        let frame = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((frame.width, frame.height), (2, 2));
        assert_eq!(frame.color_type, png::ColorType::Rgba);
        pixels
    }
}

impl Drop for Screens {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn identical_screenshots_produce_an_empty_mask() {
    let screens = Screens::new();
    assert_eq!(screens.compare("diff.png", &[], 0, 0), [0; 16]);
}

#[test]
fn one_changed_pixel_is_highlighted_and_counts_once() {
    let screens = Screens::new();
    let mut base = [0; 16];
    base[8..12].copy_from_slice(&[1, 2, 3, 255]);
    screens.write("base.png", 2, &base);
    let mut expected = [0; 16];
    expected[8..12].copy_from_slice(&[255, 0, 255, 255]);
    assert_eq!(screens.compare("diff.png", &[], 0, 1), expected);
    screens
        .command("text.png")
        .assert()
        .success()
        .stderr("")
        .stdout("diff: text.png\nchanged: 1/4 pixels (25.00%)\n");
}

#[test]
fn only_deltas_above_tolerance_count_including_alpha() {
    let screens = Screens::new();
    screens.write(
        "head.png",
        2,
        &[0, 4, 0, 0, 0, 0, 5, 0, 0, 0, 0, 6, 255, 0, 0, 0],
    );
    let pixels = screens.compare("five.png", &["--tolerance", "5"], 5, 2);
    assert_eq!(&pixels[..8], &[0; 8]);
    assert_eq!(&pixels[8..], &[255, 0, 255, 255].repeat(2));
    assert_eq!(
        screens.compare("max.png", &["--tolerance", "255"], 255, 0),
        [0; 16]
    );
    screens.compare("min.png", &["--tolerance", "0"], 0, 4);
}

#[test]
fn invalid_tolerance_creates_nothing() {
    let screens = Screens::new();
    for value in ["-1", "256"] {
        screens
            .command("diff.png")
            .arg(format!("--tolerance={value}"))
            .assert()
            .code(2)
            .stdout("")
            .stderr(contains("--tolerance"));
        assert!(!screens.0.join("diff.png").exists());
    }
}

#[test]
fn mismatched_or_invalid_images_create_nothing() {
    let screens = Screens::new();
    screens.write("head.png", 1, &[0; 12]);
    screens
        .command("diff.png")
        .assert()
        .code(1)
        .stdout("")
        .stderr("gentle-view: incompatible PNG dimensions: base 2x2, head 1x3\n");
    assert!(!screens.0.join("diff.png").exists());
    fs::write(screens.0.join("head.png"), b"not a PNG").unwrap();
    screens
        .command("diff.png")
        .assert()
        .code(1)
        .stdout("")
        .stderr(contains("cannot read PNG head.png"));
    assert!(!screens.0.join("diff.png").exists());
}

#[test]
fn unsupported_or_oversized_headers_are_rejected_before_decoding_pixels() {
    let screens = Screens::new();
    for (color, height, reason) in [
        (png::ColorType::Rgb, 1, "expected a static RGBA8 PNG"),
        (png::ColorType::Rgba, 4097, "exceeds 128 MiB"),
    ] {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 8192, height);
        encoder.set_color(color);
        encoder.write_header().unwrap();
        fs::write(screens.0.join("head.png"), bytes).unwrap();
        screens
            .command("diff.png")
            .assert()
            .code(1)
            .stdout("")
            .stderr(contains(reason));
        assert!(!screens.0.join("diff.png").exists());
    }
}

#[test]
fn existing_files_including_inputs_are_never_overwritten() {
    let screens = Screens::new();
    fs::write(screens.0.join("diff.png"), b"previous result").unwrap();
    for name in ["base.png", "head.png", "diff.png"] {
        let path = screens.0.join(name);
        let before = fs::read(&path).unwrap();
        screens
            .command(name)
            .assert()
            .code(1)
            .stdout("")
            .stderr(contains(format!("cannot create {name}")));
        assert_eq!(fs::read(path).unwrap(), before);
    }
}
