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
    /// Write a usage guide (guide.md, guide.html, steps.json, one screenshot per step) and
    /// a release note (release-note.md) from Playwright traces. Needs no API key; with
    /// ANTHROPIC_API_KEY set, a model rewrites the text for non-technical readers.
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

    /// The guide's title. Defaults to the test's name when there is one test (a model
    /// writes one when there is a key).
    #[arg(long)]
    pub title: Option<String>,

    /// The pull request's title. Read from the GitHub Actions event ($GITHUB_EVENT_PATH)
    /// when not given.
    #[arg(long, value_name = "TEXT")]
    pub pr_title: Option<String>,

    /// The pull request's description (Markdown). Read from the GitHub Actions event when
    /// not given.
    #[arg(long, value_name = "TEXT", conflicts_with = "pr_body_file")]
    pub pr_body: Option<String>,

    /// A file holding the pull request's description.
    #[arg(long, value_name = "PATH")]
    pub pr_body_file: Option<PathBuf>,

    /// Where the change starts: its commits are `BASE...HEAD`, what HEAD adds since it split
    /// off from BASE. Taken from the pull request event when not given.
    #[arg(long, value_name = "REV")]
    pub base: Option<String>,

    /// Where the change ends.
    #[arg(long, value_name = "REV", default_value = "HEAD", requires = "base")]
    pub head: String,

    /// The model that rewrites the text, used when ANTHROPIC_API_KEY is set. An Anthropic
    /// model id, with or without `anthropic/`.
    #[arg(
        long,
        value_name = "MODEL",
        env = "SHIPCASED_MODEL",
        default_value = crate::model::DEFAULT_MODEL
    )]
    pub model: String,

    /// Don't ask a model even when ANTHROPIC_API_KEY is set: plain text from the trace.
    #[arg(long)]
    pub no_model: bool,

    /// The app's address for readers, e.g. `https://app.example.com`: it replaces the
    /// origin of the addresses the test opened in the guide's text. Without it, a local
    /// address (localhost, 127.0.0.1) is left out: "Open the app.", "Open the **/invoices**
    /// page.". steps.json keeps the recorded address.
    #[arg(long, value_name = "URL")]
    pub base_url: Option<String>,

    /// Where the release note points readers for the guide. Defaults to `guide.html`, next
    /// to it.
    #[arg(long, value_name = "URL", default_value = "guide.html")]
    pub guide_link: String,
}
