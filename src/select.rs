//! Element selectors: how `find`, `click --selector`, `invoke` and the MCP
//! tools point at one element of a window's accessibility tree instead of at a
//! pixel.
//!
//! A selector is one step or several steps separated by `>>`, and each step is
//! a role, an attribute or a role with attributes:
//!
//! ```text
//! button                         every button
//! button[name="Save"]            the button named Save
//! [name="Save"]                  any element named Save
//! [automation_id="save_button"]  any element with that automation id
//! window >> button               every button inside a window element
//! ```
//!
//! A role is the control type name of the accessibility tree (`button`,
//! `edit`, `checkbox`), matched ignoring case. `name` and `automation_id` are
//! matched exactly. The steps of a chain are descendants of each other, so
//! `window >> button` never matches the window itself.

use crate::backend::{
    AccessibilityNode, AccessibilityTree, Backend, Point, TreeRequest, WindowHandle,
};

/// How many levels below the window element `find`, `click --selector` and
/// `invoke` read by default, the same depth `tree` has.
pub const DEFAULT_DEPTH: u32 = 8;

/// How many elements `find`, `click --selector` and `invoke` read by default,
/// the same cap `tree` has.
pub const DEFAULT_MAX_NODES: usize = 2000;

/// One step of a selector: a role, attributes or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Control type name to match, ignoring case.
    pub role: Option<String>,
    /// Exact name to match.
    pub name: Option<String>,
    /// Exact automation id to match.
    pub automation_id: Option<String>,
}

/// A parsed selector: the steps a match has to walk, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    steps: Vec<Step>,
}

impl Selector {
    /// The steps of the chain, in the order they were written.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }
}

/// One element a selector matched, with its index path in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match<'a> {
    /// Index path from the window element within this snapshot only.
    pub path: Vec<usize>,
    /// The element itself.
    pub node: &'a AccessibilityNode,
}

/// The element a selector resolved to, owned so it outlives the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// Index path from the window element down to this one.
    pub path: Vec<usize>,
    /// The element itself.
    pub node: AccessibilityNode,
}

impl Element {
    /// The client-area pixel at the middle of the element, which is where a
    /// click goes.
    pub fn center(&self) -> Point {
        Point {
            x: self.node.bounds.x + self.node.bounds.width as i32 / 2,
            y: self.node.bounds.y + self.node.bounds.height as i32 / 2,
        }
    }
}

/// What a selector resolved to, plus whatever the search could not cover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    /// The element the selector picks.
    pub element: Element,
    /// Problems that did not stop the search, for example a tree the read cut
    /// off, so the answer may be incomplete. Report them, never hide them.
    pub warnings: Vec<String>,
}

/// Parse one selector.
pub fn parse_selector(input: &str) -> Result<Selector, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.chars().all(|character| character == '>') {
        return Err(
            "selector is empty: write a role (button), a name (name=\"Save\") or both \
             (button[name=\"Save\"])"
                .to_string(),
        );
    }

    let mut characters = trimmed.chars().peekable();
    let mut steps = Vec::new();
    loop {
        skip_spaces(&mut characters);
        steps.push(parse_step(input, &mut characters)?);
        skip_spaces(&mut characters);
        if characters.peek().is_none() {
            return Ok(Selector { steps });
        }
        if characters.peek() != Some(&'>') {
            let rest: String = characters.collect();
            return Err(format!(
                "invalid selector \"{input}\": unexpected \"{rest}\": separate two steps with \
                 \">>\""
            ));
        }
        characters.next();
        if characters.peek() != Some(&'>') {
            return Err(format!(
                "invalid selector \"{input}\": expected \">>\" between two steps"
            ));
        }
        characters.next();
        skip_spaces(&mut characters);
        if characters.peek().is_none() {
            return Err(format!(
                "invalid selector \"{input}\": a step is missing after \">>\""
            ));
        }
    }
}

/// Read one step: a role, one or more attributes, or both.
fn parse_step(
    input: &str,
    characters: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<Step, String> {
    let mut role = None;
    let mut name = None;
    let mut automation_id = None;
    let mut attributes = 0;

    if characters
        .peek()
        .is_some_and(|character| is_role_char(*character))
    {
        let mut text = String::new();
        while let Some(character) = characters.peek() {
            if !is_role_char(*character) {
                break;
            }
            text.push(*character);
            characters.next();
        }
        role = Some(text);
    }

    loop {
        skip_spaces(characters);
        if characters.peek() != Some(&'[') {
            break;
        }
        characters.next();
        attributes += 1;
        skip_spaces(characters);
        let key = parse_attribute_name(input, characters)?;
        skip_spaces(characters);
        match characters.peek() {
            Some('=') => {
                characters.next();
            }
            _ => {
                return Err(format!(
                    "invalid selector \"{input}\": expected \"=\" and a quoted value after \
                     \"{key}\""
                ));
            }
        }
        skip_spaces(characters);
        let value = match characters.peek() {
            Some('"') => {
                characters.next();
                parse_attribute_value(input, characters)?
            }
            // A selector that ends right here has no value at all, which is a
            // different mistake from a value nobody quoted.
            None => {
                return Err(format!(
                    "invalid selector \"{input}\": the attribute value has no closing quote"
                ));
            }
            Some(_) => {
                return Err(format!(
                    "invalid selector \"{input}\": the attribute value must be quoted, for \
                     example name=\"Save\""
                ));
            }
        };
        skip_spaces(characters);
        if characters.next() != Some(']') {
            return Err(format!(
                "invalid selector \"{input}\": expected \"]\" to close the attribute"
            ));
        }
        match key.as_str() {
            "name" => name = Some(value),
            "automation_id" => automation_id = Some(value),
            other => {
                return Err(format!(
                    "invalid selector \"{input}\": unknown attribute \"{other}\": only name and \
                     automation_id can be matched"
                ));
            }
        }
    }

    if role.is_none() && attributes == 0 {
        return Err(format!(
            "invalid selector \"{input}\": expected a role or an attribute, for example button or \
             name=\"Save\""
        ));
    }
    Ok(Step {
        role,
        name,
        automation_id,
    })
}

/// The name of an attribute, which is everything up to the `=`.
fn parse_attribute_name(
    input: &str,
    characters: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<String, String> {
    let mut key = String::new();
    while let Some(character) = characters.peek() {
        if !(character.is_ascii_alphanumeric() || *character == '_') {
            break;
        }
        key.push(*character);
        characters.next();
    }
    if key.is_empty() {
        return Err(format!(
            "invalid selector \"{input}\": expected a role or an attribute, for example button or \
             name=\"Save\""
        ));
    }
    Ok(key)
}

/// The value of an attribute, up to its closing quote.
fn parse_attribute_value(
    input: &str,
    characters: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<String, String> {
    let mut value = String::new();
    loop {
        match characters.next() {
            Some('"') => return Ok(value),
            Some(character) => value.push(character),
            None => {
                return Err(format!(
                    "invalid selector \"{input}\": the attribute value has no closing quote"
                ));
            }
        }
    }
}

/// Whether a character can be part of a role name.
fn is_role_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_' || character == '-'
}

fn skip_spaces(characters: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while characters
        .peek()
        .is_some_and(|character| character.is_whitespace())
    {
        characters.next();
    }
}

impl Step {
    /// Whether `node` is this step.
    fn matches(&self, node: &AccessibilityNode) -> bool {
        self.role
            .as_deref()
            .is_none_or(|role| node.role.eq_ignore_ascii_case(role))
            && self.name.as_deref().is_none_or(|name| node.name == name)
            && self
                .automation_id
                .as_deref()
                .is_none_or(|automation_id| node.automation_id == automation_id)
    }
}

impl Selector {
    /// Every element of `root` the selector matches, in tree order.
    ///
    /// The first step matches anywhere in the tree; every later step matches
    /// only inside the element the step before it matched, so `window >>
    /// button` is every button inside a window element.
    pub fn find<'a>(&self, root: &'a AccessibilityNode) -> Vec<Match<'a>> {
        let Some((first, rest)) = self.steps.split_first() else {
            return Vec::new();
        };
        let mut level = Vec::new();
        walk(root, &mut Vec::new(), &mut |node, path| {
            if first.matches(node) {
                level.push(Match {
                    path: path.to_vec(),
                    node,
                });
            }
        });

        for step in rest {
            let mut next = Vec::new();
            for candidate in &level {
                for (index, child) in candidate.node.children.iter().enumerate() {
                    let mut path = candidate.path.clone();
                    path.push(index);
                    walk(child, &mut path, &mut |node, path| {
                        if step.matches(node) {
                            next.push(Match {
                                path: path.to_vec(),
                                node,
                            });
                        }
                    });
                }
            }
            level = next;
        }
        level
    }
}

/// Visit `node` and every element below it, keeping the index path of the one
/// being visited in `path`.
fn walk<'a>(
    node: &'a AccessibilityNode,
    path: &mut Vec<usize>,
    visit: &mut impl FnMut(&'a AccessibilityNode, &[usize]),
) {
    visit(node, path);
    for (index, child) in node.children.iter().enumerate() {
        path.push(index);
        walk(child, path, visit);
        path.pop();
    }
}

/// `role "name"` of one element, which is how a message names it.
fn label(node: &AccessibilityNode) -> String {
    format!("{} \"{}\"", node.role, node.name)
}

/// One element as a single line, bounds included: `Button "Save" bounds: x=8
/// y=8 width=88 height=26`.
pub fn line(node: &AccessibilityNode) -> String {
    format!(
        "{} bounds: x={} y={} width={} height={}",
        label(node),
        node.bounds.x,
        node.bounds.y,
        node.bounds.width,
        node.bounds.height
    )
}

/// The `role "name"` of the elements of a tree, for a "what was found" message.
pub fn describe(root: &AccessibilityNode, limit: usize) -> String {
    let mut labels = Vec::new();
    walk(root, &mut Vec::new(), &mut |node, _| {
        labels.push(label(node));
    });
    let shown: Vec<String> = labels.iter().take(limit).cloned().collect();
    let rest = labels.len().saturating_sub(shown.len());
    if rest == 0 {
        shown.join(", ")
    } else {
        format!("{} and {rest} more", shown.join(", "))
    }
}

/// Every element a selector matched, plus whatever the search could not cover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    /// The matches, in tree order.
    pub matches: Vec<Element>,
    /// Problems that did not stop the search, for example a tree the read cut
    /// off, so the answer may be incomplete. Report them, never hide them.
    pub warnings: Vec<String>,
}

/// Read a window's accessibility tree and return every element `selector`
/// matches, or the reason there is none.
pub fn search<B: Backend + ?Sized>(
    backend: &B,
    window: WindowHandle,
    selector: &str,
    depth: u32,
    max_nodes: usize,
) -> Result<Search, String> {
    let parsed = parse_selector(selector)?;
    let tree = backend
        .accessibility_tree(&TreeRequest {
            window,
            depth,
            max_nodes,
        })
        .map_err(|error| error.to_string())?;
    search_tree(window, selector, &parsed, &tree)
}

pub(crate) fn search_tree(
    window: WindowHandle,
    selector: &str,
    parsed: &Selector,
    tree: &AccessibilityTree,
) -> Result<Search, String> {
    let selector = selector.trim();

    let mut warnings = Vec::new();
    if tree.truncated {
        warnings.push(format!(
            "the accessibility tree was cut off after {} elements, so the search may have missed \
             a match: raise --depth or --max-nodes",
            tree.nodes
        ));
    }
    let matches: Vec<Element> = parsed
        .find(&tree.root)
        .into_iter()
        .map(|matched| Element {
            path: matched.path.clone(),
            node: matched.node.clone(),
        })
        .collect();
    if matches.is_empty() {
        let mut message = format!(
            "no element of window {} matches {selector}: the tree holds {}",
            window.0,
            describe(&tree.root, 8)
        );
        if tree.truncated {
            message.push_str(&format!(
                " (the read stopped after {} elements: raise --depth or --max-nodes to search \
                 further)",
                tree.nodes
            ));
        }
        return Err(message);
    }
    Ok(Search { matches, warnings })
}

/// Read a window's accessibility tree and return the one element `selector`
/// picks, or the reason there is no single answer.
pub fn resolve<B: Backend + ?Sized>(
    backend: &B,
    window: WindowHandle,
    selector: &str,
    nth: Option<usize>,
    depth: u32,
    max_nodes: usize,
) -> Result<Resolution, String> {
    let search = search(backend, window, selector, depth, max_nodes)?;
    choose(search, window, selector, nth)
}

pub(crate) fn choose(
    search: Search,
    window: WindowHandle,
    selector: &str,
    nth: Option<usize>,
) -> Result<Resolution, String> {
    let Search {
        mut matches,
        warnings,
    } = search;
    let selector = selector.trim();
    let index = match nth {
        Some(index) if index >= matches.len() => {
            return Err(format!(
                "--nth {index} is out of range: {} element(s) of window {} match {selector} \
                 (indexes 0 to {})",
                matches.len(),
                window.0,
                matches.len() - 1
            ));
        }
        Some(index) => index,
        None if matches.len() > 1 => {
            let listed: Vec<String> = matches
                .iter()
                .enumerate()
                .map(|(index, element)| format!("{index}: {}", line(&element.node)))
                .collect();
            return Err(format!(
                "{} elements of window {} match {selector}: pass --nth <index> to choose one: {}",
                matches.len(),
                window.0,
                listed.join("; ")
            ));
        }
        None => 0,
    };
    Ok(Resolution {
        element: matches.swap_remove(index),
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Rect;

    fn node(role: &str, name: &str, children: Vec<AccessibilityNode>) -> AccessibilityNode {
        element(role, name, "", children)
    }

    fn element(
        role: &str,
        name: &str,
        automation_id: &str,
        children: Vec<AccessibilityNode>,
    ) -> AccessibilityNode {
        AccessibilityNode {
            role: role.to_string(),
            name: name.to_string(),
            automation_id: automation_id.to_string(),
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
            children,
        }
    }

    /// The window of `examples/test_window.rs --controls`, as the backend
    /// reports it.
    fn window() -> AccessibilityNode {
        node(
            "Window",
            "gentle-view controls test",
            vec![
                element("Button", "Save", "save_button", Vec::new()),
                element("Edit", "", "note_field", Vec::new()),
                node(
                    "Group",
                    "options",
                    vec![
                        element("CheckBox", "Enable", "enable_box", Vec::new()),
                        element("Button", "Save", "save_again", Vec::new()),
                    ],
                ),
            ],
        )
    }

    fn parsed(input: &str) -> Selector {
        parse_selector(input).unwrap_or_else(|error| panic!("{input:?} must parse, got: {error}"))
    }

    fn names(matches: Vec<Match<'_>>) -> Vec<String> {
        matches
            .into_iter()
            .map(|matched| matched.node.name.clone())
            .collect()
    }

    #[test]
    fn a_role_alone_matches_every_element_of_that_role() {
        assert_eq!(parsed("button").steps().len(), 1);
        assert_eq!(
            parsed("button").steps()[0],
            Step {
                role: Some("button".to_string()),
                name: None,
                automation_id: None,
            }
        );

        let tree = window();
        assert_eq!(names(parsed("button").find(&tree)), ["Save", "Save"]);
        assert_eq!(names(parsed("checkbox").find(&tree)), ["Enable"]);
        assert!(
            parsed("window").find(&tree)[0].path.is_empty(),
            "the window element is the root of the tree"
        );
    }

    #[test]
    fn a_role_is_matched_ignoring_case() {
        let tree = window();
        assert_eq!(names(parsed("Button").find(&tree)), ["Save", "Save"]);
        assert_eq!(names(parsed("BUTTON").find(&tree)), ["Save", "Save"]);
    }

    #[test]
    fn a_role_with_a_name_or_an_automation_id_matches_exactly() {
        let tree = window();
        assert_eq!(
            names(parsed("button[name=\"Save\"]").find(&tree)),
            ["Save", "Save"]
        );
        assert_eq!(
            names(parsed("[name=\"Save\"]").find(&tree)),
            ["Save", "Save"]
        );
        assert_eq!(
            names(parsed("[automation_id=\"note_field\"]").find(&tree)),
            [""]
        );
        assert_eq!(
            names(parsed("button[automation_id=\"save_again\"]").find(&tree)),
            ["Save"]
        );
        assert!(
            parsed("button[name=\"save\"]").find(&tree).is_empty(),
            "a name is matched exactly, not ignoring case"
        );
        assert!(
            parsed("[automation_id=\"Save\"]").find(&tree).is_empty(),
            "an automation id is matched exactly"
        );
    }

    #[test]
    fn a_step_may_carry_several_attributes() {
        assert_eq!(
            parsed("[name=\"Save\"][automation_id=\"save_again\"]").steps()[0],
            Step {
                role: None,
                name: Some("Save".to_string()),
                automation_id: Some("save_again".to_string()),
            }
        );
        let tree = window();
        assert_eq!(
            names(parsed("button[name=\"Save\"][automation_id=\"save_again\"]").find(&tree)),
            ["Save"]
        );
    }

    #[test]
    fn a_chain_matches_descendants_of_the_previous_step() {
        let tree = window();
        // Every button of the tree is inside the window element.
        assert_eq!(
            names(parsed("window >> button").find(&tree)),
            ["Save", "Save"]
        );
        // ... but only one is inside the group.
        assert_eq!(names(parsed("group >> button").find(&tree)), ["Save"]);
        assert_eq!(
            names(parsed("window >> group >> checkbox").find(&tree)),
            ["Enable"]
        );
        // A step is a descendant, never the element itself.
        assert!(
            parsed("window >> window").find(&tree).is_empty(),
            "a chain walks down, so it cannot match the same element twice"
        );
        assert!(
            parsed("button >> button").find(&tree).is_empty(),
            "the buttons of this tree have no button inside"
        );
    }

    #[test]
    fn a_match_reports_the_path_of_the_element() {
        let tree = window();
        let saved = parsed("[automation_id=\"save_again\"]")
            .find(&tree)
            .remove(0);
        assert_eq!(saved.path, [2, 1]);
        assert_eq!(saved.node.name, "Save");
    }

    #[test]
    fn paths_and_bounds_survive_spaces_around_the_pieces() {
        assert_eq!(parsed("  window   >>   button  ").steps().len(), 2);
        assert_eq!(
            parsed("[ name = \"Save\" ]").steps()[0].name.as_deref(),
            Some("Save")
        );
        assert_eq!(
            parsed("button[name=\"Save\" ]").steps()[0].name.as_deref(),
            Some("Save")
        );
        assert_eq!(
            parsed("button [name=\"Save\"]").steps()[0].name.as_deref(),
            Some("Save")
        );
    }

    #[test]
    fn a_name_may_hold_anything_but_a_quote() {
        assert_eq!(
            parsed("[name=\"a >> b [c] = d\"]").steps()[0]
                .name
                .as_deref(),
            Some("a >> b [c] = d"),
            "a quoted name is read as it is, so `>>` inside it is not a chain"
        );
        assert_eq!(parsed("[name=\"\"]").steps()[0].name.as_deref(), Some(""));
    }

    #[test]
    fn an_empty_selector_is_rejected() {
        for input in ["", "   ", ">>"] {
            let error = parse_selector(input).expect_err("an empty selector cannot match anything");
            assert!(
                error.contains("selector is empty"),
                "{input:?} must be reported as empty, got: {error}"
            );
        }
        assert_eq!(
            parse_selector("").expect_err("empty"),
            "selector is empty: write a role (button), a name (name=\"Save\") or both \
             (button[name=\"Save\"])"
        );
    }

    #[test]
    fn a_step_that_is_neither_a_role_nor_an_attribute_is_rejected() {
        let error = parse_selector("[name=\"a\"] class").expect_err("junk after a step");
        assert_eq!(
            error,
            "invalid selector \"[name=\"a\"] class\": unexpected \"class\": separate two steps \
             with \">>\""
        );
    }

    #[test]
    fn a_missing_step_after_the_chain_operator_is_rejected() {
        assert_eq!(
            parse_selector("button >> ").expect_err("no step after >>"),
            "invalid selector \"button >> \": a step is missing after \">>\""
        );
        assert_eq!(
            parse_selector(">> button").expect_err("no step before >>"),
            "invalid selector \">> button\": expected a role or an attribute, for example button \
             or name=\"Save\""
        );
    }

    #[test]
    fn an_attribute_without_a_quoted_value_is_rejected() {
        assert_eq!(
            parse_selector("button[name=Save]").expect_err("unquoted value"),
            "invalid selector \"button[name=Save]\": the attribute value must be quoted, for \
             example name=\"Save\""
        );
        assert_eq!(
            parse_selector("button[name=\"Save\"").expect_err("closed bracket"),
            "invalid selector \"button[name=\"Save\"\": expected \"]\" to close the attribute"
        );
        assert_eq!(
            parse_selector("button[name=").expect_err("unterminated value"),
            "invalid selector \"button[name=\": the attribute value has no closing quote"
        );
    }

    #[test]
    fn an_unknown_attribute_is_rejected_with_the_ones_that_work() {
        assert_eq!(
            parse_selector("[id=\"save\"]").expect_err("unknown attribute"),
            "invalid selector \"[id=\"save\"]\": unknown attribute \"id\": only name and \
             automation_id can be matched"
        );
        assert_eq!(
            parse_selector("[name]").expect_err("attribute without a value"),
            "invalid selector \"[name]\": expected \"=\" and a quoted value after \"name\""
        );
    }

    #[test]
    fn describe_lists_what_a_tree_holds() {
        let tree = window();
        assert_eq!(
            describe(&tree, 3),
            "Window \"gentle-view controls test\", Button \"Save\", Edit \"\" and 3 more"
        );
        assert!(
            describe(&tree, 100).ends_with("CheckBox \"Enable\", Button \"Save\""),
            "a limit large enough lists every element, got: {}",
            describe(&tree, 100)
        );
    }

    #[test]
    fn the_middle_of_an_element_is_where_a_click_goes() {
        let mut tree = window();
        tree.children[0].bounds = Rect {
            x: 8,
            y: 10,
            width: 88,
            height: 26,
        };
        let saved = parsed("[automation_id=\"save_button\"]")
            .find(&tree)
            .remove(0);
        let element = Element {
            path: saved.path.clone(),
            node: saved.node.clone(),
        };
        assert_eq!(element.center(), Point { x: 52, y: 23 });
    }
}
