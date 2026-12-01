//! `gentle-view` command line: parse the arguments, ask the active OS backend
//! and print the answer for humans or, with `--json`, for agents.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use gentle_view::backend::{
    self, CaptureArea, CaptureRequest, LaunchRequest, Rect, WindowGeometry, WindowInfo,
};
use gentle_view::doctor::DoctorReport;
use gentle_view::encode;
use gentle_view::parse::{parse_size, parse_window_id};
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
            let windows = backend
                .list_windows()
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|window| pid.is_none_or(|pid| window.pid == pid))
                .filter(|window| matches_title(window, title.as_deref()))
                .collect::<Vec<WindowInfo>>();
            if cli.json {
                print_json(&windows)
            } else {
                println!("{}", render_windows(&windows));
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

fn matches_title(window: &WindowInfo, title: Option<&str>) -> bool {
    match title {
        None => true,
        Some(title) => window.title.to_lowercase().contains(&title.to_lowercase()),
    }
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
