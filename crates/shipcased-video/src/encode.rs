//! Writing the files: frames piped to ffmpeg (H.264 + AAC in an MP4), the narration as a
//! WAV ffmpeg reads, and the WebVTT captions.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};

use crate::draw::{HEIGHT, WIDTH};
use crate::speech::SAMPLE_RATE;
use crate::timeline::FPS;

/// Checks that `ffmpeg` runs, with a message saying how to get it when it doesn't.
pub fn check_ffmpeg(ffmpeg: &Path) -> Result<(), String> {
    match Command::new(ffmpeg)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("`{} -version` failed ({status})", ffmpeg.display())),
        Err(err) if err.kind() == ErrorKind::NotFound => Err(format!(
            "the video needs ffmpeg, and `{}` wasn't found. Install it (`apt install ffmpeg`, \
             `brew install ffmpeg`, or https://ffmpeg.org/download.html) or pass --ffmpeg \
             <path>.",
            ffmpeg.display()
        )),
        Err(err) => Err(format!("couldn't run {}: {err}", ffmpeg.display())),
    }
}

/// An ffmpeg process turning raw RGB frames and a WAV into an MP4.
pub struct Encoder {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Encoder {
    /// Starts ffmpeg writing `out`, with the audio from `wav`.
    pub fn start(ffmpeg: &Path, wav: &Path, out: &Path) -> Result<Self, String> {
        let size = format!("{WIDTH}x{HEIGHT}");
        let fps = FPS.to_string();
        let mut child = Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args([
                "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &size, "-r", &fps,
            ])
            .args(["-i", "-"])
            .arg("-i")
            .arg(wav)
            .args(["-map", "0:v", "-map", "1:a"])
            // H.264 High at level 4.0 in yuv420p and AAC: what browsers and phones play.
            .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "20"])
            .args(["-pix_fmt", "yuv420p", "-profile:v", "high", "-level", "4.0"])
            .args(["-c:a", "aac", "-b:a", "128k", "-ar", "48000"])
            .args(["-movflags", "+faststart"])
            .arg(out)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| format!("couldn't run {}: {err}", ffmpeg.display()))?;
        let stdin = child.stdin.take();
        Ok(Self { child, stdin })
    }

    /// Sends one frame (`WIDTH * HEIGHT * 3` bytes of RGB).
    pub fn frame(&mut self, rgb: &[u8]) -> Result<(), String> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err("ffmpeg's input is closed".to_owned());
        };
        if stdin.write_all(rgb).is_err() {
            // ffmpeg stopped: its error says why.
            self.stdin = None;
            return Err(self
                .wait()
                .err()
                .unwrap_or_else(|| "ffmpeg stopped".to_owned()));
        }
        Ok(())
    }

    /// Closes the input and waits for ffmpeg to finish the file.
    pub fn finish(mut self) -> Result<(), String> {
        self.stdin = None;
        self.wait()
    }

    fn wait(&mut self) -> Result<(), String> {
        let mut stderr = String::new();
        if let Some(mut pipe) = self.child.stderr.take() {
            let _ = pipe.read_to_string(&mut stderr);
        }
        let status = self.child.wait().map_err(|err| err.to_string())?;
        if status.success() {
            return Ok(());
        }
        let hint = if stderr.contains("libx264") || stderr.contains("Unknown encoder") {
            " (this ffmpeg has no libx264 H.264 encoder: install a full build)"
        } else {
            ""
        };
        Err(format!("ffmpeg failed ({status}){hint}: {}", stderr.trim()))
    }
}

/// A 16-bit mono WAV file at [`SAMPLE_RATE`].
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

/// A WebVTT file: one cue per `(start, end, text)`, in seconds.
pub fn vtt(cues: &[(f64, f64, String)]) -> String {
    let mut out = String::from("WEBVTT\n");
    for (start, end, text) in cues {
        // A blank line ends a cue, and "-->" starts a timing line: neither may be in it.
        let text = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
            .replace("-->", "→");
        let text = text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let _ = write!(out, "\n{} --> {}\n{text}\n", stamp(*start), stamp(*end));
    }
    out
}

fn stamp(seconds: f64) -> String {
    let millis = (seconds * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        millis / 3_600_000,
        millis / 60_000 % 60,
        millis / 1000 % 60,
        millis % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captions_are_webvtt() {
        let cues = [
            (0.0, 3.5, "Ledgerly invoices".to_owned()),
            (3.5, 65.25, "Type “<b>” --> here.\n\nThen go on.".to_owned()),
        ];
        insta::assert_snapshot!(vtt(&cues), @r"
        WEBVTT

        00:00:00.000 --> 00:00:03.500
        Ledgerly invoices

        00:00:03.500 --> 00:01:05.250
        Type “&lt;b&gt;” → here.
        Then go on.
        ");
    }

    #[test]
    fn the_wav_header_matches_its_data() {
        let file = wav(&[0, 1, -1]);
        assert_eq!(file.len(), 44 + 6);
        assert_eq!(&file[40..44], &6u32.to_le_bytes());
    }

    #[test]
    fn a_missing_ffmpeg_says_how_to_get_it() {
        let err = check_ffmpeg(Path::new("/nonexistent/ffmpeg")).expect_err("missing");
        assert!(err.contains("Install it"), "{err}");
    }
}
