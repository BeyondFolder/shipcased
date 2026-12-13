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
    /// Write a usage guide (guide.md, guide.html, steps.json, one screenshot per step), a
    /// release note (release-note.md) and changes.json from Playwright traces and the code
    /// changes since the last release. A model writes the text: it needs ANTHROPIC_API_KEY,
    /// or --no-model for plain text from the trace alone.
    Guide(GuideArgs),
    /// Make a narrated demo video (demo.mp4, demo.vtt captions, demo.json timings,
    /// poster.jpg) from the same traces, re-paced for a viewer. Needs ffmpeg; with
    /// ELEVENLABS_API_KEY set, ElevenLabs narrates it (a line per section by default),
    /// otherwise the video is silent with captions.
    Video(crate::video_command::VideoArgs),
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

    /// What changed since REV: the commits `REV...HEAD`, what HEAD adds since it split off
    /// from REV. Default: in a pull request, its base; otherwise the newest tag reachable
    /// from HEAD (`git describe --tags --abbrev=0`). `--base` is the same flag.
    #[arg(long, value_name = "REV", alias = "base")]
    pub since: Option<String>,

    /// Where the change ends. Default: the pull request's head in a pull request, else HEAD.
    #[arg(long, value_name = "REV")]
    pub head: Option<String>,

    /// The model that writes the text, as `provider/model` (`anthropic/claude-sonnet-5-5`;
    /// also openai, gemini and ollama, each with its usual key variable). A Claude model id
    /// alone is Anthropic's.
    #[arg(
        long,
        value_name = "MODEL",
        env = "SHIPCASED_MODEL",
        default_value = crate::model::DEFAULT_MODEL
    )]
    pub model: String,

    /// Write the plain text from the trace and the pull request, without a model and without
    /// reading the code changes: no key needed.
    #[arg(long)]
    pub no_model: bool,

    /// End each item of the release note with the commits it comes from: "(commit
    /// 1a2b3c4)". Off by default, so the note can go to customers as written; changes.json
    /// records the commits either way.
    #[arg(long)]
    pub commits: bool,

    /// The app's address for readers, e.g. `https://app.example.com`: it replaces the
    /// origin of the addresses the test opened in the guide's text. Without it, a local
    /// address (localhost, 127.0.0.1) is left out: "Open the app.", "Open the **/invoices**
    /// page.". steps.json keeps the recorded address.
    #[arg(long, value_name = "URL")]
    pub base_url: Option<String>,

    /// The most steps the model is asked to rewrite. Its answer has one sentence per step and
    /// is capped in length, so a bigger guide would pay for an answer that's cut off and
    /// thrown away: above this, the model isn't asked (a warning says so) and the text is
    /// the plain one.
    #[arg(long, value_name = "N", default_value_t = 200)]
    pub max_model_steps: usize,

    /// Where the release note points readers for the guide. Defaults to `guide.html`, next
    /// to it.
    #[arg(long, value_name = "URL", default_value = "guide.html")]
    pub guide_link: String,
}
