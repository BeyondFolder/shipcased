//! The command line (clap derive).

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "shipcased",
    version,
    about = "Turn a Playwright trace into a step-by-step usage guide with annotated screenshots"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Write a usage guide (guide.md, guide.html, steps.json and one screenshot per step)
    /// from Playwright traces. Needs no API key and no network.
    Guide(GuideArgs),
}

#[derive(Debug, Args)]
pub struct GuideArgs {
    /// A trace zip (`trace: 'on'`), or a Playwright `test-results/` directory: every
    /// `trace*.zip` under it is read, sorted by path.
    #[arg(long, value_name = "PATH")]
    pub trace: PathBuf,

    /// Where to write the guide. Created if missing; earlier output in it is replaced.
    #[arg(long, value_name = "DIR")]
    pub out: PathBuf,

    /// The guide's title. Defaults to the test's name when there is one test.
    #[arg(long)]
    pub title: Option<String>,
}
