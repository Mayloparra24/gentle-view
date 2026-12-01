//! `gentle-view` command line: parse the arguments, ask the active OS backend
//! and print the answer for humans or, with `--json`, for agents.

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use gentle_view::backend;
use gentle_view::doctor::DoctorReport;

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
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("gentle-view: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Command::Doctor => {
            let backend = backend::active();
            let report = DoctorReport::detect(backend.as_ref());
            if cli.json {
                let json = serde_json::to_string_pretty(&report)
                    .map_err(|error| format!("cannot print the report as JSON: {error}"))?;
                println!("{json}");
            } else {
                print!("{}", report.render_text());
            }
            Ok(())
        }
    }
}
