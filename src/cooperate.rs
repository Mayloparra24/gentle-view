use gentle_view::backend::{Backend, WindowHandle};
use gentle_view::select;

#[cfg(windows)]
mod guard;

#[cfg(windows)]
use gentle_view::{
    backend::{AccessibilityTree, Rect, TreeRequest},
    select::Selector,
};

pub fn run(
    backend: &dyn Backend,
    window: WindowHandle,
    selector: &str,
    expect: &str,
    shared: bool,
) -> Result<(), String> {
    let target = select::parse_selector(selector)?;
    let expected = select::parse_selector(expect)?;
    #[cfg(not(windows))]
    {
        let _ = (backend, window, target, expected, shared);
        Err("cooperate requires Windows".into())
    }
    #[cfg(windows)]
    {
        let request = TreeRequest {
            window,
            depth: select::DEFAULT_DEPTH,
            max_nodes: select::DEFAULT_MAX_NODES,
        };
        let owner = guard::owner(window)?;
        execute(
            &target,
            &expected,
            || {
                let tree = backend
                    .accessibility_tree(&request)
                    .map_err(|e| e.to_string())?;
                if guard::owner(window)? != owner {
                    return Err("window owner changed".into());
                }
                Ok(tree)
            },
            |node, final_check| guard::inspect(window, node, shared, final_check),
            |bounds, button| preview(window, button, bounds),
            |button| button.click(backend),
        )
    }
}

#[cfg(windows)]
fn preview(window: WindowHandle, button: &guard::Button, bounds: Rect) -> Result<(), String> {
    eprintln!(
        "gentle-view: preview window {} at {}",
        window.0,
        super::render_rect(bounds)
    );
    crate::agent_marker::preview(
        window,
        button.handle(),
        bounds,
        std::time::Duration::from_secs(1),
        || button.check_activity(window),
    )
}

#[cfg(windows)]
fn execute<T: PartialEq>(
    target: &Selector,
    expected: &Selector,
    mut read: impl FnMut() -> Result<AccessibilityTree, String>,
    mut inspect: impl FnMut(&gentle_view::backend::AccessibilityNode, bool) -> Result<T, String>,
    preview: impl FnOnce(Rect, &T) -> Result<(), String>,
    send: impl FnOnce(T) -> Result<(), String>,
) -> Result<(), String> {
    let mut complete = || {
        let tree = read()?;
        if tree.truncated {
            return Err("truncated tree".to_string());
        }
        Ok(tree)
    };
    let prepare = || -> Result<T, String> {
        let mut check = |final_check| -> Result<_, String> {
            let tree = complete()?;
            if !expected.find(&tree.root).is_empty() {
                return Err("expected result already present".into());
            }
            let matches = target.find(&tree.root);
            let [found] = matches.as_slice() else {
                return Err("need exactly one matching button".into());
            };
            let node = found.node.clone();
            let path = found.path.clone();
            drop(tree);
            let button = inspect(&node, final_check)?;
            Ok((node, path, button))
        };
        let first = check(false)?;
        preview(first.0.bounds, &first.2)?;
        let current = check(true)?;
        if first != current {
            return Err("input activity or target changed".into());
        }
        Ok(current.2)
    };
    let button = prepare().map_err(|e| {
        format!("paused before dispatch: {e}; inspect and explicitly rerun to resume")
    })?;
    let uncertain =
        |e: String| format!("outcome uncertain: {e}; inspect the application, do not replay");
    send(button).map_err(uncertain)?;
    let start = std::time::Instant::now();
    loop {
        let tree = complete().map_err(uncertain)?;
        if !expected.find(&tree.root).is_empty() {
            return Ok(());
        }
        if start.elapsed().as_secs() >= 2 {
            return Err(uncertain("expected result not observed".into()));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use gentle_view::backend::AccessibilityNode;

    fn save() -> AccessibilityTree {
        AccessibilityTree {
            root: AccessibilityNode {
                role: "Button".into(),
                name: "Save".into(),
                automation_id: "1001".into(),
                class_name: "Button".into(),
                enabled: true,
                focused: false,
                offscreen: false,
                value: None,
                bounds: Rect {
                    x: 8,
                    y: 8,
                    width: 88,
                    height: 26,
                },
                children: vec![],
            },
            nodes: 1,
            truncated: false,
        }
    }

    fn attempt(
        trees: Vec<AccessibilityTree>,
        stamps: [u32; 2],
        sends: usize,
    ) -> Result<(), String> {
        let mut reads = trees.into_iter();
        let mut input = stamps.into_iter();
        let mut sent = 0;
        let result = execute(
            &select::parse_selector("button").unwrap(),
            &select::parse_selector(r#"button[name="Saved"]"#).unwrap(),
            || reads.next().ok_or("no more reads".into()),
            |_, _| Ok(input.next().unwrap()),
            |_, _| Ok(()),
            |_| {
                sent += 1;
                Ok(())
            },
        );
        assert_eq!(sent, sends);
        result
    }

    #[test]
    fn requires_a_new_observation_and_never_replays() {
        let mut saved = save();
        saved.root.name = "Saved".into();
        assert!(attempt(vec![save(), save(), saved.clone()], [1, 1], 1).is_ok());
        assert!(
            attempt(vec![save(), saved.clone()], [1, 1], 0)
                .unwrap_err()
                .contains("already")
        );
        saved.truncated = true;
        for after in [save(), saved] {
            assert!(
                attempt(vec![save(), save(), after], [1, 1], 1)
                    .unwrap_err()
                    .contains("uncertain")
            );
        }
    }

    #[test]
    fn rejects_virtual_buttons_without_a_native_control_id() {
        let mut node = save().root;
        node.automation_id.clear();
        for shared in [false, true] {
            assert_eq!(
                guard::inspect(WindowHandle(0), &node, shared, false)
                    .err()
                    .as_deref(),
                Some("need an enabled, visible native Button with a numeric control id")
            );
        }
    }

    #[test]
    fn pauses_before_dispatch_on_activity_or_changed_target() {
        assert!(
            attempt(vec![save(), save()], [1, 2], 0)
                .unwrap_err()
                .contains("paused")
        );
        let mut moved = save();
        moved.root.bounds.x += 1;
        let mut ambiguous = save();
        ambiguous.root.children.push(save().root);
        let mut incomplete = save();
        incomplete.truncated = true;
        for changed in [moved, ambiguous, incomplete] {
            assert!(
                attempt(vec![save(), changed], [1, 1], 0)
                    .unwrap_err()
                    .contains("paused")
            );
        }
    }
}
