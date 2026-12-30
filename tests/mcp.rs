//! Behaviour of `gentle-view mcp` as an MCP client sees it: the handshake, the
//! tool list and the error results, all over standard input and output.
//!
//! Nothing here needs a desktop: these tests only speak the protocol. The
//! desktop behaviour of the tools is covered by `tests/desktop.rs`.

mod common;

use common::mcp::McpClient;
use serde_json::{Value, json};

/// Every tool the server exposes, in the alphabetical order `tools/list` uses.
const TOOLS: [&str; 15] = [
    "click",
    "click_element",
    "drag",
    "find_elements",
    "focus",
    "get_tree",
    "hover",
    "invoke_element",
    "launch",
    "list_windows",
    "press_keys",
    "resize",
    "screenshot",
    "scroll",
    "type_text",
];

/// A window id no process can own: `HWND`s are pointers, never this small.
const MISSING_WINDOW: i64 = 123456789;

/// The text of a tool result, which is the message a client shows.
fn text_of(result: &Value) -> String {
    result["content"]
        .as_array()
        .unwrap_or_else(|| panic!("a tool result must carry content, got:\n{result}"))
        .iter()
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<&str>>()
        .join("\n")
}

#[test]
fn mcp_tools_list_exposes_every_tool_with_a_description_and_a_schema() {
    let mut client = McpClient::start();

    let listed = client.result("tools/list", json!({}));
    let tools = listed["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("tools/list must return an array of tools, got:\n{listed}"));

    let names: Vec<&str> = tools
        .iter()
        .map(|tool| {
            tool["name"]
                .as_str()
                .unwrap_or_else(|| panic!("every tool needs a name, got:\n{tool}"))
        })
        .collect();
    assert_eq!(
        names, TOOLS,
        "tools/list must expose exactly the documented tools, got:\n{listed}"
    );

    for tool in tools {
        let name = tool["name"].as_str().expect("a tool has a name");
        let description = tool["description"].as_str().unwrap_or_default();
        assert!(
            !description.is_empty(),
            "{name} needs a description so an agent knows when to call it, got:\n{tool}"
        );
        assert!(
            tool["inputSchema"].is_object(),
            "{name} needs a JSON schema, got:\n{tool}"
        );
        assert_eq!(
            tool["inputSchema"]["type"], "object",
            "{name} takes an object of arguments, got:\n{tool}"
        );
        assert!(
            tool["inputSchema"]["properties"].is_object(),
            "{name} must document its arguments, got:\n{tool}"
        );
    }
}

#[test]
fn mcp_every_tool_documents_the_arguments_the_cli_takes() {
    let mut client = McpClient::start();
    let listed = client.result("tools/list", json!({}));
    let tools = listed["tools"].as_array().expect("an array of tools");

    let properties = |name: &str| -> Vec<String> {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("tools/list has no {name} tool, got:\n{listed}"));
        let mut properties: Vec<String> = tool["inputSchema"]["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("{name} must document its arguments, got:\n{tool}"))
            .keys()
            .cloned()
            .collect();
        properties.sort();
        properties
    };

    assert_eq!(properties("list_windows"), ["pid", "title"]);
    assert_eq!(properties("launch"), ["args", "program", "timeout"]);
    assert_eq!(properties("focus"), ["window_id"]);
    assert_eq!(properties("resize"), ["size", "window_id"]);
    assert_eq!(
        properties("screenshot"),
        ["frame", "save_path", "timeout", "window_id"]
    );
    assert_eq!(properties("type_text"), ["no_focus", "text", "window_id"]);
    assert_eq!(
        properties("press_keys"),
        ["chords", "no_focus", "window_id"]
    );
    assert_eq!(
        properties("click"),
        ["button", "count", "no_focus", "window_id", "x", "y"]
    );
    assert_eq!(properties("hover"), ["no_focus", "window_id", "x", "y"]);
    assert_eq!(properties("drag"), ["from", "no_focus", "to", "window_id"]);
    assert_eq!(
        properties("scroll"),
        ["at", "delta_x", "delta_y", "no_focus", "window_id"]
    );
    assert_eq!(properties("get_tree"), ["depth", "max_nodes", "window_id"]);
    assert_eq!(
        properties("find_elements"),
        ["depth", "max_nodes", "selector", "window_id"]
    );
    assert_eq!(
        properties("click_element"),
        [
            "button",
            "count",
            "depth",
            "max_nodes",
            "no_focus",
            "nth",
            "selector",
            "window_id"
        ]
    );
    assert_eq!(
        properties("invoke_element"),
        ["depth", "max_nodes", "nth", "selector", "window_id"]
    );
}

#[test]
fn mcp_a_selector_the_parser_rejects_is_a_tool_error_with_the_same_message() {
    let mut client = McpClient::start();

    let result = client.call_tool(
        "find_elements",
        json!({"window_id": MISSING_WINDOW, "selector": "[id=\"save\"]"}),
    );

    assert_eq!(
        result["isError"], true,
        "an unknown selector attribute must be a tool error, got:\n{result}"
    );
    let text = text_of(&result);
    assert!(
        text.contains("unknown attribute \"id\"") && text.contains("name and automation_id"),
        "find_elements must reuse the selector parser of the CLI, got:\n{text}"
    );
}

#[test]
fn mcp_invoke_element_of_a_missing_window_is_a_tool_error() {
    let mut client = McpClient::start();

    let result = client.call_tool(
        "invoke_element",
        json!({"window_id": MISSING_WINDOW, "selector": "button"}),
    );

    assert_eq!(
        result["isError"], true,
        "a window that does not exist must be a tool error, got:\n{result}"
    );
    let text = text_of(&result);
    assert!(
        text.contains(&format!("window {MISSING_WINDOW} does not exist")),
        "invoke_element must report the same message the CLI prints, got:\n{text}"
    );
}

#[test]
fn mcp_a_missing_window_is_a_tool_error_with_the_message_the_cli_prints() {
    let mut client = McpClient::start();

    let result = client.call_tool("focus", json!({"window_id": MISSING_WINDOW}));

    assert_eq!(
        result["isError"], true,
        "a window that does not exist must be a tool error, got:\n{result}"
    );
    let text = text_of(&result);
    assert!(
        text.contains(&format!("window {MISSING_WINDOW} does not exist")),
        "the tool must report the same message the CLI prints, got:\n{text}"
    );
}

#[test]
fn mcp_a_window_id_the_cli_rejects_is_a_tool_error_with_the_same_message() {
    let mut client = McpClient::start();

    let result = client.call_tool("focus", json!({"window_id": 0}));

    assert_eq!(
        result["isError"], true,
        "window id 0 must be a tool error, got:\n{result}"
    );
    let text = text_of(&result);
    assert!(
        text.contains("invalid window id \"0\"") && text.contains("expected the decimal window id"),
        "the tool must reuse the window id validation of the CLI, got:\n{text}"
    );
}

#[test]
fn mcp_background_shortcuts_fail_before_window_lookup() {
    let mut client = McpClient::start();
    for chords in ["ctrl+shift+p", "ctrl+a enter"] {
        let result = client.call_tool(
            "press_keys",
            json!({"window_id": 1, "chords": chords, "no_focus": true}),
        );
        assert_eq!(result["isError"], true);
        assert_eq!(
            text_of(&result),
            "unsupported background shortcut: only a single Ctrl+A on a native Windows Edit HWND is supported"
        );
    }
}

#[test]
fn mcp_an_unknown_key_is_a_tool_error_with_the_list_of_valid_ones() {
    let mut client = McpClient::start();

    let result = client.call_tool(
        "press_keys",
        json!({"window_id": MISSING_WINDOW, "chords": "ctrl+foo"}),
    );

    assert_eq!(
        result["isError"], true,
        "an unknown key must be a tool error, got:\n{result}"
    );
    let text = text_of(&result);
    assert!(
        text.contains("unknown key \"foo\"") && text.contains("f1-f24"),
        "press_keys must reuse the chord parser of the CLI, got:\n{text}"
    );
}

#[test]
fn mcp_a_tool_error_keeps_the_server_answering() {
    let mut client = McpClient::start();

    let failed = client.call_tool("focus", json!({"window_id": MISSING_WINDOW}));
    assert_eq!(
        failed["isError"], true,
        "the first call must fail:\n{failed}"
    );

    let listed = client.call_tool("list_windows", json!({"title": "no window has this title"}));
    assert_eq!(
        listed["isError"], false,
        "a tool error must not stop the server, got:\n{listed}"
    );
    assert!(
        text_of(&listed).contains('['),
        "list_windows must answer with the windows it found, got:\n{listed}"
    );
}

#[test]
fn mcp_an_unknown_tool_is_a_protocol_error_and_the_server_keeps_working() {
    let mut client = McpClient::start();

    let response = client.request("tools/call", json!({"name": "not_a_tool", "arguments": {}}));
    let error = response["error"]
        .as_object()
        .unwrap_or_else(|| panic!("an unknown tool must be an error, got:\n{response}"));
    assert_eq!(
        error["message"], "tool not found",
        "an unknown tool must be reported as not found, got:\n{response}"
    );

    let listed = client.result("tools/list", json!({}));
    assert!(
        listed["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty()),
        "the server must keep answering after an unknown tool, got:\n{listed}"
    );
}

#[test]
fn mcp_missing_required_arguments_never_crash_the_server() {
    let mut client = McpClient::start();

    let result = client.call_tool("click", json!({}));

    assert_eq!(
        result["isError"], true,
        "a call without its arguments must be a tool error, got:\n{result}"
    );
    let listed = client.result("tools/list", json!({}));
    assert!(
        listed["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty()),
        "the server must keep answering after malformed arguments, got:\n{listed}"
    );
}
