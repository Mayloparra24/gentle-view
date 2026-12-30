//! The MCP server behind `gentle-view mcp`: the capabilities of the command
//! line, as tools an AI agent calls over stdio.
//!
//! Every tool calls the [`Backend`] directly and reuses the parsers of
//! [`crate::parse`] and [`crate::keys`], so a tool and the command it mirrors
//! accept, reject and report the same things; nothing here shells out to the
//! command line. Standard output carries protocol messages only: everything
//! else, such as a warning a capture could not avoid, goes to standard error,
//! which is where an MCP client expects a server's logs.

use std::time::Duration;

use base64::Engine as _;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Deserialize;

use crate::backend::{
    self, AccessibilityTree, Backend, CaptureArea, CaptureRequest, ClickRequest, DragRequest,
    InputDelivery, LaunchRequest, MouseButton, Point, ScrollRequest, TreeRequest, WindowHandle,
};
use crate::encode;
use crate::keys::{parse_chords, press_chords};
use crate::parse::{parse_size, parse_window_id};
use crate::select;

/// Seconds `launch` waits for a window when the tool call names no timeout,
/// the same default the command line has.
const LAUNCH_TIMEOUT: u64 = 20;

/// Seconds `screenshot` waits for a frame when the tool call names no timeout,
/// the same default the command line has.
const CAPTURE_TIMEOUT: u64 = 10;

/// The MCP server: the OS backend plus the router of the tools it exposes.
struct GentleViewServer {
    backend: Box<dyn Backend + Send + Sync>,
    tool_router: ToolRouter<Self>,
}

impl GentleViewServer {
    /// A server for the OS this binary runs on.
    fn new() -> Self {
        Self {
            backend: backend::active(),
            tool_router: Self::tool_router(),
        }
    }
}

/// Arguments of `list_windows`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ListWindowsArgs {
    /// Only windows owned by this process id.
    #[serde(default)]
    pid: Option<u32>,
    /// Only windows whose title contains this text, ignoring case.
    #[serde(default)]
    title: Option<String>,
}

/// Arguments of `launch`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct LaunchArgs {
    /// Program to start, for example the path of a GPUI app binary.
    program: String,
    /// Arguments passed to the program.
    #[serde(default)]
    args: Vec<String>,
    /// Seconds to wait for the first window before giving up; 20 by default.
    #[serde(default)]
    timeout: Option<u64>,
}

/// Arguments of `focus`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct FocusArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
}

/// Arguments of `resize`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ResizeArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    /// Client size as `<width>x<height>` in physical pixels, for example
    /// `1280x720`: the size a later screenshot of the client area has.
    size: String,
}

/// Arguments of `screenshot`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ScreenshotArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    /// Also write the PNG to this path, in addition to returning its pixels.
    #[serde(default)]
    save_path: Option<String>,
    /// Capture the whole window, title bar and borders included, instead of
    /// only the client area the app draws.
    #[serde(default)]
    frame: bool,
    /// Seconds to wait for a frame before giving up; 10 by default.
    #[serde(default)]
    timeout: Option<u64>,
}

/// Arguments of `type_text`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct TypeTextArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    /// Text to type. A newline types Enter.
    text: String,
    /// Post the input to the window instead of taking the focus (experimental).
    #[serde(default)]
    no_focus: bool,
}

/// Arguments of `press_keys`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct PressKeysArgs {
    /// Window id; for no_focus, the native Windows Edit HWND itself.
    window_id: i64,
    /// One chord (`ctrl+shift+p`) or a space-separated sequence
    /// (`"ctrl+k ctrl+s"`), pressed in that order.
    chords: String,
    /// Only a single Ctrl+A: select all in a native Edit without taking focus.
    #[serde(default)]
    no_focus: bool,
}

/// Arguments of `click`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ClickArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    /// Client x, in physical pixels of a screenshot of that window.
    x: i32,
    /// Client y, in physical pixels of a screenshot of that window.
    y: i32,
    /// Button to press: `left` (the default), `right` or `middle`.
    #[serde(default)]
    button: Option<String>,
    /// How many press/release pairs, so 2 is a double click; 1 by default.
    #[serde(default)]
    count: Option<u32>,
    /// Post the input to the window instead of taking the focus (experimental).
    #[serde(default)]
    no_focus: bool,
}

/// Arguments of `hover`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct HoverArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    /// Client x, in physical pixels of a screenshot of that window.
    x: i32,
    /// Client y, in physical pixels of a screenshot of that window.
    y: i32,
    /// Post the input to the window instead of taking the focus (experimental).
    #[serde(default)]
    no_focus: bool,
}

/// Arguments of `drag`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct DragArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    /// Point where the drag starts.
    from: PointArgs,
    /// Point where the drag ends.
    to: PointArgs,
    /// Post the input to the window instead of taking the focus (experimental).
    #[serde(default)]
    no_focus: bool,
}

/// Arguments of `scroll`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ScrollArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    /// Vertical wheel notches, positive up (away from the user).
    delta_y: i32,
    /// Horizontal wheel notches, positive to the right; 0 by default.
    #[serde(default)]
    delta_x: Option<i32>,
    /// Client point to scroll at; the middle of the client area by default.
    #[serde(default)]
    at: Option<PointArgs>,
    /// Post the input to the window instead of taking the focus (experimental).
    #[serde(default)]
    no_focus: bool,
}

/// A point inside a window's client area, in physical pixels of a screenshot.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct PointArgs {
    /// Client x, in physical pixels of a screenshot of that window.
    x: i32,
    /// Client y, in physical pixels of a screenshot of that window.
    y: i32,
}

/// How much of a window's accessibility tree a tool reads.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct TreeLimits {
    /// Levels of elements to read below the window element; 8 by default, and
    /// 0 reads the window element alone.
    #[serde(default)]
    depth: Option<u32>,
    /// Stop after this many elements and report the tree as truncated; 2000 by
    /// default.
    #[serde(default)]
    max_nodes: Option<usize>,
}

impl TreeLimits {
    fn depth(&self) -> u32 {
        self.depth.unwrap_or(select::DEFAULT_DEPTH)
    }

    fn max_nodes(&self) -> usize {
        self.max_nodes.unwrap_or(select::DEFAULT_MAX_NODES)
    }
}

/// Arguments of `get_tree`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct GetTreeArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    #[serde(flatten)]
    limits: TreeLimits,
}

/// Arguments of `find_elements`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct FindElementsArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    /// Selector of the elements to find: `button`, `button[name="Save"]`,
    /// `[name="Save"]`, `[automation_id="save"]` or `window >> button`.
    selector: String,
    #[serde(flatten)]
    limits: TreeLimits,
}

/// Arguments of `click_element`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ClickElementArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    /// Selector of the element to click, for example `button[name="Save"]`.
    selector: String,
    /// Which match to click when the selector matches several elements.
    #[serde(default)]
    nth: Option<usize>,
    /// Button to press: `left` (the default), `right` or `middle`.
    #[serde(default)]
    button: Option<String>,
    /// How many press/release pairs, so 2 is a double click; 1 by default.
    #[serde(default)]
    count: Option<u32>,
    /// Post the input to the window instead of taking the focus (experimental).
    #[serde(default)]
    no_focus: bool,
    #[serde(flatten)]
    limits: TreeLimits,
}

/// Arguments of `invoke_element`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct InvokeElementArgs {
    /// Window id, the decimal number `list_windows` reports as `id`.
    window_id: i64,
    /// Selector of the element to press, for example `button[name="Save"]`.
    selector: String,
    /// Which match to press when the selector matches several elements.
    #[serde(default)]
    nth: Option<usize>,
    #[serde(flatten)]
    limits: TreeLimits,
}

/// The answer of `get_tree`, which is the tree plus the window it belongs to.
#[derive(Debug, serde::Serialize)]
struct TreeAnswer<'a> {
    window_id: i64,
    #[serde(flatten)]
    tree: &'a AccessibilityTree,
}

impl From<PointArgs> for Point {
    fn from(point: PointArgs) -> Self {
        Point {
            x: point.x,
            y: point.y,
        }
    }
}

#[tool_router]
impl GentleViewServer {
    #[tool(
        description = "List the visible top-level windows an app owns, with the id, pid, \
                       process name, title and bounds of each one. Filter by process id or by \
                       a case-insensitive part of the title."
    )]
    fn list_windows(
        &self,
        Parameters(args): Parameters<ListWindowsArgs>,
    ) -> Result<String, String> {
        let windows = self
            .backend
            .list_windows()
            .map_err(|error| error.to_string())?;
        let matching = backend::filter_windows(windows, args.pid, args.title.as_deref());
        as_json(&matching)
    }

    #[tool(
        description = "Start a program, wait until it opens its first visible window, and \
                       report the pid it started and that window. The app keeps running, so \
                       later calls address the window by the id it reports."
    )]
    fn launch(&self, Parameters(args): Parameters<LaunchArgs>) -> Result<String, String> {
        let launched = self
            .backend
            .launch(&LaunchRequest {
                executable: args.program.into(),
                args: args.args,
                timeout: Duration::from_secs(args.timeout.unwrap_or(LAUNCH_TIMEOUT)),
            })
            .map_err(|error| error.to_string())?;
        as_json(&launched)
    }

    #[tool(
        description = "Bring a window to the foreground. It fails instead of claiming success \
                       when Windows keeps another window in the foreground."
    )]
    fn focus(&self, Parameters(args): Parameters<FocusArgs>) -> Result<String, String> {
        let window = handle(args.window_id)?;
        self.backend
            .focus(window)
            .map_err(|error| error.to_string())?;
        Ok(format!("focused window {}\n", window.0))
    }

    #[tool(
        description = "Set the client area of a window to an exact size in physical pixels: the \
                       size a later `screenshot` of the client area has. It reports the geometry \
                       the window ended up with, which is not the requested one when Windows \
                       refuses the size."
    )]
    fn resize(&self, Parameters(args): Parameters<ResizeArgs>) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let size = parse_size(&args.size)?;
        let geometry = self
            .backend
            .resize(window, size)
            .map_err(|error| error.to_string())?;
        as_json(&geometry)
    }

    #[tool(
        description = "Capture a window and return the PNG as an image, plus its width, height \
                       and window id. By default the picture is the client area: exactly the \
                       pixels `click`, `hover`, `drag` and `scroll` take. A minimized window \
                       cannot be captured."
    )]
    fn screenshot(
        &self,
        Parameters(args): Parameters<ScreenshotArgs>,
    ) -> Result<CallToolResult, String> {
        let window = handle(args.window_id)?;
        let capture = self
            .backend
            .capture(&CaptureRequest {
                window,
                area: if args.frame {
                    CaptureArea::Frame
                } else {
                    CaptureArea::Client
                },
                timeout: Duration::from_secs(args.timeout.unwrap_or(CAPTURE_TIMEOUT)),
            })
            .map_err(|error| error.to_string())?;
        let png = encode::png(&capture.image)?;
        // Windows can refuse to hide the cursor or the capture border. Say so,
        // but never fail a capture over it, exactly like the command line.
        for warning in &capture.warnings {
            eprintln!("gentle-view: warning: {warning}");
        }

        let mut text = format!(
            "window_id: {}\nwidth: {}\nheight: {}",
            window.0, capture.image.width, capture.image.height
        );
        if let Some(path) = &args.save_path {
            std::fs::write(path, &png).map_err(|error| format!("cannot write {path}: {error}"))?;
            text.push_str(&format!("\npath: {path}"));
        }
        for warning in &capture.warnings {
            text.push_str(&format!("\nwarning: {warning}"));
        }

        let data = base64::engine::general_purpose::STANDARD.encode(&png);
        Ok(CallToolResult::success(vec![
            ContentBlock::text(text),
            ContentBlock::image(data, "image/png"),
        ]))
    }

    #[tool(
        description = "Type Unicode text into a window, whatever the keyboard layout of the \
                       machine is. A newline types Enter."
    )]
    fn type_text(&self, Parameters(args): Parameters<TypeTextArgs>) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let delivery = delivery(args.no_focus);
        self.backend
            .type_text(window, &args.text, delivery)
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "typed {} characters into window {} (delivery: {delivery})\n",
            args.text.chars().count(),
            window.0
        ))
    }

    #[tool(
        description = "Press a key, a shortcut (`ctrl+shift+p`) or a sequence of shortcuts \
                       (`\"ctrl+k ctrl+s\"`) by virtual key, so the chord is the same physical key \
                       on any keyboard layout. An unknown key name fails with the list of valid \
                       ones. With no_focus, only Ctrl+A on an explicit native Windows Edit HWND is supported."
    )]
    fn press_keys(&self, Parameters(args): Parameters<PressKeysArgs>) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let delivery = delivery(args.no_focus);
        let chords = parse_chords(&args.chords)?;
        press_chords(self.backend.as_ref(), window, &chords, delivery)?;
        if args.no_focus {
            return Ok(format!(
                "selected all in Edit {} (delivery: edit-select-all)\n",
                window.0
            ));
        }
        Ok(format!(
            "pressed {} into window {} (delivery: {delivery})\n",
            args.chords
                .split_whitespace()
                .collect::<Vec<&str>>()
                .join(" "),
            window.0
        ))
    }

    #[tool(
        description = "Click a point inside a window's client area, in physical pixels of a \
                       `screenshot` of that window, with the left, right or middle button and \
                       any number of clicks. A point outside the client area is rejected before \
                       anything is sent."
    )]
    fn click(&self, Parameters(args): Parameters<ClickArgs>) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let button = mouse_button(args.button.as_deref())?;
        let count = args.count.unwrap_or(1);
        if count == 0 {
            return Err("a click needs a count of 1 or more".to_string());
        }
        let delivery = delivery(args.no_focus);
        self.backend
            .click(&ClickRequest {
                window,
                position: Point {
                    x: args.x,
                    y: args.y,
                },
                button,
                count,
                delivery,
            })
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "clicked {} {} time(s) at ({}, {}) in window {} (delivery: {delivery})\n",
            button_name(button),
            count,
            args.x,
            args.y,
            window.0
        ))
    }

    #[tool(
        description = "Move the mouse to a point inside a window's client area, in physical \
                       pixels of a `screenshot` of that window."
    )]
    fn hover(&self, Parameters(args): Parameters<HoverArgs>) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let delivery = delivery(args.no_focus);
        self.backend
            .hover(
                window,
                Point {
                    x: args.x,
                    y: args.y,
                },
                delivery,
            )
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "moved the mouse to ({}, {}) in window {} (delivery: {delivery})\n",
            args.x, args.y, window.0
        ))
    }

    #[tool(
        description = "Press the left button at one client point of a window, move to another \
                       and release, in physical pixels of a `screenshot` of that window."
    )]
    fn drag(&self, Parameters(args): Parameters<DragArgs>) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let from = Point::from(args.from);
        let to = Point::from(args.to);
        let delivery = delivery(args.no_focus);
        self.backend
            .drag(&DragRequest {
                window,
                from,
                to,
                delivery,
            })
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "dragged from ({}, {}) to ({}, {}) in window {} (delivery: {delivery})\n",
            from.x, from.y, to.x, to.y, window.0
        ))
    }

    #[tool(
        description = "Scroll with the mouse wheel inside a window: vertical and horizontal \
                       notches, at a client point or at the middle of the client area. It \
                       reports the point it scrolled at."
    )]
    fn scroll(&self, Parameters(args): Parameters<ScrollArgs>) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let delivery = delivery(args.no_focus);
        let delta_x = args.delta_x.unwrap_or(0);
        let at = args.at.map(Point::from);
        let scrolled = self
            .backend
            .scroll(&ScrollRequest {
                window,
                delta_x,
                delta_y: args.delta_y,
                at,
                delivery,
            })
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "scrolled ({delta_x}, {}) at ({}, {}) in window {} (delivery: {delivery})\n",
            args.delta_y, scrolled.x, scrolled.y, window.0
        ))
    }
    #[tool(
        description = "Read the accessibility tree of a window: the role (control type) and name \
                       of every element, its automation id and class name, whether it is enabled, \
                       focused or offscreen, its value when the element reports one, and its \
                       bounds in client-area physical pixels — the same pixels a `screenshot` \
                       shows. A read a depth or element limit stopped is reported as truncated."
    )]
    fn get_tree(&self, Parameters(args): Parameters<GetTreeArgs>) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let tree = self
            .backend
            .accessibility_tree(&TreeRequest {
                window,
                depth: args.limits.depth(),
                max_nodes: args.limits.max_nodes(),
            })
            .map_err(|error| error.to_string())?;
        as_json(&TreeAnswer {
            window_id: window.0,
            tree: &tree,
        })
    }

    #[tool(
        description = "Find the elements of a window that a selector matches, with their bounds \
                       in client-area physical pixels. Selectors are `button`, \
                       `button[name=\"Save\"]`, `[name=\"Save\"]`, \
                       `[automation_id=\"save\"]` or `window >> button` for a descendant; the \
                       role is matched ignoring case and the attributes exactly. No match is a \
                       tool error that lists what the tree does hold."
    )]
    fn find_elements(
        &self,
        Parameters(args): Parameters<FindElementsArgs>,
    ) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let search = select::search(
            self.backend.as_ref(),
            window,
            &args.selector,
            args.limits.depth(),
            args.limits.max_nodes(),
        )?;
        report_warnings(&search.warnings);
        let matches: Vec<crate::backend::AccessibilityNode> = search
            .matches
            .into_iter()
            .map(|element| element.node)
            .collect();
        as_json(&matches)
    }

    #[tool(
        description = "Click the middle of the element a selector matches, through the same \
                       focus and covering checks as `click`. Pass `nth` when the selector matches \
                       several elements; without it, several matches are a tool error that lists \
                       them."
    )]
    fn click_element(
        &self,
        Parameters(args): Parameters<ClickElementArgs>,
    ) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let button = mouse_button(args.button.as_deref())?;
        let count = args.count.unwrap_or(1);
        if count == 0 {
            return Err("a click needs a count of 1 or more".to_string());
        }
        let resolution = select::resolve(
            self.backend.as_ref(),
            window,
            &args.selector,
            args.nth,
            args.limits.depth(),
            args.limits.max_nodes(),
        )?;
        report_warnings(&resolution.warnings);
        let position = resolution.element.center();
        let delivery = delivery(args.no_focus);
        self.backend
            .click(&ClickRequest {
                window,
                position,
                button,
                count,
                delivery,
            })
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "clicked {} {} time(s) at ({}, {}) in window {} (delivery: {delivery}) on {} \"{}\"\n",
            button_name(button),
            count,
            position.x,
            position.y,
            window.0,
            resolution.element.node.role,
            resolution.element.node.name
        ))
    }

    #[tool(
        description = "Press the element a selector matches through its UI Automation Invoke \
                       pattern, without moving the mouse. An element without that pattern is a \
                       tool error that says to click it instead."
    )]
    fn invoke_element(
        &self,
        Parameters(args): Parameters<InvokeElementArgs>,
    ) -> Result<String, String> {
        let window = handle(args.window_id)?;
        let element = self
            .backend
            .invoke_selected(
                &TreeRequest {
                    window,
                    depth: args.limits.depth(),
                    max_nodes: args.limits.max_nodes(),
                },
                &args.selector,
                args.nth,
                report_warnings,
            )
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "invoked {} \"{}\" of window {}\n",
            element.role, element.name, window.0
        ))
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "gentle-view",
    instructions = "Drive and screenshot a GPUI desktop app from the outside: list or launch a \
                    window, focus and resize it, screenshot it, then type, press keys, click, \
                    drag and scroll in it. Every coordinate and size is a physical pixel of a \
                    screenshot of the window's client area."
)]
impl ServerHandler for GentleViewServer {}

/// Run the MCP server over stdio until the client closes it.
pub fn serve() -> Result<(), String> {
    // A tool call is a blocking OS call — a launch waits for a window, a capture
    // waits for a frame — so the server runs on a multi-thread runtime: one
    // worker can sit in a tool while another keeps the protocol moving.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start the MCP server: {error}"))?;
    runtime.block_on(serve_until_closed())
}

async fn serve_until_closed() -> Result<(), String> {
    let service = GentleViewServer::new()
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|error| format!("cannot start the MCP server: {error}"))?;
    service
        .waiting()
        .await
        .map_err(|error| format!("the MCP server stopped: {error}"))?;
    Ok(())
}

/// Print what a search could not cover, which an MCP client sees on stderr like
/// every other log line.
fn report_warnings(warnings: &[String]) {
    for warning in warnings {
        eprintln!("gentle-view: warning: {warning}");
    }
}

/// The window handle of a `window_id` argument, validated exactly like the
/// command line validates the id it is given.
fn handle(window_id: i64) -> Result<WindowHandle, String> {
    parse_window_id(&window_id.to_string())
}

/// How an input tool delivers its input.
fn delivery(no_focus: bool) -> InputDelivery {
    if no_focus {
        InputDelivery::PostMessage
    } else {
        InputDelivery::Focus
    }
}

fn mouse_button(name: Option<&str>) -> Result<MouseButton, String> {
    match name.unwrap_or("left").to_lowercase().as_str() {
        "left" => Ok(MouseButton::Left),
        "right" => Ok(MouseButton::Right),
        "middle" => Ok(MouseButton::Middle),
        other => Err(format!(
            "unknown mouse button \"{other}\": valid buttons are left, right and middle"
        )),
    }
}

fn button_name(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "left",
        MouseButton::Right => "right",
        MouseButton::Middle => "middle",
    }
}

/// A tool answer as pretty JSON, which an agent can read and parse.
fn as_json<T: serde::Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string_pretty(value)
        .map_err(|error| format!("cannot describe the answer: {error}"))
}
