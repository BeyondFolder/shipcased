//! Renders a few seconds of video from a fixture trace with ffmpeg, and checks the file
//! with ffprobe. Skipped, with a message, when ffmpeg isn't installed.

use std::path::{Path, PathBuf};
use std::process::Command;

use shipcased_video::{Narrator, Options, Pace, Section, Tone, Voice, Writer, make};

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
        pace: Pace::Steady,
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

/// The steady pace: every step said.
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
    let made = make(&options(dir.path()), Some(&mut narrator), None).expect("the video");
    assert!(made.narrated && made.warnings.is_empty(), "{made:?}");
    assert_eq!((made.tests, made.steps), (1, 3));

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
    let made = make(&options(dir.path()), Some(&mut narrator), None).expect("the video");
    assert!(!made.narrated);
    assert!(made.warnings[0].contains("503"), "{:?}", made.warnings);
    assert!(made.video.is_file() && made.captions.is_file());
}

/// A narration over its character budget: the lines that fit are said, the rest of the video
/// is silent with captions, and a warning says so.
#[test]
fn the_narration_stops_at_its_character_budget() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let tone = Tone {
        seconds_per_char: 0.03,
    };
    let mut narrator = Narrator::new(&tone, None);
    narrator.max_chars = Some(60);
    let made = make(&options(dir.path()), Some(&mut narrator), None).expect("the video");
    assert!(made.narrated);
    assert!(
        narrator.characters_sent > 0 && narrator.characters_sent <= 60,
        "{}",
        narrator.characters_sent
    );
    assert!(
        made.warnings[0].contains("longer than 60 characters (--max-narration-chars)"),
        "{:?}",
        made.warnings
    );
    assert!(made.video.is_file());
}

#[test]
fn a_missing_ffmpeg_is_an_error_that_says_so() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = Options {
        ffmpeg: PathBuf::from("/nonexistent/ffmpeg"),
        ..options(dir.path())
    };
    let err = make(&options, None, None).expect_err("no ffmpeg");
    assert!(err.contains("needs ffmpeg"), "{err}");
}

/// The fixture's three steps are three `test.step` sections of one step each.
fn brisk(out: &Path) -> Options {
    Options {
        pace: Pace::Brisk,
        ..options(out)
    }
}

/// Brisk, with no writer: each section says its title, over its steps, and the video is
/// shorter than the steady one.
#[test]
fn a_brisk_video_says_each_section_title() {
    if !have_ffmpeg() {
        return;
    }
    let tone = Tone {
        seconds_per_char: 0.03,
    };
    let length = |options: &Options| {
        let mut narrator = Narrator::new(&tone, None);
        make(options, Some(&mut narrator), None).expect("the video")
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let brisk = length(&brisk(dir.path()));
    assert!(brisk.narrated && brisk.warnings.is_empty(), "{brisk:?}");
    let captions = std::fs::read_to_string(&brisk.captions).expect("the captions");
    insta::assert_snapshot!(captions);
    // demo.json: the same times as the captions, a section per line, a step per scene.
    let written = std::fs::read_to_string(&brisk.timeline).expect("demo.json");
    insta::assert_snapshot!("brisk_demo_json", written);
    let timeline: serde_json::Value = serde_json::from_str(&written).expect("demo.json's JSON");
    assert_eq!(
        timeline["duration"].as_f64(),
        Some(round_ms(brisk.duration))
    );
    let other = tempfile::tempdir().expect("temp dir");
    let steady = length(&options(other.path()));
    assert!(
        brisk.duration < steady.duration * 0.8,
        "{} vs {}",
        brisk.duration,
        steady.duration
    );
}

fn round_ms(seconds: f64) -> f64 {
    (seconds * 1000.0).round() / 1000.0
}

/// Writes a line for each section it is shown, plus `extra`.
struct Lines {
    extra: Vec<(usize, String)>,
    seen: std::cell::RefCell<Vec<Section>>,
}

impl Writer for Lines {
    fn lines(&self, _: &str, sections: &[Section]) -> Result<Vec<(usize, String)>, String> {
        *self.seen.borrow_mut() = sections.to_vec();
        let mut lines: Vec<_> = sections
            .iter()
            .map(|section| (section.key, format!("Line for {}.", section.key)))
            .collect();
        lines.extend(self.extra.clone());
        Ok(lines)
    }
}

#[test]
fn a_writer_s_lines_are_said_by_section_and_one_that_adds_a_section_is_not_used() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let writer = Lines {
        extra: Vec::new(),
        seen: Default::default(),
    };
    let made = make(&brisk(dir.path()), None, Some(&writer)).expect("the video");
    assert_eq!(made.written_lines, 3);
    let sections = writer.seen.borrow().clone();
    let keys: Vec<usize> = sections.iter().map(|section| section.key).collect();
    assert_eq!(keys, [1, 2, 3]);
    assert_eq!(
        sections[1].heading.as_deref(),
        Some("Show only unpaid invoices")
    );
    let captions = std::fs::read_to_string(&made.captions).expect("the captions");
    assert!(captions.contains("Line for 2."), "{captions}");

    let adds = Lines {
        extra: vec![(9, "A section the video doesn't have.".to_owned())],
        seen: Default::default(),
    };
    let made = make(&brisk(dir.path()), None, Some(&adds)).expect("the video");
    assert_eq!(made.written_lines, 0);
    assert!(
        made.warnings[0].contains("isn't in the video"),
        "{:?}",
        made.warnings
    );
    let captions = std::fs::read_to_string(&made.captions).expect("the captions");
    assert!(captions.contains("Show only unpaid invoices"), "{captions}");
    assert!(!captions.contains("Line for"), "{captions}");
}
