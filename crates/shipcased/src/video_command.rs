//! `shipcased video`: traces in, `demo.mp4`, `demo.vtt` and `poster.jpg` out, narrated
//! through ElevenLabs when `ELEVENLABS_API_KEY` is set.

use std::env;
use std::path::PathBuf;

use clap::Args;
use shipcased_video::{
    DEFAULT_VOICE, DEFAULT_VOICE_MODEL, ElevenLabs, Narrator, Options, default_cache, make,
};

#[derive(Debug, Args)]
pub struct VideoArgs {
    /// A trace zip (`trace: 'on'`), or a Playwright `test-results/` directory: every
    /// `trace*.zip` under it is read, sorted by path.
    #[arg(long, value_name = "PATH")]
    pub trace: PathBuf,

    /// Where to write demo.mp4, demo.vtt and poster.jpg. Created if missing.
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
    let mut narrator = voice
        .as_ref()
        .map(|voice| Narrator::new(voice, cache.clone()));

    let made = make(&options, narrator.as_mut())?;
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
        "Captions: {}. Poster: {}.",
        made.captions.display(),
        made.poster.display()
    );
    if made.guide_text {
        println!("The text comes from the guide's steps.json.");
    }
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
