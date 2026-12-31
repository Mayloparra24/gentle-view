//! Validate the whole file before sending any action to the target window.

mod capture;

use std::fmt;
use std::path::Path;
use std::time::{Duration, Instant};

use gentle_view::backend::{
    AccessibilityTree, Backend, CaptureArea, CaptureRequest, Image, Size, TreeRequest, WindowHandle,
};
use gentle_view::select::{self, Selector};
use serde::de::{Error, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Step {
    Wait {
        selector: Target,
        state: State,
        timeout_ms: u32,
    },
    Assert {
        selector: Target,
        state: State,
    },
    Invoke {
        selector: Target,
    },
    Screenshot {
        name: String,
    },
}

#[derive(Deserialize)]
#[serde(try_from = "String")]
struct Target {
    raw: String,
    parsed: Selector,
}

impl TryFrom<String> for Target {
    type Error = String;

    fn try_from(raw: String) -> Result<Self, String> {
        let parsed = select::parse_selector(&raw).map_err(|e| e.to_string())?;
        Ok(Self { raw, parsed })
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum State {
    Present,
    Absent,
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Present => "present",
            Self::Absent => "absent",
        })
    }
}

// Decode directly from the sequence so duplicate fields are not lost and
// even a malformed step has a one-based index in its diagnostic.
struct Steps;

impl<'de> Visitor<'de> for Steps {
    type Value = Vec<Step>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an array of scenario steps")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut steps = Vec::new();
        loop {
            let index = steps.len() + 1;
            let Some(step) = seq
                .next_element()
                .map_err(|e| A::Error::custom(format!("step {index}: {e}")))?
            else {
                return Ok(steps);
            };
            steps.push(step);
        }
    }
}

pub fn run(
    backend: &dyn Backend,
    window: WindowHandle,
    file: &Path,
    capture_dir: Option<&Path>,
    size: Option<Size>,
) -> Result<usize, String> {
    let source = std::fs::read_to_string(file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let request = TreeRequest {
        window,
        depth: select::DEFAULT_DEPTH,
        max_nodes: select::DEFAULT_MAX_NODES,
    };
    execute_with_capture(
        &source,
        capture_dir,
        size,
        || {
            backend
                .accessibility_tree(&request)
                .map_err(|e| e.to_string())
        },
        |selector| {
            backend
                .invoke_selected(&request, selector, None, |warnings| {
                    for warning in warnings {
                        eprintln!("gentle-view: warning: {warning}");
                    }
                })
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
        |size| {
            backend
                .resize(window, size)
                .map(|g| g.client_size)
                .map_err(|e| e.to_string())
        },
        || {
            let capture = backend
                .capture(&CaptureRequest {
                    window,
                    area: CaptureArea::Client,
                    timeout: Duration::from_secs(10),
                })
                .map_err(|e| e.to_string())?;
            for warning in capture.warnings {
                eprintln!("gentle-view: warning: {warning}");
            }
            Ok(capture.image)
        },
    )
}

fn execute_with_capture(
    source: &str,
    capture_dir: Option<&Path>,
    size: Option<Size>,
    mut read: impl FnMut() -> Result<AccessibilityTree, String>,
    mut invoke: impl FnMut(&str) -> Result<(), String>,
    resize: impl FnOnce(Size) -> Result<Size, String>,
    mut capture: impl FnMut() -> Result<Image, String>,
) -> Result<usize, String> {
    let mut json = serde_json::Deserializer::from_str(source);
    let steps = json.deserialize_seq(Steps).map_err(|e| e.to_string())?;
    json.end().map_err(|e| e.to_string())?;
    if steps.is_empty() {
        return Err("scenario needs at least one step".into());
    }

    let options = capture::prepare(&steps, capture_dir, size)?;
    if let Some((_, size)) = options {
        capture::verify("resize", size, resize(size)?)?;
    }
    for (index, step) in steps.iter().enumerate() {
        let result = match step {
            Step::Invoke { selector } => invoke(&selector.raw),
            Step::Screenshot { name } => {
                let (dir, size) = options.expect("validated screenshot options");
                capture().and_then(|image| capture::save(dir, size, name, image))
            }
            Step::Assert { selector, state } => check(&mut read, selector, state, None),
            Step::Wait {
                selector,
                state,
                timeout_ms,
            } => check(&mut read, selector, state, Some(*timeout_ms)),
        };
        result.map_err(|cause| format!("step {}: {cause}", index + 1))?;
    }
    Ok(steps.len())
}

fn check(
    mut read: impl FnMut() -> Result<AccessibilityTree, String>,
    target: &Target,
    expected: &State,
    timeout_ms: Option<u32>,
) -> Result<(), String> {
    let selector = &target.raw;
    let start = Instant::now();
    loop {
        let tree = read()?;
        let found = !target.parsed.find(&tree.root).is_empty();
        if !found && tree.truncated && *expected == State::Absent {
            return Err(format!(
                "truncated tree: cannot establish absence of {selector}"
            ));
        }
        if found == (*expected == State::Present) {
            return Ok(());
        }
        let Some(ms) = timeout_ms else {
            return Err(format!(
                "assertion failed: expected {selector} to be {expected}"
            ));
        };
        let timeout = Duration::from_millis(ms.into());
        let remaining = timeout.saturating_sub(start.elapsed());
        if !remaining.is_zero() {
            std::thread::sleep(remaining.min(Duration::from_millis(50)));
        }
        if start.elapsed() >= timeout {
            return Err(format!(
                "timed out after {ms} ms waiting for {selector} to be {expected}"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gentle_view::backend::{AccessibilityNode, Rect};

    fn execute(
        source: &str,
        read: impl FnMut() -> Result<AccessibilityTree, String>,
        invoke: impl FnMut(&str) -> Result<(), String>,
    ) -> Result<usize, String> {
        execute_with_capture(source, None, None, read, invoke, |_| panic!(), || panic!())
    }

    pub(super) fn tree(name: &str) -> AccessibilityTree {
        AccessibilityTree {
            root: AccessibilityNode {
                role: "Button".into(),
                name: name.into(),
                automation_id: String::new(),
                class_name: String::new(),
                enabled: true,
                focused: false,
                offscreen: false,
                value: None,
                bounds: Rect {
                    x: 0,
                    y: 0,
                    width: 10,
                    height: 10,
                },
                children: vec![],
            },
            nodes: 1,
            truncated: false,
        }
    }

    #[test]
    fn example_polls_for_appearance_and_disappearance_and_invokes_once() {
        let mut snapshots = ["", "Save", "Cancel", "Saved", "Save", "Saved", "Saved"].into_iter();
        let mut calls = Vec::new();
        let result = execute(
            include_str!("../examples/scenario.json"),
            || Ok(tree(snapshots.next().unwrap())),
            |selector| {
                calls.push(selector.to_owned());
                Ok(())
            },
        );
        assert_eq!(result, Ok(6));
        assert_eq!(calls, [r#"button[name="Save"]"#]);
        assert_eq!(snapshots.next(), None);
    }

    #[test]
    fn zero_timeout_checks_once_and_stops_on_mismatch() {
        let source = r#"[
            {"action":"wait","state":"present","selector":"button","timeout_ms":0},
            {"action":"wait","state":"absent","selector":"button","timeout_ms":0},
            {"action":"invoke","selector":"button"}
        ]"#;
        let mut reads = 0;
        let result = execute(
            source,
            || {
                reads += 1;
                Ok(tree("Save"))
            },
            |_| panic!("ran past timeout"),
        );
        assert_eq!(
            result,
            Err("step 2: timed out after 0 ms waiting for button to be absent".into())
        );
        assert_eq!(reads, 2);
    }

    #[test]
    fn absence_requires_a_complete_read_and_assertion_failure_stops() {
        let source = r#"[
            {"action":"assert","state":"absent","selector":"button"},
            {"action":"invoke","selector":"button"}
        ]"#;
        let mut truncated = tree("");
        truncated.root.role = "Window".into();
        truncated.truncated = true;
        for (snapshot, cause) in [
            (
                Ok(tree("")),
                "assertion failed: expected button to be absent",
            ),
            (
                Ok(truncated),
                "truncated tree: cannot establish absence of button",
            ),
            (Err("window closed".into()), "window closed"),
        ] {
            let result = execute(
                source,
                || snapshot.clone(),
                |_| panic!("ran past assertion"),
            );
            assert_eq!(result, Err(format!("step 1: {cause}")));
        }
    }

    #[test]
    fn invoke_failure_stops_before_the_next_read() {
        let source = r#"[
            {"action":"invoke","selector":"button"},
            {"action":"assert","state":"present","selector":"button"}
        ]"#;
        let result = execute(
            source,
            || panic!("ran past invoke"),
            |_| Err("disabled".into()),
        );
        assert_eq!(result, Err("step 1: disabled".into()));
    }

    #[test]
    fn validates_every_step_before_acting() {
        for (bad, cause) in [
            (r#"{"action":"invoke","selector":""}"#, "selector is empty"),
            (
                r#"{"action":"click","selector":"button"}"#,
                "unknown variant",
            ),
            (
                r#"{"action":"invoke","selector":"button","id":1}"#,
                "unknown field",
            ),
            (
                r#"{"action":"invoke","selector":"button","selector":"edit"}"#,
                "duplicate field",
            ),
            (
                r#"{"action":"wait","selector":"button","state":"absent"}"#,
                "missing field",
            ),
            (
                r#"{"action":"assert","selector":"button","state":"gone"}"#,
                "unknown variant",
            ),
        ] {
            let source = format!(r#"[{{"action":"invoke","selector":"button"}},{bad}]"#);
            let error = execute(&source, || panic!(), |_| panic!()).unwrap_err();
            assert!(
                error.starts_with("step 2: ") && error.contains(cause),
                "{error}"
            );
        }
        assert_eq!(
            execute("[]", || panic!(), |_| panic!()),
            Err("scenario needs at least one step".into())
        );
    }
}
