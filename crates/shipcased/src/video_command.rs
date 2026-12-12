//! `shipcased video`: traces in, `demo.mp4`, `demo.vtt`, `demo.json` and `poster.jpg` out,
//! narrated through ElevenLabs when `ELEVENLABS_API_KEY` is set. With a guide folder and a
//! model key, the model writes the brisk video's spoken lines (`spoken.rs`).

use std::cell::RefCell;
use std::env;
use std::path::PathBuf;

use assertrust_judge::Ask;
use clap::{Args, ValueEnum};
use shipcased_video::{
    DEFAULT_VOICE, DEFAULT_VOICE_MODEL, ElevenLabs, Narrator, Options, Pace, Writer, default_cache,
    make,
};

use crate::model::{self, ConnectError};
use crate::spoken::ModelWriter;

/// `--pace`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PaceArg {
    /// One short line per section, said over its steps, which play quickly (about half
    /// the length of `steady`).
    Brisk,
    /// Every step said, at a slower pace, with the intro: for training-style viewers.
    Steady,
}

#[derive(Debug, Args)]
pub struct VideoArgs {
    /// A trace zip (`trace: 'on'`), or a Playwright `test-results/` directory: every
    /// `trace*.zip` under it is read, sorted by path.
    #[arg(long, value_name = "PATH")]
    pub trace: PathBuf,

    /// Where to write demo.mp4, demo.vtt, demo.json (when each section and step plays) and
    /// poster.jpg. Created if missing.
    #[arg(long, value_name = "DIR")]
    pub out: PathBuf,

    /// The folder a `shipcased guide` run wrote from the same traces: the video reuses its
    /// title, intro, headings and step sentences (the model's, when it had a key), so the
    /// guide and the video say the same thing.
    #[arg(long, value_name = "DIR")]
    pub guide: Option<PathBuf>,

    /// The video's title. Defaults to the guide's, else the test's name for one test.
    #[arg(long)]
    pub title: Option<String>,

    /// The app's address for viewers, as for `guide`: it replaces the recorded origin in
    /// "Open …" sentences, and a local address is left out without it.
    #[arg(long, value_name = "URL")]
    pub base_url: Option<String>,

    /// The ElevenLabs voice that narrates (a voice id from your ElevenLabs voice library).
    #[arg(long, value_name = "ID", env = "SHIPCASED_VOICE", default_value = DEFAULT_VOICE)]
    pub voice: String,

    /// The ElevenLabs text-to-speech model.
    #[arg(
        long,
        value_name = "MODEL",
        env = "SHIPCASED_VOICE_MODEL",
        default_value = DEFAULT_VOICE_MODEL
    )]
    pub voice_model: String,

    /// Make a silent video with captions even when ELEVENLABS_API_KEY is set.
    #[arg(long)]
    pub no_narration: bool,

    /// Where narration clips are cached, by a hash of their text and voice, so a rerun
    /// costs nothing. Default: the user's cache folder (~/.cache/shipcased/speech).
    #[arg(long, value_name = "DIR", env = "SHIPCASED_SPEECH_CACHE")]
    pub speech_cache: Option<PathBuf>,

    /// How the video is paced and narrated: `brisk` says one short line per section over
    /// its steps; `steady` says every step, more slowly.
    #[arg(long, value_enum, default_value = "brisk", env = "SHIPCASED_PACE")]
    pub pace: PaceArg,

    /// The model that writes the brisk video's spoken lines, one per section, when a guide
    /// folder is given and its key is set (as for `guide`). Without the key, each section
    /// says its title.
    #[arg(
        long,
        value_name = "MODEL",
        env = "SHIPCASED_MODEL",
        default_value = model::DEFAULT_MODEL
    )]
    pub model: String,

    /// Don't ask a model for the spoken lines: each section says its title.
    #[arg(long)]
    pub no_model: bool,

    /// The most characters the narration may have (cached clips included), so a big suite
    /// can't run up the ElevenLabs bill: past it, the rest of the video is silent, with
    /// captions, and a warning says so.
    #[arg(
        long,
        value_name = "N",
        env = "SHIPCASED_MAX_NARRATION_CHARS",
        default_value_t = 5000
    )]
    pub max_narration_chars: usize,

    /// The ffmpeg program that encodes the video.
    #[arg(
        long,
        value_name = "PATH",
        env = "SHIPCASED_FFMPEG",
        default_value = "ffmpeg"
    )]
    pub ffmpeg: PathBuf,
}

pub fn run(args: &VideoArgs) -> Result<(), String> {
    let options = Options {
        trace: args.trace.clone(),
        guide: args.guide.clone(),
        out: args.out.clone(),
        title: args.title.clone(),
        base_url: args.base_url.clone(),
        ffmpeg: args.ffmpeg.clone(),
        pace: match args.pace {
            PaceArg::Brisk => Pace::Brisk,
            PaceArg::Steady => Pace::Steady,
        },
    };
    // Trimmed: a secret pasted with a newline would otherwise be an invalid header.
    let key = env::var("ELEVENLABS_API_KEY")
        .map(|key| key.trim().to_owned())
        .unwrap_or_default();
    let voice = if args.no_narration {
        None
    } else if key.is_empty() {
        eprintln!(
            "shipcased: no ELEVENLABS_API_KEY, so the video is silent, with captions. Set it \
             for a narration (ElevenLabs is a paid API)."
        );
        None
    } else {
        let base_url = env::var("ELEVENLABS_BASE_URL").ok();
        match ElevenLabs::new(&key, &args.voice, &args.voice_model, base_url.as_deref()) {
            Ok(voice) => Some(voice),
            Err(err) => {
                eprintln!("shipcased: warning: no narration: {err}");
                None
            }
        }
    };
    let cache = args.speech_cache.clone().or_else(default_cache);
    let mut narrator = voice.as_ref().map(|voice| {
        let mut narrator = Narrator::new(voice, cache.clone());
        narrator.max_chars = Some(args.max_narration_chars);
        narrator
    });

    let model = writer_model(args);
    let writer = model.as_ref().map(|model| ModelWriter {
        model: model as &dyn Ask,
        cache: cache.clone(),
        usage: RefCell::default(),
    });

    let made = make(
        &options,
        narrator.as_mut(),
        writer.as_ref().map(|writer| writer as &dyn Writer),
    )?;
    for warning in &made.warnings {
        eprintln!("shipcased: warning: {warning}");
    }
    println!(
        "Wrote a {:.0} s video of {} step(s) from {} test(s) in {:.1} s: {}",
        made.duration,
        made.steps,
        made.tests,
        made.render_seconds,
        made.video.display()
    );
    println!(
        "Captions: {}. Timeline: {}. Poster: {}.",
        made.captions.display(),
        made.timeline.display(),
        made.poster.display()
    );
    if made.guide_text {
        println!("The text comes from the guide's steps.json.");
    }
    if let Some(writer) = &writer {
        let cost = writer
            .usage
            .borrow()
            .as_ref()
            .map_or_else(|| "from the cache".to_owned(), crate::guide_command::cost);
        println!(
            "{} of the sections' spoken lines were written by {} ({cost}).",
            made.written_lines, args.model
        );
    }
    println!("{} word(s) said in {:.0} s.", made.words, made.duration);
    match (&narrator, made.narrated) {
        (Some(narrator), true) => println!(
            "Narrated by {}: {} character(s) sent to ElevenLabs, {} clip(s) from the cache{}.",
            narrator.voice_name(),
            narrator.characters_sent,
            narrator.cached,
            cache
                .as_ref()
                .map(|dir| format!(" ({})", dir.display()))
                .unwrap_or_default()
        ),
        _ => println!("No narration: the video is silent, with captions."),
    }
    Ok(())
}

/// The model that writes the spoken lines: only for a brisk video with a guide folder,
/// and only when its key is set (a note says so otherwise).
fn writer_model(args: &VideoArgs) -> Option<assertrust_judge::ModelJudge> {
    if args.no_model || args.guide.is_none() || args.pace != PaceArg::Brisk {
        return None;
    }
    match model::connect(&args.model) {
        Ok(model) => Some(model),
        Err(ConnectError::NoKey(name)) => {
            eprintln!(
                "shipcased: no {name}, so each section of the video says its title. Set it \
                 for spoken lines written by the model."
            );
            None
        }
        Err(err) => {
            eprintln!("shipcased: warning: no model for the spoken lines: {err}");
            None
        }
    }
}
