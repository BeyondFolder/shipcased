//! Renders a few seconds of video from a fixture trace with ffmpeg, and checks the file
//! with ffprobe. Skipped, with a message, when ffmpeg isn't installed.

use std::path::{Path, PathBuf};
use std::process::Command;

use shipcased_video::{Narrator, Options, Tone, Voice, make};

/// The demo's filter test (four steps), recorded with Playwright 1.66.
fn trace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../shipcased/tests/fixtures/demo-results/\
         invoices-filter-to-see-only-unpaid-invoices-chromium/trace.zip",
    )
}

fn have_ffmpeg() -> bool {
    let found = ["ffmpeg", "ffprobe"].iter().all(|program| {
        Command::new(program)
            .arg("-version")
            .output()
            .is_ok_and(|output| output.status.success())
    });
    if !found {
        eprintln!("skipped: ffmpeg and ffprobe aren't installed");
    }
    found
}

fn options(out: &Path) -> Options {
    Options {
        trace: trace(),
        guide: None,
        out: out.to_owned(),
        title: Some("Find unpaid invoices".to_owned()),
        base_url: None,
        ffmpeg: PathBuf::from("ffmpeg"),
    }
}

fn probe(video: &Path) -> serde_json::Value {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(video)
        .output()
        .expect("run ffprobe");
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).expect("ffprobe's JSON")
}

#[test]
fn a_narrated_video_plays_with_its_captions() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    // A canned voice: a tone, 30 ms per character.
    let tone = Tone {
        seconds_per_char: 0.03,
    };
    let mut narrator = Narrator::new(&tone, None);
    let made = make(&options(dir.path()), Some(&mut narrator)).expect("the video");
    assert!(made.narrated && made.warnings.is_empty(), "{made:?}");
    assert_eq!((made.tests, made.steps), (1, 4));

    let info = probe(&made.video);
    let streams = info["streams"].as_array().expect("streams");
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video")
        .expect("a video stream");
    assert_eq!(video["codec_name"], "h264");
    assert_eq!(video["pix_fmt"], "yuv420p");
    assert_eq!(
        (video["width"].as_u64(), video["height"].as_u64()),
        (Some(1280), Some(720))
    );
    let audio = streams
        .iter()
        .find(|s| s["codec_type"] == "audio")
        .expect("an audio stream");
    assert_eq!(audio["codec_name"], "aac");
    let duration: f64 = info["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse().ok())
        .expect("a duration");
    assert!(
        (duration - made.duration).abs() < 0.1,
        "{duration} vs {}",
        made.duration
    );
    assert!(made.poster.is_file());

    // Each scene's cue lasts its narration plus the pauses around it.
    let captions = std::fs::read_to_string(&made.captions).expect("the captions");
    insta::assert_snapshot!(captions);
}

/// A voice that is down.
struct Down;

impl Voice for Down {
    fn name(&self) -> String {
        "down".to_owned()
    }
    fn speak(&self, _: &str) -> Result<Vec<i16>, String> {
        Err("503 Service Unavailable".to_owned())
    }
}

#[test]
fn a_failing_voice_gives_a_silent_video_with_a_warning() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let mut narrator = Narrator::new(&Down, None);
    let made = make(&options(dir.path()), Some(&mut narrator)).expect("the video");
    assert!(!made.narrated);
    assert!(made.warnings[0].contains("503"), "{:?}", made.warnings);
    assert!(made.video.is_file() && made.captions.is_file());
}

#[test]
fn a_missing_ffmpeg_is_an_error_that_says_so() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = Options {
        ffmpeg: PathBuf::from("/nonexistent/ffmpeg"),
        ..options(dir.path())
    };
    let err = make(&options, None).expect_err("no ffmpeg");
    assert!(err.contains("needs ffmpeg"), "{err}");
}
