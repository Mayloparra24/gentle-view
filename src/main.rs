//! `gentle-view` command line: parse the arguments, ask the active OS backend
//! and print the answer for humans or, with `--json`, for agents.

#[cfg(windows)]
mod agent_marker;
mod cooperate;
mod scenario;
mod visual_diff;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use gentle_view::backend::{
    self, AccessibilityNode, AccessibilityTree, CaptureArea, CaptureRequest, ClickRequest,
    DragRequest, InputDelivery, LaunchRequest, MouseButton, Point, Rect, ScrollRequest,
    TreeRequest, WindowGeometry, WindowInfo,
};
use gentle_view::doctor::DoctorReport;
use gentle_view::encode;
use gentle_view::keys::{parse_chords, press_chords};
use gentle_view::parse::{parse_size, parse_window_id};
use gentle_view::select;
use serde::Serialize;

/// Drive and screenshot any unmodified GPUI desktop app from the outside.
#[derive(Debug, Parser)]
#[command(name = "gentle-view", version, about, long_about = None)]
struct Cli {
    /// Print machine-readable JSON instead of text.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Report the OS, the active backend and what it can do today.
    Doctor,
    /// Serve the Model Context Protocol over stdio, so an AI agent drives a
    /// window with tools instead of commands.
    Mcp,
    /// List the visible top-level windows.
    Windows {
        /// Only windows owned by this process id.
        #[arg(long, value_name = "PID")]
        pid: Option<u32>,
        /// Only windows whose title contains this text, ignoring case.
        #[arg(long, value_name = "TEXT")]
        title: Option<String>,
    },
    /// Start a program and print the first window it opens.
    Launch {
        /// Seconds to wait for a window before giving up.
        #[arg(long, default_value_t = 20, value_name = "SECONDS")]
        timeout: u64,
        /// The program and its arguments, after `--`.
        #[arg(
            value_name = "PROGRAM",
            required = true,
            num_args = 1..,
            trailing_var_arg = true,
            allow_hyphen_values = true
        )]
        program: Vec<String>,
    },
    /// Bring a window to the foreground.
    Focus {
        /// Window id, from `gentle-view windows`.
        id: String,
    },
    /// Set the client area of a window to an exact size, in physical pixels.
    Resize {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Client size as <width>x<height>, for example 1280x720.
        size: String,
    },
    /// Compare two equal-size RGBA8 screenshots without a desktop.
    Diff {
        base: String,
        head: String,
        /// Write the highlighted pixels to a new PNG file.
        #[arg(long, value_name = "PNG")]
        output: String,
        /// Ignore absolute changes up to this value in each RGBA channel.
        #[arg(long, default_value_t = 0, value_name = "0..255")]
        tolerance: u8,
    },
    /// Capture a window as a PNG file.
    Screenshot {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Write the PNG here instead of a unique file in the temporary directory.
        #[arg(short = 'o', long = "output", value_name = "PATH")]
        output: Option<PathBuf>,
        /// Capture the whole window, title bar and borders included.
        #[arg(long)]
        frame: bool,
        /// Seconds to wait for a frame before giving up.
        #[arg(long, default_value_t = 10, value_name = "SECONDS")]
        timeout: u64,
    },
    /// Type Unicode text into a window. A newline types Enter.
    Type {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Text to type, whatever the keyboard layout is.
        text: String,
        #[command(flatten)]
        delivery: DeliveryArgs,
    },
    /// Press a key, a shortcut or a sequence of shortcuts.
    Key {
        /// Window id. With --no-focus, use the native Windows Edit HWND itself (Ctrl+A only).
        id: String,
        /// One chord (`ctrl+shift+p`) or a space-separated sequence
        /// (`"ctrl+k ctrl+s"`), pressed in that order.
        chords: String,
        #[command(flatten)]
        delivery: DeliveryArgs,
    },
    /// Click a point inside a window's client area, or the element a selector
    /// matches.
    Click {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Client x, in physical pixels of a screenshot of that window.
        #[arg(allow_negative_numbers = true)]
        x: Option<i32>,
        /// Client y, in physical pixels of a screenshot of that window.
        #[arg(allow_negative_numbers = true)]
        y: Option<i32>,
        /// Click the middle of the element this selector matches instead of a
        /// point, for example `button[name="Save"]`.
        #[arg(long, value_name = "SELECTOR")]
        selector: Option<String>,
        /// Which match to click when the selector matches several elements.
        #[arg(long, value_name = "N")]
        nth: Option<usize>,
        /// Button to press.
        #[arg(long, value_enum, default_value = "left")]
        button: ButtonArg,
        /// How many press/release pairs, so `2` is a double click.
        #[arg(long, default_value_t = 1, value_name = "N")]
        count: u32,
        #[command(flatten)]
        limits: TreeArgs,
        #[command(flatten)]
        delivery: DeliveryArgs,
    },
    /// Read the accessibility tree of a window: one line per element, indented
    /// by depth.
    Tree {
        /// Window id, from `gentle-view windows`.
        id: String,
        #[command(flatten)]
        limits: TreeArgs,
    },
    /// Print every element of a window that a selector matches, with its bounds.
    Find {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Selector, for example `button`, `button[name="Save"]`, `[name="Save"]`,
        /// `[automation_id="save"]`, or `window >> button` for a descendant.
        selector: String,
        #[command(flatten)]
        limits: TreeArgs,
    },
    /// Press an element through its Invoke pattern, without the mouse.
    Invoke {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Selector of the element to press.
        selector: String,
        /// Which match to press when the selector matches several elements.
        #[arg(long, value_name = "N")]
        nth: Option<usize>,
        #[command(flatten)]
        limits: TreeArgs,
    },
    /// Press one native button and verify a new match, without taking focus.
    Cooperate {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Selector of one native button.
        selector: String,
        /// Must be absent before the press and present afterwards.
        #[arg(long, value_name = "SELECTOR")]
        expect: String,
        /// Permit one real mouse click on the already foreground window.
        #[arg(long)]
        shared: bool,
    },
    /// Run a JSON array of wait, assert, invoke and screenshot steps against one window.
    Scenario {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Scenario file, for example examples/scenario.json.
        file: PathBuf,
        /// Directory for named screenshot steps (requires --size).
        #[arg(long, value_name = "DIR")]
        capture_dir: Option<PathBuf>,
        /// Client size in physical pixels for screenshot steps.
        #[arg(long, value_name = "WIDTHxHEIGHT")]
        size: Option<String>,
    },
    /// Move the mouse to a point inside a window's client area.
    Hover {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Client x, in physical pixels of a screenshot of that window.
        #[arg(allow_negative_numbers = true)]
        x: i32,
        /// Client y, in physical pixels of a screenshot of that window.
        #[arg(allow_negative_numbers = true)]
        y: i32,
        #[command(flatten)]
        delivery: DeliveryArgs,
    },
    /// Press the left button, move and release, inside a window's client area.
    Drag {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Client x where the drag starts.
        #[arg(allow_negative_numbers = true)]
        x1: i32,
        /// Client y where the drag starts.
        #[arg(allow_negative_numbers = true)]
        y1: i32,
        /// Client x where the drag ends.
        #[arg(allow_negative_numbers = true)]
        x2: i32,
        /// Client y where the drag ends.
        #[arg(allow_negative_numbers = true)]
        y2: i32,
        #[command(flatten)]
        delivery: DeliveryArgs,
    },
    /// Scroll inside a window with the mouse wheel.
    Scroll {
        /// Window id, from `gentle-view windows`.
        id: String,
        /// Vertical wheel notches, positive up (away from the user).
        #[arg(allow_negative_numbers = true)]
        dy: i32,
        /// Horizontal wheel notches, positive to the right.
        #[arg(
            long,
            default_value_t = 0,
            value_name = "N",
            allow_negative_numbers = true
        )]
        dx: i32,
        /// Client point to scroll at; the middle of the client area by default.
        #[arg(long, num_args = 2, value_names = ["X", "Y"], allow_negative_numbers = true)]
        at: Option<Vec<i32>>,
        #[command(flatten)]
        delivery: DeliveryArgs,
    },
}

/// How much of a window's accessibility tree a command reads.
#[derive(Debug, clap::Args)]
struct TreeArgs {
    /// Levels of elements to read below the window element; 0 reads the window
    /// element alone.
    #[arg(long, default_value_t = select::DEFAULT_DEPTH, value_name = "N")]
    depth: u32,
    /// Stop after this many elements, and report the tree as truncated.
    #[arg(long, default_value_t = select::DEFAULT_MAX_NODES, value_name = "N")]
    max_nodes: usize,
}

/// How every input command delivers its input.
#[derive(Debug, clap::Args)]
struct DeliveryArgs {
    /// Target the window without taking focus (experimental).
    #[arg(long)]
    no_focus: bool,
}

impl DeliveryArgs {
    fn delivery(&self) -> InputDelivery {
        if self.no_focus {
            InputDelivery::PostMessage
        } else {
            InputDelivery::Focus
        }
    }
}

/// Mouse button as the command line writes it.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum ButtonArg {
    Left,
    Right,
    Middle,
}

impl From<ButtonArg> for MouseButton {
    fn from(button: ButtonArg) -> Self {
        match button {
            ButtonArg::Left => MouseButton::Left,
            ButtonArg::Right => MouseButton::Right,
            ButtonArg::Middle => MouseButton::Middle,
        }
    }
}

fn main() -> ExitCode {
    // Everything this tool prints or accepts is a physical pixel, which only
    // holds for a DPI aware process: say so when it does not work.
    if let Err(message) = gentle_view::dpi::init() {
        eprintln!("gentle-view: warning: {message}");
    }

    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("gentle-view: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let backend = backend::active();
    match cli.command {
        Command::Doctor => {
            let report = DoctorReport::detect(backend.as_ref());
            if cli.json {
                print_json(&report)?
            } else {
                print!("{}", report.render_text());
            }
            Ok(())
        }
        Command::Windows { pid, title } => {
            let windows = backend.list_windows().map_err(|error| error.to_string())?;
            let windows = backend::filter_windows(windows, pid, title.as_deref());
            if cli.json {
                print_json(&windows)
            } else {
                println!("{}", render_windows(&windows));
                Ok(())
            }
        }
        Command::Mcp => gentle_view::mcp::serve(),
        Command::Cooperate {
            id,
            selector,
            expect,
            shared,
        } => {
            let window = parse_window_id(&id)?;
            cooperate::run(backend.as_ref(), window, &selector, &expect, shared)?;
            if cli.json {
                print_json(&serde_json::json!({"window_id": window.0, "verified": true}))
            } else {
                println!("id: {}\nverified: true", window.0);
                Ok(())
            }
        }
        Command::Scenario {
            id,
            file,
            capture_dir,
            size,
        } => {
            let handle = parse_window_id(&id)?;
            let size = size.as_deref().map(parse_size).transpose()?;
            let steps = scenario::run(
                backend.as_ref(),
                handle,
                &file,
                capture_dir.as_deref(),
                size,
            )?;
            if cli.json {
                print_json(&serde_json::json!({"window_id": handle.0, "steps": steps}))
            } else {
                println!("id: {}\nsteps: {steps}", handle.0);
                Ok(())
            }
        }
        Command::Launch { timeout, program } => {
            let (executable, args) = program
                .split_first()
                .ok_or_else(|| "launch needs a program to start".to_string())?;
            let launched = backend
                .launch(&LaunchRequest {
                    executable: executable.into(),
                    args: args.to_vec(),
                    timeout: Duration::from_secs(timeout),
                })
                .map_err(|error| error.to_string())?;
            if cli.json {
                print_json(&launched)
            } else {
                println!("pid: {}", launched.pid);
                println!("{}", render_window(&launched.window));
                Ok(())
            }
        }
        Command::Focus { id } => {
            let handle = parse_window_id(&id)?;
            backend.focus(handle).map_err(|error| error.to_string())?;
            let focused = FocusOutput { id: handle.0 };
            if cli.json {
                print_json(&focused)
            } else {
                println!("id: {}\nfocused: true", focused.id);
                Ok(())
            }
        }
        Command::Resize { id, size } => {
            let handle = parse_window_id(&id)?;
            let requested = parse_size(&size)?;
            let geometry = backend
                .resize(handle, requested)
                .map_err(|error| error.to_string())?;
            let resized = ResizeOutput {
                id: handle.0,
                geometry,
            };
            if cli.json {
                print_json(&resized)
            } else {
                println!("id: {}", resized.id);
                println!("{}", render_geometry(&resized.geometry));
                Ok(())
            }
        }
        Command::Diff {
            base,
            head,
            output,
            tolerance,
        } => visual_diff::run(&base, &head, &output, tolerance, cli.json),
        Command::Screenshot {
            id,
            output,
            frame,
            timeout,
        } => {
            let handle = parse_window_id(&id)?;
            let capture = backend
                .capture(&CaptureRequest {
                    window: handle,
                    area: if frame {
                        CaptureArea::Frame
                    } else {
                        CaptureArea::Client
                    },
                    timeout: Duration::from_secs(timeout),
                })
                .map_err(|error| error.to_string())?;
            // Windows can refuse to hide the cursor or the capture border; that
            // is worth saying out loud, but it never fails the screenshot.
            for warning in &capture.warnings {
                eprintln!("gentle-view: warning: {warning}");
            }

            let path = output.unwrap_or_else(temporary_png_path);
            let bytes = encode::png(&capture.image)?;
            std::fs::write(&path, &bytes)
                .map_err(|error| format!("cannot write {}: {error}", path.display()))?;

            let written = ScreenshotOutput {
                path: path.display().to_string(),
                width: capture.image.width,
                height: capture.image.height,
                window_id: handle.0,
                frame,
                warnings: capture.warnings,
            };
            if cli.json {
                print_json(&written)
            } else {
                println!(
                    "path: {}\nwidth: {}\nheight: {}",
                    written.path, written.width, written.height
                );
                Ok(())
            }
        }
        Command::Type { id, text, delivery } => {
            let handle = parse_window_id(&id)?;
            let delivery = delivery.delivery();
            backend
                .type_text(handle, &text, delivery)
                .map_err(|error| error.to_string())?;
            print_input(
                &InputOutput::Type {
                    window_id: handle.0,
                    text,
                    delivery,
                },
                cli.json,
            )
        }
        Command::Key {
            id,
            chords,
            delivery,
        } => {
            let handle = parse_window_id(&id)?;
            let parsed = parse_chords(&chords)?;
            let delivery = delivery.delivery();
            press_chords(backend.as_ref(), handle, &parsed, delivery)?;
            let spoken = chords.split_whitespace().map(str::to_string).collect();
            print_input(
                &InputOutput::Key {
                    window_id: handle.0,
                    chords: spoken,
                    delivery: match delivery {
                        InputDelivery::Focus => "focus",
                        InputDelivery::PostMessage => "edit-select-all",
                    },
                },
                cli.json,
            )
        }
        Command::Click {
            id,
            x,
            y,
            selector,
            nth,
            button,
            count,
            limits,
            delivery,
        } => {
            let handle = parse_window_id(&id)?;
            if count == 0 {
                return Err("a click needs --count 1 or more".to_string());
            }
            let position = match (selector, x, y) {
                (Some(_), Some(_), _) | (Some(_), _, Some(_)) => {
                    return Err(
                        "click takes either a point (x y) or --selector <selector>, not both"
                            .to_string(),
                    );
                }
                (Some(selector), None, None) => {
                    let resolution = select::resolve(
                        backend.as_ref(),
                        handle,
                        &selector,
                        nth,
                        limits.depth,
                        limits.max_nodes,
                    )?;
                    for warning in &resolution.warnings {
                        eprintln!("gentle-view: warning: {warning}");
                    }
                    resolution.element.center()
                }
                (None, Some(x), Some(y)) => {
                    if nth.is_some() {
                        return Err("--nth needs --selector: it picks between the elements a \
                                    selector matches"
                            .to_string());
                    }
                    Point { x, y }
                }
                (None, None, None) => {
                    return Err("click needs a point (x y) or --selector <selector>".to_string());
                }
                (None, Some(_), None) | (None, None, Some(_)) => {
                    return Err("click needs both x and y, or --selector <selector>".to_string());
                }
            };
            let button = MouseButton::from(button);
            let delivery = delivery.delivery();
            backend
                .click(&ClickRequest {
                    window: handle,
                    position,
                    button,
                    count,
                    delivery,
                })
                .map_err(|error| error.to_string())?;
            print_input(
                &InputOutput::Click {
                    window_id: handle.0,
                    x: position.x,
                    y: position.y,
                    button,
                    count,
                    delivery,
                },
                cli.json,
            )
        }
        Command::Tree { id, limits } => {
            let handle = parse_window_id(&id)?;
            let tree = backend
                .accessibility_tree(&TreeRequest {
                    window: handle,
                    depth: limits.depth,
                    max_nodes: limits.max_nodes,
                })
                .map_err(|error| error.to_string())?;
            let output = TreeOutput {
                window_id: handle.0,
                tree,
            };
            if cli.json {
                print_json(&output)
            } else {
                println!("{}", render_tree(&output.tree));
                Ok(())
            }
        }
        Command::Find {
            id,
            selector,
            limits,
        } => {
            let handle = parse_window_id(&id)?;
            let search = select::search(
                backend.as_ref(),
                handle,
                &selector,
                limits.depth,
                limits.max_nodes,
            )?;
            for warning in &search.warnings {
                eprintln!("gentle-view: warning: {warning}");
            }
            let matches: Vec<AccessibilityNode> = search
                .matches
                .into_iter()
                .map(|element| element.node)
                .collect();
            if cli.json {
                print_json(&matches)
            } else {
                for node in &matches {
                    println!("{}", select::line(node));
                }
                Ok(())
            }
        }
        Command::Invoke {
            id,
            selector,
            nth,
            limits,
        } => {
            let handle = parse_window_id(&id)?;
            let element = backend
                .invoke_selected(
                    &TreeRequest {
                        window: handle,
                        depth: limits.depth,
                        max_nodes: limits.max_nodes,
                    },
                    &selector,
                    nth,
                    |warnings| {
                        for warning in warnings {
                            eprintln!("gentle-view: warning: {warning}");
                        }
                    },
                )
                .map_err(|error| error.to_string())?;
            let output = InvokeOutput {
                action: "invoke",
                window_id: handle.0,
                element,
            };
            if cli.json {
                print_json(&output)
            } else {
                println!(
                    "id: {}\ninvoked: {} \"{}\"\nbounds: {}",
                    output.window_id,
                    output.element.role,
                    output.element.name,
                    render_rect(output.element.bounds)
                );
                Ok(())
            }
        }
        Command::Hover { id, x, y, delivery } => {
            let handle = parse_window_id(&id)?;
            let delivery = delivery.delivery();
            backend
                .hover(handle, Point { x, y }, delivery)
                .map_err(|error| error.to_string())?;
            print_input(
                &InputOutput::Hover {
                    window_id: handle.0,
                    x,
                    y,
                    delivery,
                },
                cli.json,
            )
        }
        Command::Drag {
            id,
            x1,
            y1,
            x2,
            y2,
            delivery,
        } => {
            let handle = parse_window_id(&id)?;
            let delivery = delivery.delivery();
            backend
                .drag(&DragRequest {
                    window: handle,
                    from: Point { x: x1, y: y1 },
                    to: Point { x: x2, y: y2 },
                    delivery,
                })
                .map_err(|error| error.to_string())?;
            print_input(
                &InputOutput::Drag {
                    window_id: handle.0,
                    from: Point { x: x1, y: y1 },
                    to: Point { x: x2, y: y2 },
                    delivery,
                },
                cli.json,
            )
        }
        Command::Scroll {
            id,
            dy,
            dx,
            at,
            delivery,
        } => {
            let handle = parse_window_id(&id)?;
            let at = match at.as_deref() {
                None => None,
                Some([x, y]) => Some(Point { x: *x, y: *y }),
                Some(_) => return Err("--at needs two coordinates: --at <x> <y>".to_string()),
            };
            let delivery = delivery.delivery();
            let scrolled = backend
                .scroll(&ScrollRequest {
                    window: handle,
                    delta_x: dx,
                    delta_y: dy,
                    at,
                    delivery,
                })
                .map_err(|error| error.to_string())?;
            print_input(
                &InputOutput::Scroll {
                    window_id: handle.0,
                    delta_x: dx,
                    delta_y: dy,
                    x: scrolled.x,
                    y: scrolled.y,
                    delivery,
                },
                cli.json,
            )
        }
    }
}

/// Print one input command's answer, as JSON or as text.
fn print_input(output: &InputOutput, json: bool) -> Result<(), String> {
    if json {
        print_json(output)
    } else {
        println!("{}", output.render_text());
        Ok(())
    }
}

/// `type`, `key`, `click`, `hover`, `drag` and `scroll` `--json` output: one
/// object describing the input that reached the window.
#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum InputOutput {
    /// Text typed into the window.
    Type {
        window_id: i64,
        text: String,
        delivery: InputDelivery,
    },
    /// Requested chords and how they were delivered.
    Key {
        window_id: i64,
        chords: Vec<String>,
        delivery: &'static str,
    },
    /// One click, or several press/release pairs of the same button.
    Click {
        window_id: i64,
        x: i32,
        y: i32,
        button: MouseButton,
        count: u32,
        delivery: InputDelivery,
    },
    /// Mouse moved to a point.
    Hover {
        window_id: i64,
        x: i32,
        y: i32,
        delivery: InputDelivery,
    },
    /// Left button held from `from` to `to`.
    Drag {
        window_id: i64,
        from: Point,
        to: Point,
        delivery: InputDelivery,
    },
    /// Wheel notches scrolled at `x`, `y`.
    Scroll {
        window_id: i64,
        delta_x: i32,
        delta_y: i32,
        x: i32,
        y: i32,
        delivery: InputDelivery,
    },
}

impl InputOutput {
    /// Plain-text form: the same key/value lines the other commands print.
    fn render_text(&self) -> String {
        match self {
            InputOutput::Type {
                window_id,
                text,
                delivery,
            } => format!("id: {window_id}\ntext: {text}\ndelivery: {delivery}"),
            InputOutput::Key {
                window_id,
                chords,
                delivery,
            } => format!(
                "id: {window_id}\nchords: {}\ndelivery: {delivery}",
                chords.join(" ")
            ),
            InputOutput::Click {
                window_id,
                x,
                y,
                button,
                count,
                delivery,
            } => format!(
                "id: {window_id}\nx: {x}\ny: {y}\nbutton: {}\ncount: {count}\ndelivery: {delivery}",
                render_button(*button)
            ),
            InputOutput::Hover {
                window_id,
                x,
                y,
                delivery,
            } => format!("id: {window_id}\nx: {x}\ny: {y}\ndelivery: {delivery}"),
            InputOutput::Drag {
                window_id,
                from,
                to,
                delivery,
            } => format!(
                "id: {window_id}\nfrom: x={} y={}\nto: x={} y={}\ndelivery: {delivery}",
                from.x, from.y, to.x, to.y
            ),
            InputOutput::Scroll {
                window_id,
                delta_x,
                delta_y,
                x,
                y,
                delivery,
            } => format!(
                "id: {window_id}\ndelta_x: {delta_x}\ndelta_y: {delta_y}\nx: {x}\ny: {y}\n\
                 delivery: {delivery}"
            ),
        }
    }
}

fn render_button(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "left",
        MouseButton::Right => "right",
        MouseButton::Middle => "middle",
    }
}

/// `screenshot --json` output.
#[derive(Debug, Serialize)]
struct ScreenshotOutput {
    /// File that now holds the PNG.
    path: String,
    /// Width of the captured pixels.
    width: u32,
    /// Height of the captured pixels.
    height: u32,
    /// Window the pixels belong to.
    window_id: i64,
    /// Whether the whole window was captured instead of the client area.
    frame: bool,
    /// What Windows refused to turn off, when it refused something.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

/// A PNG path in the temporary directory, unique because it carries the process
/// id and the current time in nanoseconds.
fn temporary_png_path() -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    std::env::temp_dir().join(format!(
        "gentle-view-screenshot-{}-{stamp}.png",
        std::process::id()
    ))
}

/// `tree --json` output: the window it read, and the tree with its size and
/// whether a limit cut it off.
#[derive(Debug, Serialize)]
struct TreeOutput {
    window_id: i64,
    #[serde(flatten)]
    tree: AccessibilityTree,
}

/// `invoke --json` output: the element the Invoke pattern pressed.
#[derive(Debug, Serialize)]
struct InvokeOutput {
    action: &'static str,
    window_id: i64,
    element: AccessibilityNode,
}

/// The tree as an indented outline, one line per element.
fn render_tree(tree: &AccessibilityTree) -> String {
    let mut lines = Vec::new();
    render_node(&tree.root, 0, &mut lines);
    // A read that stopped at a limit left elements out: say so, never return a
    // tree that looks complete.
    if tree.truncated {
        lines.push(format!(
            "truncated: true ({} elements read; raise --depth or --max-nodes to read more)",
            tree.nodes
        ));
    }
    lines.join("\n")
}

fn render_node(node: &AccessibilityNode, level: u32, lines: &mut Vec<String>) {
    let mut line = "  ".repeat(level as usize);
    line.push_str(&node.role);
    if !node.name.is_empty() {
        line.push_str(&format!(" \"{}\"", node.name));
    }
    if !node.automation_id.is_empty() {
        line.push_str(&format!(" automation_id={}", node.automation_id));
    }
    if !node.class_name.is_empty() {
        line.push_str(&format!(" class={}", node.class_name));
    }
    line.push_str(if node.enabled {
        " enabled"
    } else {
        " disabled"
    });
    if node.focused {
        line.push_str(" focused");
    }
    if node.offscreen {
        line.push_str(" offscreen");
    }
    if let Some(value) = &node.value {
        line.push_str(&format!(" value=\"{value}\""));
    }
    line.push_str(&format!(" bounds: {}", render_rect(node.bounds)));
    lines.push(line);
    for child in &node.children {
        render_node(child, level + 1, lines);
    }
}

/// `focus --json` output.
#[derive(Debug, Serialize)]
struct FocusOutput {
    id: i64,
}

/// `resize --json` output: the geometry the window ended up with.
#[derive(Debug, Serialize)]
struct ResizeOutput {
    id: i64,
    #[serde(flatten)]
    geometry: WindowGeometry,
}

fn print_json<T: Serialize>(value: &T) -> Result<(), String> {
    let json = serde_json::to_string_pretty(value)
        .map_err(|error| format!("cannot print the answer as JSON: {error}"))?;
    println!("{json}");
    Ok(())
}

/// One window as a key/value block, the same shape `launch` and `resize` use.
fn render_window(window: &WindowInfo) -> String {
    format!(
        "id: {}\npid: {}\nprocess_name: {}\ntitle: {}\nbounds: {}\n",
        window.handle.0,
        window.pid,
        window.process_name,
        window.title,
        render_rect(window.bounds),
    )
}

fn render_windows(windows: &[WindowInfo]) -> String {
    if windows.is_empty() {
        return "no window matches".to_string();
    }
    windows
        .iter()
        .map(render_window)
        .collect::<Vec<String>>()
        .join("\n")
}

fn render_geometry(geometry: &WindowGeometry) -> String {
    format!(
        "bounds: {}\nclient_size: {}x{}",
        render_rect(geometry.bounds),
        geometry.client_size.width,
        geometry.client_size.height,
    )
}

fn render_rect(rect: Rect) -> String {
    format!(
        "x={} y={} width={} height={}",
        rect.x, rect.y, rect.width, rect.height
    )
}
