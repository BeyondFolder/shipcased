//! shipcased: turn a Playwright trace into a usage guide with annotated screenshots.
//!
//! How it works is described in `docs/architecture.md`. This binary is the entry point:
//! it parses the command line and maps the outcome to an exit code.

mod annotate;
mod changes;
mod cli;
mod context;
mod guide;
mod guide_command;
mod model;
mod release_note;
mod render;
mod spoken;
mod video_command;
mod write;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command};

/// Exit code when shipcased itself failed (bad flags, no trace, unwritable output). clap
/// uses the same code for usage errors.
const EXIT_TOOL_ERROR: u8 = 2;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Guide(args) => guide_command::run(&args),
        Command::Video(args) => video_command::run(&args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("shipcased: {message}");
            ExitCode::from(EXIT_TOOL_ERROR)
        }
    }
}
