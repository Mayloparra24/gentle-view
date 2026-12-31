use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use gentle_view::backend::{Image, Size};
use gentle_view::encode;

use super::Step;

fn output(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.png"))
}

fn valid_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 251
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return false;
    }
    !matches!(name, "con" | "prn" | "aux" | "nul")
        && !matches!(
            name.as_bytes(),
            [b'c', b'o', b'm', b'0'..=b'9'] | [b'l', b'p', b't', b'0'..=b'9']
        )
}

pub(super) fn prepare<'a>(
    steps: &[Step],
    dir: Option<&'a Path>,
    size: Option<Size>,
) -> Result<Option<(&'a Path, Size)>, String> {
    let mut names = HashSet::new();
    let mut options = None;
    for (i, step) in steps.iter().enumerate() {
        let Step::Screenshot { name } = step else {
            continue;
        };
        let index = i + 1;
        let Some((dir, size)) = dir.filter(|d| !d.as_os_str().is_empty()).zip(size) else {
            return Err(format!(
                "step {index}: screenshot requires --capture-dir and --size"
            ));
        };
        let key = name.to_ascii_lowercase();
        if !valid_name(&key) {
            return Err(format!("step {index}: invalid screenshot name"));
        }
        if !names.insert(key) {
            return Err(format!("step {index}: duplicate screenshot name: {name}"));
        }
        let path = output(dir, name);
        match fs::symlink_metadata(&path) {
            Ok(_) => return Err(format!("step {index}: {} already exists", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => {
                return Err(format!(
                    "step {index}: cannot inspect {}: {e}",
                    path.display()
                ));
            }
        }
        options = Some((dir, size));
    }
    if let Some((dir, _)) = options {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    Ok(options)
}

pub(super) fn verify(operation: &str, expected: Size, actual: Size) -> Result<(), String> {
    if expected != actual {
        return Err(format!(
            "{operation}: expected {}x{}, got {}x{}",
            expected.width, expected.height, actual.width, actual.height
        ));
    }
    Ok(())
}

pub(super) fn save(dir: &Path, size: Size, name: &str, image: Image) -> Result<(), String> {
    verify(
        "screenshot",
        size,
        Size {
            width: image.width,
            height: image.height,
        },
    )?;
    let bytes = encode::png(&image)?;
    let path = output(dir, name);
    // The destination may have appeared since preflight.
    fs::File::create_new(&path)
        .and_then(|mut file| file.write_all(&bytes))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::super::{execute_with_capture, tests::tree};
    use gentle_view::backend::{Image, Size};
    use std::fs;
    use std::path::{Path, PathBuf};

    const SIZE: Size = Size {
        width: 2,
        height: 1,
    };
    const SHOT: &str =
        r#"[{"action":"invoke","selector":"button"},{"action":"screenshot","name":"saved"}]"#;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "gentle-view-scenario-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn rejected(source: &str, dir: Option<&Path>, size: Option<Size>) -> String {
        execute_with_capture(
            source,
            dir,
            size,
            || panic!(),
            |_| panic!(),
            |_| panic!(),
            || panic!(),
        )
        .unwrap_err()
    }

    #[test]
    fn preflight_rejects_missing_options_unsafe_names_duplicates_and_existing_files() {
        let scratch = Scratch::new();
        let dir = Some(scratch.0.as_path());
        for (path, size) in [(None, Some(SIZE)), (dir, None), (None, None)] {
            assert_eq!(
                rejected(SHOT, path, size),
                "step 2: screenshot requires --capture-dir and --size"
            );
        }
        for name in [
            "", "../x", r"a\\b", "c:x", "x.png", "CON", "prn", "Aux", "nul", "COM1", "lpt9",
        ] {
            assert_eq!(
                rejected(&SHOT.replace("saved", name), dir, Some(SIZE)),
                "step 2: invalid screenshot name"
            );
        }
        let two = format!(
            r#"[{{"action":"screenshot","name":"Saved"}},{}"#,
            &SHOT[1..]
        );
        assert_eq!(
            rejected(&two, dir, Some(SIZE)),
            "step 3: duplicate screenshot name: saved"
        );
        let path = scratch.0.join("saved.png");
        fs::write(&path, b"original").unwrap();
        assert_eq!(
            rejected(SHOT, dir, Some(SIZE)),
            format!("step 2: {} already exists", path.display())
        );
        assert_eq!(fs::read(path).unwrap(), b"original");
    }

    #[test]
    fn visual_example_resizes_first_and_writes_saved_png_after_invoke() {
        let scratch = Scratch::new();
        let dir = scratch.0.join("head");
        let state = std::cell::Cell::new("");
        let result = execute_with_capture(
            include_str!("../../examples/visual-scenario.json"),
            Some(&dir),
            Some(SIZE),
            || Ok(tree(state.get())),
            |selector| {
                assert_eq!(selector, r#"button[name="Save"]"#);
                assert_eq!(state.replace("Saved"), "Save");
                Ok(())
            },
            |size| {
                assert_eq!(size, SIZE);
                state.set("Save");
                Ok(size)
            },
            || {
                assert_eq!(state.get(), "Saved");
                Ok(Image {
                    width: 2,
                    height: 1,
                    rgba: vec![255; 8],
                })
            },
        );
        assert_eq!(result, Ok(4));
        let png = fs::read(dir.join("saved.png")).unwrap();
        let reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        assert_eq!(reader.info().size(), (2, 1));
    }

    #[test]
    fn never_overwrites_a_file_created_after_preflight() {
        let scratch = Scratch::new();
        let path = scratch.0.join("saved.png");
        let error = execute_with_capture(
            SHOT,
            Some(&scratch.0),
            Some(SIZE),
            || panic!(),
            |_| {
                fs::write(&path, b"other writer").unwrap();
                Ok(())
            },
            Ok,
            || {
                Ok(Image {
                    width: 2,
                    height: 1,
                    rgba: vec![0; 8],
                })
            },
        )
        .unwrap_err();
        assert!(
            error.starts_with(&format!("step 2: cannot write {}: ", path.display())),
            "{error}"
        );
        assert_eq!(fs::read(path).unwrap(), b"other writer");
    }

    #[test]
    fn refuses_wrong_resize_before_invoke_and_wrong_capture_before_write() {
        let scratch = Scratch::new();
        for wrong_resize in [true, false] {
            let result = execute_with_capture(
                SHOT,
                Some(&scratch.0),
                Some(SIZE),
                || panic!(),
                |_| {
                    assert!(!wrong_resize);
                    Ok(())
                },
                |size| {
                    Ok(if wrong_resize {
                        Size {
                            width: 1,
                            height: 1,
                        }
                    } else {
                        size
                    })
                },
                || {
                    Ok(Image {
                        width: 1,
                        height: 1,
                        rgba: vec![0; 4],
                    })
                },
            );
            let prefix = if wrong_resize {
                "resize"
            } else {
                "step 2: screenshot"
            };
            assert_eq!(result, Err(format!("{prefix}: expected 2x1, got 1x1")));
            assert!(!scratch.0.join("saved.png").exists());
        }
    }
}
