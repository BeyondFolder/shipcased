//! Turns Playwright traces into a narrated demo video (`docs/architecture.md`, "The
//! video").
//!
//! Raw recordings of a test are fast and jerky, with no pacing and no visible cursor. The
//! video is made from the trace's own screencast frames, re-paced for a viewer: per step,
//! the page before the action, a cursor moving to the recorded click point, the camera
//! zooming towards the target, the click or the typing marked, then the result; a caption
//! with the step's sentence, and a narration when there is a voice. By default
//! ([`Pace::Brisk`]) the narration is one short line per section, said over that section's
//! steps, which play quickly; [`Pace::Steady`] says every step, at the earlier pace. Scenes
//! last at least as long as what is said over them, and long waits are cut.
//!
//! [`make`] writes `demo.mp4` (H.264 and AAC, 1280×720), `demo.vtt` (captions),
//! `demo.json` (when each section and step plays, [`Timed`]) and `poster.jpg`. Frames are
//! drawn here and piped to `ffmpeg`, which must be installed.

mod draw;
mod encode;
mod guide;
mod lines;
mod speech;
mod timeline;

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, RgbImage};
use shipcased_trace::{
    ActionKind, Passing, Point, Rect, Run, Step, heading, key_label, passing_runs,
};

use crate::draw::{ACCENT, Kit, Page, SLOT, Typing};
use crate::timeline::{Beat, FPS, Said, Scene, Shot, Size, Timing, ease};

pub use crate::encode::check_ffmpeg;
pub use crate::guide::plain;
pub use crate::lines::{MAX_WORDS, Section, Writer};
pub use crate::speech::{
    DEFAULT_VOICE, DEFAULT_VOICE_MODEL, ElevenLabs, Narrator, SAMPLE_RATE, Tone, Voice,
    default_cache, write_cached,
};

/// What to make the video from, and where to write it.
#[derive(Debug, Clone)]
pub struct Options {
    /// A trace zip, or a `test-results/` directory of them.
    pub trace: PathBuf,
    /// A folder a `shipcased guide` run wrote: its `steps.json` gives the text.
    pub guide: Option<PathBuf>,
    /// Where `demo.mp4`, `demo.vtt`, `demo.json` and `poster.jpg` go.
    pub out: PathBuf,
    pub title: Option<String>,
    /// Replaces the recorded origin in "Open …" sentences, as in the guide.
    pub base_url: Option<String>,
    /// The ffmpeg program.
    pub ffmpeg: PathBuf,
    pub pace: Pace,
}

/// How the video is paced and narrated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pace {
    /// One short line per section, said over its steps, which play quickly; short cards.
    #[default]
    Brisk,
    /// Every step said, at a slower pace, with the intro on the title card: for
    /// training-style viewers.
    Steady,
}

impl Pace {
    fn timing(self) -> &'static Timing {
        match self {
            Pace::Brisk => &timeline::BRISK,
            Pace::Steady => &timeline::STEADY,
        }
    }

    /// The least time the title, test and end cards stay.
    fn cards(self) -> (f64, f64, f64) {
        match self {
            Pace::Brisk => (1.6, 1.2, 1.5),
            Pace::Steady => (3.0, 2.0, 3.0),
        }
    }

    /// How long a line takes to read, when it isn't said.
    fn reading_time(self, text: &str) -> f64 {
        let chars = text.chars().count() as f64;
        match (self, chars) {
            (_, 0.0) => 0.0,
            (Pace::Brisk, _) => 0.4 + chars / 18.0,
            (Pace::Steady, _) => 0.6 + chars / 15.0,
        }
    }

    /// The least time a step's caption stays on screen when the step isn't said on its
    /// own (a brisk section's line covers it).
    fn caption_time(self, text: &str) -> f64 {
        match self {
            Pace::Brisk => 0.3 + text.chars().count() as f64 / 40.0,
            Pace::Steady => 0.0,
        }
    }
}

/// What [`make`] wrote.
#[derive(Debug)]
pub struct Made {
    pub video: PathBuf,
    pub captions: PathBuf,
    pub poster: PathBuf,
    /// `demo.json`: when each section and step plays ([`Timed`]).
    pub timeline: PathBuf,
    /// Seconds.
    pub duration: f64,
    pub tests: usize,
    pub steps: usize,
    /// Whether the video has a narration (false: silent, with captions).
    pub narrated: bool,
    /// Whether the text came from the guide's `steps.json`.
    pub guide_text: bool,
    /// Words said (or, silent, captioned as said).
    pub words: usize,
    /// Sections whose line the writer wrote (the rest say their title).
    pub written_lines: usize,
    /// Seconds spent drawing and encoding.
    pub render_seconds: f64,
    pub warnings: Vec<String>,
}

/// One test's run and its steps.
struct Test {
    run: Run,
    steps: Vec<Step>,
    label: String,
}

/// What a scene shows, with its pictures and text.
enum Look {
    Title {
        title: String,
        intro: String,
    },
    Test {
        label: String,
        heading: String,
        backdrop: Option<usize>,
    },
    Step {
        before: usize,
        after: usize,
        section: Option<String>,
        counter: String,
        key: Option<String>,
        anchor: Option<Rect>,
        /// A typed field: its inside, where the typed text ends, and its colour.
        typing: Option<(Rect, f64, [u8; 3])>,
    },
    End {
        title: String,
        summary: String,
    },
}

/// A scene before timing: how it moves, what it shows, its text.
struct Part {
    shot: Shot,
    look: Look,
    /// A card's text, or a step's sentence (its caption); empty for none.
    text: String,
}

/// A section's steps, as parts.
struct Group {
    /// The part of its first step.
    first: usize,
    count: usize,
    /// Its test's index in the video, from 0.
    test: usize,
    section: Section,
}

/// What [`plan`] makes.
struct Plan {
    title: String,
    parts: Vec<Part>,
    groups: Vec<Group>,
}

/// What is said (and captioned in `demo.vtt`) over some scenes.
struct Line {
    first: usize,
    count: usize,
    text: String,
}

/// Makes the video. With a `narrator`, the lines are spoken; without one, or when the voice
/// fails (a warning), the video is silent, with captions, paced for reading. A `writer`
/// writes a brisk video's section lines, checked as `lines.rs` says; without one, each
/// section says its title.
pub fn make(
    options: &Options,
    narrator: Option<&mut Narrator>,
    writer: Option<&dyn Writer>,
) -> Result<Made, String> {
    check_ffmpeg(&options.ffmpeg)?;
    let mut warnings = Vec::new();
    let timing = options.pace.timing();
    let tests = read_tests(options, &mut warnings)?;

    let written = options.guide.as_deref().and_then(|dir| {
        let steps: Vec<&[Step]> = tests.iter().map(|test| test.steps.as_slice()).collect();
        guide::read(dir, &steps)
            .map_err(|err| warnings.push(err))
            .ok()
    });

    let mut pictures = Pictures::default();
    let Plan {
        title,
        parts,
        groups,
    } = plan(
        options,
        &tests,
        written.as_ref(),
        &mut pictures,
        &mut warnings,
    )?;
    let (lines, written_lines) = say(options.pace, &title, &parts, &groups, writer, &mut warnings);

    // The narration, or none.
    let mut clips: Vec<Vec<i16>> = vec![Vec::new(); lines.len()];
    let narrated = match narrator {
        Some(narrator) => {
            let mut failed = None;
            let mut chars = 0;
            for (line, clip) in lines.iter().zip(clips.iter_mut()) {
                let text = spoken(&line.text);
                chars += text.chars().count();
                if let Some(max) = narrator.max_chars.filter(|max| chars > *max) {
                    warnings.push(format!(
                        "the narration would be longer than {max} characters \
                         (--max-narration-chars), so the video is silent, with captions, from \
                         “{}” on",
                        line.text
                    ));
                    break;
                }
                match narrator.speak(&text) {
                    Ok(speech) => *clip = trim_silence(speech),
                    Err(err) => {
                        failed = Some(err);
                        break;
                    }
                }
            }
            if let Some(err) = &failed {
                warnings.push(format!(
                    "the narration failed, so the video is silent, with captions: {err}"
                ));
                clips.iter_mut().for_each(Vec::clear);
            }
            failed.is_none()
        }
        None => false,
    };
    let said: Vec<Said> = lines
        .iter()
        .zip(&clips)
        .map(|(line, clip)| Said {
            first: line.first,
            count: line.count,
            // A line past the narration's budget has no clip: it is read, not said.
            seconds: if narrated && !clip.is_empty() {
                clip.len() as f64 / f64::from(SAMPLE_RATE)
            } else {
                options.pace.reading_time(&line.text)
            },
        })
        .collect();
    let shots: Vec<Shot> = parts.iter().map(|part| part.shot.clone()).collect();
    let scenes = timeline::build(&shots, &said, timing);
    let duration = scenes
        .last()
        .map_or(0.0, |scene| scene.start + scene.duration);

    std::fs::create_dir_all(&options.out)
        .map_err(|err| format!("couldn't create {}: {err}", options.out.display()))?;
    let video = options.out.join("demo.mp4");
    let captions = options.out.join("demo.vtt");
    let poster = options.out.join("poster.jpg");

    // The audio track: each clip where its scene's narration starts; silence elsewhere.
    let mut audio = vec![0i16; (duration * f64::from(SAMPLE_RATE)).round() as usize];
    if narrated {
        for (line, clip) in lines.iter().zip(&clips) {
            let Some(at) = scenes[line.first].speech_at else {
                continue;
            };
            let start = (at * f64::from(SAMPLE_RATE)).round() as usize;
            for (slot, sample) in audio.iter_mut().skip(start).zip(clip) {
                *slot = *sample;
            }
        }
    }
    let cues: Vec<(f64, f64, String)> = lines
        .iter()
        .map(|line| {
            let last = &scenes[line.first + line.count - 1];
            (
                scenes[line.first].start,
                last.start + last.duration,
                line.text.clone(),
            )
        })
        .collect();
    write(&captions, encode::vtt(&cues).as_bytes())?;
    let timeline_file = options.out.join("demo.json");
    let timed = timed(duration, &scenes, &parts, &groups, &lines);
    let json = serde_json::to_string_pretty(&timed).map_err(|err| err.to_string())?;
    write(&timeline_file, format!("{json}\n").as_bytes())?;

    let started = Instant::now();
    let wav = options.out.join(".demo-narration.wav");
    write(&wav, &encode::wav(&audio))?;
    let rendered = render(options, &scenes, &parts, &pictures, &wav, &video, &poster);
    let _ = std::fs::remove_file(&wav);
    rendered?;

    Ok(Made {
        video,
        captions,
        poster,
        timeline: timeline_file,
        duration,
        tests: tests.len(),
        steps: tests.iter().map(|test| test.steps.len()).sum(),
        narrated,
        guide_text: written.is_some(),
        words: lines
            .iter()
            .map(|line| spoken(&line.text).split_whitespace().count())
            .sum(),
        written_lines,
        render_seconds: started.elapsed().as_secs_f64(),
        warnings,
    })
}

/// A clip without the silence a voice leaves before and after the words (ElevenLabs': about
/// a quarter of a second each side), keeping 60 ms: the pauses between lines are the
/// timeline's.
fn trim_silence(clip: Vec<i16>) -> Vec<i16> {
    const QUIET: i16 = 330; // about -40 dBFS
    let keep = (0.06 * f64::from(SAMPLE_RATE)) as usize;
    let loud = |sample: &i16| sample.unsigned_abs() > QUIET.unsigned_abs();
    let Some(first) = clip.iter().position(loud) else {
        return clip;
    };
    let last = clip.iter().rposition(loud).unwrap_or(first);
    clip[first.saturating_sub(keep)..(last + keep + 1).min(clip.len())].to_vec()
}

/// A caption as it is said: symbols standing alone as a label's icon ("+ New invoice", "×
/// Close", "Next →") are left out, as a voice reads them as words ("plus New invoice"). The
/// captions keep them. A symbol that is part of a word or number ("+33 6 …") stays.
fn spoken(text: &str) -> String {
    const ICONS: [char; 18] = [
        '+', '×', '✕', '✖', '→', '←', '↑', '↓', '•', '·', '⏎', '↵', '⌘', '✓', '✔', '★', '☆', '#',
    ];
    text.split(' ')
        .filter(|word| word.is_empty() || !word.chars().all(|c| ICONS.contains(&c)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// What is said, in order, and how many sections' lines the writer wrote. Steady: every
/// card and step its own text. Brisk: the cards, then per section the writer's line, else
/// its title, else (an untitled run of steps) each step's sentence.
fn say(
    pace: Pace,
    title: &str,
    parts: &[Part],
    groups: &[Group],
    writer: Option<&dyn Writer>,
    warnings: &mut Vec<String>,
) -> (Vec<Line>, usize) {
    let own = |first: usize| Line {
        first,
        count: 1,
        text: parts[first].text.clone(),
    };
    let mut lines: Vec<Line> = match pace {
        Pace::Steady => (0..parts.len()).map(own).collect(),
        Pace::Brisk => (0..parts.len())
            .filter(|&i| !matches!(parts[i].look, Look::Step { .. }))
            .map(own)
            .collect(),
    };
    let mut written = 0;
    if pace == Pace::Brisk {
        let sections: Vec<Section> = groups.iter().map(|group| group.section.clone()).collect();
        let checked = match writer.map(|writer| writer.lines(title, &sections)) {
            Some(Ok(answer)) => lines::check(&sections, answer, warnings),
            Some(Err(err)) => {
                warnings.push(format!(
                    "the model didn't write the spoken lines, so each section says its title: \
                     {err}"
                ));
                vec![None; groups.len()]
            }
            None => vec![None; groups.len()],
        };
        for (group, line) in groups.iter().zip(checked) {
            written += usize::from(line.is_some());
            match line.or_else(|| group.section.heading.clone()) {
                Some(text) => lines.push(Line {
                    first: group.first,
                    count: group.count,
                    text,
                }),
                None => lines.extend((group.first..group.first + group.count).map(own)),
            }
        }
        lines.sort_by_key(|line| line.first);
    }
    lines.retain(|line| !line.text.is_empty());
    (lines, written)
}

/// `demo.json`: when each section and step plays, from the timeline the video is drawn
/// from, so a page can follow the video (mark the step playing, seek to one). Times are
/// seconds from the video's start, to the millisecond.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Timed {
    pub schema_version: u32,
    /// The video's length.
    pub duration: f64,
    pub tests: Vec<TimedTest>,
    pub sections: Vec<TimedSection>,
    pub steps: Vec<TimedStep>,
}

/// A test: from its card (with two tests or more) to its last step's end.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TimedTest {
    /// Its heading, as its card says it.
    pub heading: String,
    pub start: f64,
    pub end: f64,
}

/// A section: a `test.step`, or a run of untitled steps.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TimedSection {
    /// Its test's index in the video, from 0.
    pub test: usize,
    /// Its heading (the guide's, else the `test.step` title); `None` for an untitled run.
    pub title: Option<String>,
    /// From the start of its first step's scene to the end of its last one's.
    pub start: f64,
    pub end: f64,
    /// The line said (silent: captioned) over the whole section, when there is one; at
    /// the steady pace, only a one-step section's.
    pub line: Option<String>,
}

/// A step's scene.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TimedStep {
    /// Its number in the guide's `steps.json`: 1 for the first step, counted across tests.
    pub number: usize,
    pub test: usize,
    /// Its section's index in `sections`.
    pub section: usize,
    pub start: f64,
    pub end: f64,
    /// The sentence the caption bar shows.
    pub caption: String,
}

/// The sections' and steps' times, from the scenes the video is drawn from.
fn timed(
    duration: f64,
    scenes: &[Scene],
    parts: &[Part],
    groups: &[Group],
    lines: &[Line],
) -> Timed {
    let ms = |seconds: f64| (seconds * 1000.0).round() / 1000.0;
    let end = |scene: &Scene| ms(scene.start + scene.duration);
    let mut steps = Vec::new();
    let mut tests: Vec<TimedTest> = Vec::new();
    let sections = groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let span = group.first..group.first + group.count;
            if tests.len() == group.test {
                let card = group
                    .first
                    .checked_sub(1)
                    .filter(|&card| matches!(parts[card].look, Look::Test { .. }));
                tests.push(TimedTest {
                    heading: group.section.test.clone(),
                    start: ms(scenes[card.unwrap_or(group.first)].start),
                    end: 0.0,
                });
            }
            if let Some(test) = tests.last_mut() {
                test.end = end(&scenes[span.end - 1]);
            }
            for (k, part) in span.clone().enumerate() {
                steps.push(TimedStep {
                    number: group.section.key + k,
                    test: group.test,
                    section: index,
                    start: ms(scenes[part].start),
                    end: end(&scenes[part]),
                    caption: parts[part].text.clone(),
                });
            }
            TimedSection {
                test: group.test,
                title: group.section.heading.clone(),
                start: ms(scenes[span.start].start),
                end: end(&scenes[span.end - 1]),
                line: lines
                    .iter()
                    .find(|line| line.first == group.first && line.count == group.count)
                    .map(|line| line.text.clone()),
            }
        })
        .collect();
    Timed {
        schema_version: 1,
        duration: ms(duration),
        tests,
        sections,
        steps,
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|err| format!("couldn't write {}: {err}", path.display()))
}

/// The passing tests' runs and steps, read as `shipcased guide` reads them (the same
/// function), so the guide's text matches.
fn read_tests(options: &Options, warnings: &mut Vec<String>) -> Result<Vec<Test>, String> {
    let tests: Vec<Test> = passing_runs(&options.trace, options.base_url.as_deref(), warnings)?
        .into_iter()
        .map(|Passing { run, steps, label }| Test { run, steps, label })
        .collect();
    if tests.is_empty() {
        return Err(format!(
            "no passing test to make a video from:\n{}",
            warnings.join("\n")
        ));
    }
    Ok(tests)
}

/// The pictures the steps show, shared by the steps that show them. Kept as recorded (JPEG
/// or PNG bytes) and decoded when drawn, a few at a time: a long suite has a thousand
/// pictures, 2.7 MB each once decoded at 1280×720.
#[derive(Default)]
struct Pictures {
    /// Each picture's bytes; `None` for the empty page shown when a step has none.
    encoded: Vec<Option<Vec<u8>>>,
    /// By test and frame index; `None` for a blank or unreadable frame.
    index: HashMap<(usize, usize), Option<usize>>,
    /// The pictures decoded last, newest last: a scene draws two, the next often one of them.
    decoded: RefCell<Vec<(usize, Rc<RgbImage>)>>,
}

impl Pictures {
    /// How many decoded pictures are kept.
    const KEEP: usize = 4;

    /// Adds a picture: `None` for the empty page.
    fn add(&mut self, bytes: Option<Vec<u8>>) -> usize {
        self.encoded.push(bytes);
        self.encoded.len() - 1
    }

    /// Picture `i`, decoded.
    fn get(&self, i: usize) -> Rc<RgbImage> {
        let mut decoded = self.decoded.borrow_mut();
        if let Some(at) = decoded.iter().position(|(j, _)| *j == i) {
            let found = decoded.remove(at);
            decoded.push(found);
        } else {
            let image = self.encoded[i]
                .as_deref()
                .and_then(decode)
                .unwrap_or_else(empty_page);
            if decoded.len() == Self::KEEP {
                decoded.remove(0);
            }
            decoded.push((i, Rc::new(image)));
        }
        Rc::clone(&decoded.last().expect("just added").1)
    }
}

/// The scenes: a title card, a card per test (when there are several), a scene per step,
/// and an end card; and the steps' sections.
fn plan(
    options: &Options,
    tests: &[Test],
    written: Option<&guide::Written>,
    pictures: &mut Pictures,
    warnings: &mut Vec<String>,
) -> Result<Plan, String> {
    let pace = options.pace;
    let (title_card, test_card, end_card) = pace.cards();
    let title = options
        .title
        .clone()
        .or_else(|| written.map(|written| written.title.clone()))
        .unwrap_or_else(|| match tests {
            [only] => test_heading(&only.run),
            _ => "Usage guide".to_owned(),
        });
    // Brisk: straight to the point, the title alone.
    let intro = written
        .and_then(|written| written.intro.as_deref())
        .filter(|_| pace == Pace::Steady)
        .map(opening)
        .unwrap_or_default();
    let mut groups = Vec::new();
    let mut number = 0;
    let mut parts = vec![Part {
        shot: Shot::Card { min: title_card },
        look: Look::Title {
            title: title.clone(),
            intro: intro.clone(),
        },
        text: sentence_join(&title, &intro),
    }];

    for (t, test) in tests.iter().enumerate() {
        let written = written.map(|written| &written.tests[t]);
        let mut frames = test.run.frame_reader().map_err(|err| err.to_string())?;
        let mut picture = |frame: Option<usize>, pictures: &mut Pictures| -> Option<usize> {
            let frame = frame?;
            if let Some(&known) = pictures.index.get(&(t, frame)) {
                return known;
            }
            let found = frames
                .image(&test.run.frames[frame])
                .filter(|bytes| decode(bytes).is_some())
                .map(|bytes| pictures.add(Some(bytes)));
            pictures.index.insert((t, frame), found);
            found
        };

        let heading = written.map_or_else(|| test_heading(&test.run), |w| w.heading.clone());
        let first_picture = test
            .steps
            .iter()
            .find_map(|step| picture(step.frame_after.or(step.frame_before), pictures));
        if tests.len() > 1 {
            parts.push(Part {
                shot: Shot::Card { min: test_card },
                look: Look::Test {
                    label: format!("Part {} of {}", t + 1, tests.len()),
                    heading: heading.clone(),
                    backdrop: first_picture,
                },
                text: heading.clone(),
            });
        }
        if first_picture.is_none() {
            warnings.push(format!(
                "{} has no screenshots, so its steps show an empty page",
                test.label
            ));
        }

        let first_part = parts.len();
        groups.extend(
            sections(
                &test
                    .steps
                    .iter()
                    .map(|step| step.group.as_slice())
                    .collect::<Vec<_>>(),
            )
            .into_iter()
            .map(|(start, count, titled)| Group {
                first: first_part + start,
                count,
                test: t,
                section: Section {
                    key: number + start + 1,
                    test: heading.clone(),
                    heading: titled
                        .then(|| {
                            written
                                .and_then(|w| w.sections.get(&start))
                                .cloned()
                                .unwrap_or_else(|| test.steps[start].group.join(" › "))
                        })
                        .filter(|heading| !heading.is_empty()),
                    steps: (start..start + count)
                        .map(|i| {
                            written
                                .map_or_else(|| plain(&test.steps[i].text), |w| w.steps[i].clone())
                        })
                        .collect(),
                    checks: test.steps[start..start + count]
                        .iter()
                        .flat_map(|step| step.expectations.iter().map(|line| plain(line)))
                        .collect(),
                    words: lines::budget(count),
                    recorded: recorded(&test.run, &test.steps[start..start + count]),
                },
            }),
        );
        number += test.steps.len();

        let mut last: Option<usize> = None;
        for (i, step) in test.steps.iter().enumerate() {
            let navigation = matches!(step.action, ActionKind::Navigate | ActionKind::GoBack);
            let mut after = picture(step.frame_after, pictures);
            // A page opened that was still blank when the next step began: the first frame
            // after that shows it, as the guide does, rather than an empty page.
            if navigation && after.is_none() {
                after = step
                    .frames
                    .iter()
                    .find_map(|&frame| picture(Some(frame), pictures));
            }
            let before = if navigation {
                None
            } else {
                picture(step.frame_before, pictures)
            };
            let (before, after) = match (before, after) {
                (Some(before), Some(after)) => (before, after),
                (Some(one), None) | (None, Some(one)) => (one, one),
                (None, None) => {
                    let one = last.unwrap_or_else(|| pictures.add(None));
                    (one, one)
                }
            };
            last = Some(after);

            let (before_image, after_image) = (pictures.get(before), pictures.get(after));
            let image = &before_image;
            let size = Size {
                width: f64::from(image.width()),
                height: f64::from(image.height()),
            };
            // Points and boxes are in CSS pixels of the viewport the frame was recorded at.
            let css_width = step
                .frame_before
                .or(step.frame_after)
                .map(|frame| test.run.frames[frame].width)
                .filter(|width| *width > 0.0)
                .unwrap_or(size.width);
            let scale = size.width / css_width;
            let target = step.bbox.map(|rect| Rect {
                x: rect.x * scale,
                y: rect.y * scale,
                width: rect.width * scale,
                height: rect.height * scale,
            });
            let point = step.point.map(|p| Point {
                x: p.x * scale,
                y: p.y * scale,
            });
            let typed = match step.action {
                ActionKind::Fill | ActionKind::Type => step
                    .value
                    .as_deref()
                    .map_or(8, |value| value.chars().count()),
                _ => 0,
            };
            // A field typed into whose after picture is unchanged was painted late (the
            // screencast lagged): it would show the old text being typed. Like the guide, the
            // step then shows only the page from before, with nothing typed into it.
            let after = match target {
                Some(target)
                    if typed > 0
                        && before != after
                        && !changed_inside(&before_image, &after_image, target) =>
                {
                    before
                }
                _ => after,
            };
            let changed = (before != after)
                .then(|| changed(&before_image, &after_image))
                .flatten();
            let sentence = written.map_or_else(|| plain(&step.text), |w| w.steps[i].clone());
            let section = written
                .and_then(|w| w.sections.get(&section_start(&test.steps, i)))
                .cloned()
                .or_else(|| (!step.group.is_empty()).then(|| step.group.join(" › ")));
            parts.push(Part {
                shot: Shot::Step(Beat {
                    kind: step.action,
                    size,
                    target,
                    point,
                    changed,
                    typed,
                    read: pace.caption_time(&sentence),
                }),
                look: Look::Step {
                    before,
                    after,
                    section,
                    counter: format!("Step {} of {}", i + 1, test.steps.len()),
                    key: (step.action == ActionKind::Press)
                        .then(|| step.value.as_deref().map(key_label))
                        .flatten(),
                    anchor: target,
                    typing: target
                        .filter(|_| typed > 0 && before != after)
                        .and_then(|box_| typed_field(&after_image, box_)),
                },
                text: sentence,
            });
        }
    }

    let steps: usize = tests.iter().map(|test| test.steps.len()).sum();
    let summary = match tests.len() {
        1 => format!("{steps} steps, from the app's end-to-end test"),
        n => format!("{n} tests, {steps} steps, from the app's end-to-end tests"),
    };
    parts.push(Part {
        shot: Shot::Card { min: end_card },
        look: Look::End {
            title: title.clone(),
            summary,
        },
        text: String::new(),
    });
    Ok(Plan {
        title,
        parts,
        groups,
    })
}

/// A test's sections: its `test.step`s (consecutive steps of the same group), and in what
/// no `test.step` covers, runs of up to three steps. `(first step, steps, titled)`.
/// `groups` are the steps' `test.step` titles.
fn sections(groups: &[&[String]]) -> Vec<(usize, usize, bool)> {
    const RUN: usize = 3;
    let mut out = Vec::new();
    let mut start = 0;
    while start < groups.len() {
        let mut end = start + 1;
        while end < groups.len() && groups[end] == groups[start] {
            end += 1;
        }
        if groups[start].is_empty() {
            // Even runs: 7 steps are 3, 2 and 2, not 3, 3 and 1.
            let runs = (end - start).div_ceil(RUN);
            let mut at = start;
            for k in 0..runs {
                let count = (end - at) / (runs - k) + usize::from((end - at) % (runs - k) > 0);
                out.push((at, count, false));
                at += count;
            }
        } else {
            out.push((start, end - start, true));
        }
        start = end;
    }
    out
}

/// A section as the trace recorded it (see [`Section::recorded`]): its test's name, its
/// `test.step` titles, and its steps' plain sentences and checks, one per line.
fn recorded(run: &Run, steps: &[Step]) -> String {
    let mut out = test_heading(run);
    if let Some(step) = steps.first() {
        out.push('\n');
        out.push_str(&step.group.join(" › "));
    }
    for step in steps {
        out.push('\n');
        out.push_str(&step.text);
        for check in &step.expectations {
            out.push_str("\n  ");
            out.push_str(check);
        }
    }
    out
}

/// The index of the first step of the section step `i` is in.
fn section_start(steps: &[Step], i: usize) -> usize {
    let mut start = i;
    while start > 0 && steps[start - 1].group == steps[i].group {
        start -= 1;
    }
    start
}

fn test_heading(run: &Run) -> String {
    heading(
        run.test.as_ref(),
        run.title.as_deref().unwrap_or("Untitled test"),
    )
}

/// The intro's first sentences, up to about 120 characters (at least one sentence): the
/// title card is said, not read, and a long one holds the video up. The rest of a model's
/// intro usually lists what the steps then show.
fn opening(intro: &str) -> String {
    const ENOUGH: usize = 120;
    let mut out = String::new();
    let mut rest = intro.trim();
    while !rest.is_empty() {
        let end = rest
            .match_indices(['.', '!', '?'])
            .map(|(i, _)| i + 1)
            .find(|&i| rest[i..].is_empty() || rest[i..].starts_with(char::is_whitespace))
            .unwrap_or(rest.len());
        let sentence = &rest[..end];
        if !out.is_empty() && out.chars().count() + sentence.chars().count() > ENOUGH {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(sentence);
        rest = rest[end..].trim_start();
    }
    out
}

/// "Title. Intro", without doubling the title's own full stop.
fn sentence_join(title: &str, intro: &str) -> String {
    if intro.is_empty() {
        return title.to_owned();
    }
    let stop = if title.ends_with(['.', '!', '?', ':']) {
        ""
    } else {
        "."
    };
    format!("{title}{stop} {intro}")
}

/// A frame's image, decoded, or `None` when it can't be decoded or is blank: one flat
/// colour, as a page shows before it paints. The guide skips the same frames.
pub fn decode_frame(bytes: &[u8]) -> Option<DynamicImage> {
    let image = image::load_from_memory(bytes).ok()?;
    let (mut low, mut high) = (u8::MAX, u8::MIN);
    for pixel in image.to_luma8().pixels().step_by(97) {
        low = low.min(pixel.0[0]);
        high = high.max(pixel.0[0]);
    }
    (high.saturating_sub(low) >= 12).then_some(image)
}

/// [`decode_frame`], as RGB.
fn decode(bytes: &[u8]) -> Option<RgbImage> {
    decode_frame(bytes).map(DynamicImage::into_rgb8)
}

/// A pixel's brightness, 0 to 255.
fn luma(p: &image::Rgb<u8>) -> u32 {
    (u32::from(p.0[0]) * 3 + u32::from(p.0[1]) * 6 + u32::from(p.0[2])) / 10
}

/// A placeholder for a step with no screenshot.
fn empty_page() -> RgbImage {
    RgbImage::from_pixel(1280, 720, image::Rgb([236, 238, 242]))
}

/// The part of the page that changed between two pictures of the same size: the box
/// around the pixels whose brightness differs clearly (JPEG noise doesn't), or `None`
/// when almost nothing changed.
fn changed(before: &RgbImage, after: &RgbImage) -> Option<Rect> {
    if before.dimensions() != after.dimensions() {
        return None;
    }
    const STEP: u32 = 3;
    let (width, height) = before.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    let mut count = 0;
    for y in (0..height).step_by(STEP as usize) {
        for x in (0..width).step_by(STEP as usize) {
            if luma(before.get_pixel(x, y)).abs_diff(luma(after.get_pixel(x, y))) > 32 {
                count += 1;
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    (count >= 12).then(|| Rect {
        x: f64::from(x0),
        y: f64::from(y0),
        width: f64::from(x1 - x0 + STEP),
        height: f64::from(y1 - y0 + STEP),
    })
}

/// Whether some pixels inside `target` differ clearly between the two pictures.
fn changed_inside(before: &RgbImage, after: &RgbImage, target: Rect) -> bool {
    if before.dimensions() != after.dimensions() {
        return true;
    }
    let x0 = target.x.max(0.0) as u32;
    let y0 = target.y.max(0.0) as u32;
    let x1 = ((target.x + target.width).max(0.0) as u32).min(before.width());
    let y1 = ((target.y + target.height).max(0.0) as u32).min(before.height());
    let mut count = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if luma(before.get_pixel(x, y)).abs_diff(luma(after.get_pixel(x, y))) > 32 {
                count += 1;
                if count >= 4 {
                    return true;
                }
            }
        }
    }
    false
}

/// Where typing shows in a field's box, in the after picture: the box's inside, the x
/// where the typed text ends (the last column of the first run of "ink", so an icon at the
/// far end, like a clear button, isn't part of it), and the field's colour.
fn typed_field(after: &RgbImage, target: Rect) -> Option<(Rect, f64, [u8; 3])> {
    let inset = (target.height * 0.15).max(3.0);
    let x0 = (target.x + inset).max(0.0).ceil() as u32;
    let y0 = (target.y + inset).max(0.0).ceil() as u32;
    let x1 = ((target.x + target.width - inset).floor() as u32).min(after.width());
    let y1 = ((target.y + target.height - inset).floor() as u32).min(after.height());
    if x1 <= x0 + 2 || y1 <= y0 + 2 {
        return None;
    }
    let fill = after.get_pixel(x1 - 2, (y0 + y1) / 2).0;
    let differs = |p: &image::Rgb<u8>| {
        p.0.iter()
            .zip(fill)
            .map(|(a, b)| u32::from(a.abs_diff(b)))
            .sum::<u32>()
            > 90
    };
    let gap = (f64::from(y1 - y0) * 1.5) as u32;
    let mut ink = None;
    for x in x0..x1 {
        if (y0..y1).any(|y| differs(after.get_pixel(x, y))) {
            ink = Some(x + 1);
        } else if ink.is_some_and(|end| x > end + gap) {
            break;
        }
    }
    let field = Rect {
        x: f64::from(x0),
        y: f64::from(y0),
        width: f64::from(x1 - x0),
        height: f64::from(y1 - y0),
    };
    ink.map(|ink| (field, f64::from(ink), fill))
}

/// Draws every frame and pipes it to ffmpeg; writes the poster.
fn render(
    options: &Options,
    scenes: &[Scene],
    parts: &[Part],
    pictures: &Pictures,
    wav: &Path,
    video: &Path,
    poster: &Path,
) -> Result<(), String> {
    let kit = Kit::new();
    let timing = options.pace.timing();
    let backdrop = (!pictures.encoded.is_empty()).then(|| pictures.get(0));
    let backdrop = backdrop.as_deref();
    let mut encoder = encode::Encoder::start(&options.ffmpeg, wav, video)?;
    let mut previous: Option<RgbImage> = None;
    let mut fade = RgbImage::new(draw::WIDTH, draw::HEIGHT);
    for (scene, part) in scenes.iter().zip(parts) {
        let card = match &part.look {
            Look::Title { title, intro } => Some(kit.title_card(backdrop, title, intro)),
            Look::Test {
                label,
                heading,
                backdrop,
            } => Some(kit.test_card(backdrop.map(|i| pictures.get(i)).as_deref(), label, heading)),
            Look::End { title, summary } => Some(kit.end_card(backdrop, title, summary)),
            Look::Step { .. } => None,
        };
        if matches!(part.look, Look::Title { .. })
            && let Some(card) = &card
        {
            write(poster, &jpeg(card)?)?;
        }
        let bar = match &part.look {
            Look::Step {
                section, counter, ..
            } => Some(kit.caption(section.as_deref(), counter, &part.text)),
            _ => None,
        };

        let mut frame = card.clone().unwrap_or_else(|| kit.stage().clone());
        let count = (scene.duration * f64::from(FPS)).round() as u32;
        for f in 0..count {
            let t = f64::from(f) / f64::from(FPS);
            // A settled frame is the one before it.
            let settled = f > 0 && t - 1.0 / f64::from(FPS) >= scene.settle;
            if !settled && let (Some(motion), Some(bar)) = (&scene.motion, &bar) {
                step_frame(
                    &kit, &mut frame, motion, &part.look, bar, pictures, timing, t,
                );
            }
            match &previous {
                Some(previous) if t < timing.crossfade => {
                    fade.copy_from_slice(previous);
                    draw::crossfade(&mut fade, &frame, ease(t / timing.crossfade));
                    encoder.frame(&fade)?;
                }
                _ => encoder.frame(&frame)?,
            }
        }
        previous = Some(frame);
    }
    encoder.finish()
}

/// Draws a step scene at `t` seconds into it.
#[allow(clippy::too_many_arguments)]
fn step_frame(
    kit: &Kit,
    frame: &mut RgbImage,
    motion: &timeline::Motion,
    look: &Look,
    bar: &RgbImage,
    pictures: &Pictures,
    timing: &Timing,
    t: f64,
) {
    let Look::Step {
        before,
        after,
        key,
        anchor,
        typing,
        ..
    } = look
    else {
        return;
    };
    frame.copy_from_slice(kit.stage());
    let camera = motion.camera.at(t);
    let progress = |(from, to): (f64, f64)| ((t - from) / (to - from).max(1e-9)).clamp(0.0, 1.0);
    let mix = motion.swap.map_or(1.0, |swap| ease(progress(swap)));
    let typing = motion
        .typing
        .zip(*typing)
        .filter(|((from, _), _)| t >= *from)
        .map(|(span, (field, ink, fill))| Typing {
            field,
            ink,
            fill,
            progress: progress(span),
        });
    draw::page(
        frame,
        &Page {
            before: &pictures.get(*before),
            after: &pictures.get(*after),
            mix,
            typing,
            camera,
        },
    );

    let clip = draw::slot_clip();
    if let Some((rect, from, until)) = motion.highlight {
        let alpha = progress((from, from + 0.25)) * (1.0 - progress((until, until + 0.25)));
        if alpha > 0.0 {
            let mut rect = draw::rect_to_video(camera, rect);
            rect = Rect {
                x: rect.x - 5.0,
                y: rect.y - 5.0,
                width: rect.width + 10.0,
                height: rect.height + 10.0,
            };
            draw::rounded_rect(
                frame,
                rect,
                7.0,
                Some(5.0),
                [255, 255, 255],
                0.55 * alpha,
                clip,
            );
            draw::rounded_rect(frame, rect, 7.0, Some(3.0), ACCENT, alpha, clip);
        }
    }
    if let Some((at, point)) = motion.press
        && t >= at
        && t <= at + timing.ripple
    {
        let p = (t - at) / timing.ripple;
        let centre = draw::to_video(camera, point);
        let radius = 10.0 + 34.0 * (1.0 - (1.0 - p).powi(3));
        draw::ring(frame, centre, radius, 4.0, ACCENT, 1.0 - p, clip);
        draw::disc(
            frame,
            Point {
                x: centre.0,
                y: centre.1,
            },
            12.0,
            ACCENT,
            0.8 * (1.0 - p),
            clip,
        );
    }
    if let (Some(at), Some(key)) = (motion.key_at, key)
        && t >= at
        && t <= at + timing.key_badge
    {
        let badge = timing.key_badge;
        let alpha = progress((at, at + 0.12)) * (1.0 - progress((at + badge - 0.3, at + badge)));
        let anchor = anchor.map_or(
            (SLOT.x + SLOT.width / 2.0, SLOT.y + SLOT.height - 90.0),
            |rect| {
                let rect = draw::rect_to_video(camera, rect);
                (rect.x + rect.width / 2.0, rect.y + rect.height)
            },
        );
        kit.key(frame, key, anchor, alpha);
    }
    if let Some(cursor) = &motion.cursor {
        kit.cursor(frame, draw::to_video(camera, cursor.at(t)));
    }
    kit.bar(frame, bar);
}

fn jpeg(image: &RgbImage) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&DynamicImage::ImageRgb8(image.clone()))
        .map_err(|err| err.to_string())?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_are_the_test_steps_and_even_runs_of_up_to_three_untitled_steps() {
        let open = vec!["Open".to_owned()];
        let fill = vec!["Fill".to_owned()];
        let none: Vec<String> = Vec::new();
        let groups: Vec<&[String]> = vec![&open, &fill, &fill, &fill, &fill];
        assert_eq!(
            sections(&groups),
            [(0, 1, true), (1, 4, true)],
            "a long titled section stays whole"
        );
        let untitled: Vec<&[String]> = vec![&none; 7];
        assert_eq!(
            sections(&untitled),
            [(0, 3, false), (3, 2, false), (5, 2, false)]
        );
        let mixed: Vec<&[String]> = vec![&none, &open, &none, &none];
        assert_eq!(
            sections(&mixed),
            [(0, 1, false), (1, 1, true), (2, 2, false)]
        );
    }

    #[test]
    fn silence_around_a_clip_is_trimmed_to_a_little() {
        let keep = (0.06 * f64::from(SAMPLE_RATE)) as usize;
        let mut clip = vec![0i16; 6000];
        clip.extend([2000, -2000, 1500]);
        clip.extend(vec![10i16; 9000]);
        let trimmed = trim_silence(clip);
        assert_eq!(trimmed.len(), keep + 3 + keep);
        assert_eq!(trimmed[keep], 2000);
        assert_eq!(trim_silence(vec![0; 10]), vec![0; 10], "all quiet: kept");
    }

    #[test]
    fn icons_standing_alone_are_not_said() {
        assert_eq!(
            spoken("Click the + New invoice button, then Next →."),
            "Click the New invoice button, then Next →."
        );
        assert_eq!(
            spoken("Click the + New invoice button, then Next → now."),
            "Click the New invoice button, then Next now."
        );
        assert_eq!(
            spoken("Type “+33 6 11 22 33” in the Phone field."),
            "Type “+33 6 11 22 33” in the Phone field."
        );
    }

    /// The screencast lagged: the after picture still shows the field as it was.
    #[test]
    fn a_field_unchanged_after_typing_shows_no_typing() {
        let before = RgbImage::from_pixel(100, 50, image::Rgb([255, 255, 255]));
        let field = Rect {
            x: 10.0,
            y: 10.0,
            width: 60.0,
            height: 20.0,
        };
        let mut elsewhere = before.clone();
        for x in 80..95 {
            elsewhere.put_pixel(x, 40, image::Rgb([0, 0, 0]));
        }
        assert!(!changed_inside(&before, &elsewhere, field));
        let mut typed = before.clone();
        for x in 15..30 {
            typed.put_pixel(x, 20, image::Rgb([0, 0, 0]));
        }
        assert!(changed_inside(&before, &typed, field));
    }

    /// A long suite's pictures stay encoded; only the last few drawn are decoded.
    #[test]
    fn pictures_are_kept_encoded_and_decoded_a_few_at_a_time() {
        let mut pictures = Pictures::default();
        for shade in 0..20u8 {
            let mut image = RgbImage::from_pixel(64, 36, image::Rgb([shade, 0, 0]));
            image.put_pixel(0, 0, image::Rgb([255, 255, 255]));
            pictures.add(Some(jpeg(&image).unwrap()));
        }
        let empty = pictures.add(None);
        for i in 0..20 {
            assert_eq!(pictures.get(i).dimensions(), (64, 36));
            assert!(pictures.decoded.borrow().len() <= Pictures::KEEP);
        }
        // The last one decoded is served again without decoding.
        let again = pictures.get(19);
        assert!(Rc::ptr_eq(&again, &pictures.get(19)));
        assert_eq!(pictures.get(empty).dimensions(), (1280, 720));
        assert_eq!(pictures.decoded.borrow().len(), Pictures::KEEP);
    }

    #[test]
    fn the_opening_keeps_the_first_sentences_of_a_long_intro() {
        let intro = "This feature helps anyone who manages billing keep track of what customers \
                     owe. You can create a new invoice, optionally email it to the customer, and \
                     mark it as paid once payment arrives. You can also narrow the list to \
                     unpaid invoices and search for a customer by name.";
        let kept = opening(intro);
        assert!(kept.ends_with("what customers owe."), "{kept}");
        assert_eq!(
            opening("One sentence with v1.2 in it"),
            "One sentence with v1.2 in it"
        );
        let long = "a ".repeat(80) + "end. Next.";
        assert_eq!(opening(&long), long[..long.len() - 6].trim());
    }
}
