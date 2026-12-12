//! Writing the files: frames piped to ffmpeg (H.264 + AAC in an MP4), the narration as a
//! WAV ffmpeg reads, and the WebVTT captions.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread::JoinHandle;

use crate::draw::{HEIGHT, WIDTH};
use crate::speech::SAMPLE_RATE;
use crate::timeline::FPS;

/// Checks that `ffmpeg` runs and has the encoders the video needs (libx264 and AAC), with a
/// message saying how to get it when it doesn't. Called before anything is paid for.
pub fn check_ffmpeg(ffmpeg: &Path) -> Result<(), String> {
    match Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        Ok(output) if output.status.success() => {
            let missing = missing_encoders(&String::from_utf8_lossy(&output.stdout));
            if missing.is_empty() {
                Ok(())
            } else {
                Err(format!(
                    "{} has no {} encoder, which the video needs: install a full build \
                     (`apt install ffmpeg`, `brew install ffmpeg`, or \
                     https://ffmpeg.org/download.html) or pass --ffmpeg <path>.",
                    ffmpeg.display(),
                    missing.join(" or ")
                ))
            }
        }
        Ok(output) => Err(format!(
            "`{} -encoders` failed ({})",
            ffmpeg.display(),
            output.status
        )),
        Err(err) if err.kind() == ErrorKind::NotFound => Err(format!(
            "the video needs ffmpeg, and `{}` wasn't found. Install it (`apt install ffmpeg`, \
             `brew install ffmpeg`, or https://ffmpeg.org/download.html) or pass --ffmpeg \
             <path>.",
            ffmpeg.display()
        )),
        Err(err) => Err(format!("couldn't run {}: {err}", ffmpeg.display())),
    }
}

/// The encoders the video needs that `ffmpeg -encoders` doesn't list: `libx264`, and an AAC
/// one (ffmpeg's own `aac`, or `libfdk_aac`). A line reads ` V....D libx264  libx264 H.264 …`.
fn missing_encoders(list: &str) -> Vec<&'static str> {
    let names: Vec<&str> = list
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .collect();
    let mut missing = Vec::new();
    if !names.contains(&"libx264") {
        missing.push("libx264 (H.264)");
    }
    if !names
        .iter()
        .any(|name| matches!(*name, "aac" | "libfdk_aac"))
    {
        missing.push("AAC");
    }
    missing
}

/// An ffmpeg process turning raw RGB frames and a WAV into an MP4. Its errors are read as it
/// runs (a full pipe would stop it). Dropped before [`Encoder::finish`] succeeds (an error
/// while rendering), it stops ffmpeg, waits for it and removes the unfinished file.
pub struct Encoder {
    child: Child,
    stdin: Option<ChildStdin>,
    stderr: Option<JoinHandle<String>>,
    out: PathBuf,
    waited: bool,
    finished: bool,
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
        let stderr = child.stderr.take().map(|mut pipe| {
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = pipe.read_to_string(&mut text);
                text
            })
        });
        Ok(Self {
            child,
            stdin,
            stderr,
            out: out.to_owned(),
            waited: false,
            finished: false,
        })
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
        let result = self.wait();
        self.finished = result.is_ok();
        result
    }

    fn wait(&mut self) -> Result<(), String> {
        self.waited = true;
        let status = self.child.wait().map_err(|err| err.to_string());
        let stderr = self
            .stderr
            .take()
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        let status = status?;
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

impl Drop for Encoder {
    fn drop(&mut self) {
        if !self.waited {
            self.stdin = None;
            let _ = self.child.kill();
            let _ = self.child.wait();
            if let Some(reader) = self.stderr.take() {
                let _ = reader.join();
            }
        }
        if !self.finished {
            let _ = std::fs::remove_file(&self.out);
        }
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

    /// `ffmpeg -encoders` of a full build, and of one without libx264.
    #[test]
    fn the_encoders_the_video_needs_are_checked() {
        let full = " V....D libx264              libx264 H.264 / AVC (codec h264)\n \
                    A....D aac                  AAC (Advanced Audio Coding)\n";
        assert!(missing_encoders(full).is_empty());
        let without = " V....D libopenh264          OpenH264 H.264 (codec h264)\n \
                       A....D aac                  AAC (Advanced Audio Coding)\n";
        assert_eq!(missing_encoders(without), ["libx264 (H.264)"]);
        assert_eq!(missing_encoders(""), ["libx264 (H.264)", "AAC"]);
    }

    /// A stand-in for ffmpeg that writes its output file, then more errors than a pipe holds
    /// before it reads its input, then fails: read only at the end, its errors would block it
    /// and the frames sent to it would never arrive.
    #[cfg(unix)]
    #[test]
    fn errors_are_read_as_ffmpeg_runs_and_a_failed_file_is_removed() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("ffmpeg");
        std::fs::write(
            &fake,
            "#!/bin/sh\nfor a; do out=$a; done\necho partial > \"$out\"\n\
             head -c 200000 /dev/zero | tr '\\0' x >&2\necho >&2 bad input\n\
             cat > /dev/null\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = dir.path().join("demo.mp4");
        let wav = dir.path().join("a.wav");

        let mut encoder = Encoder::start(&fake, &wav, &out).unwrap();
        let frame = vec![0u8; (WIDTH * HEIGHT * 3) as usize];
        for _ in 0..3 {
            encoder.frame(&frame).unwrap();
        }
        let err = encoder.finish().expect_err("ffmpeg failed");
        assert!(err.ends_with("bad input"), "{}", &err[err.len() - 40..]);
        assert!(!out.exists(), "the unfinished file is removed");

        // Dropped while rendering (an error elsewhere): stopped, waited for, file removed.
        let mut encoder = Encoder::start(&fake, &wav, &out).unwrap();
        encoder.frame(&frame).unwrap();
        drop(encoder);
        assert!(!out.exists());
    }

    #[test]
    fn a_missing_ffmpeg_says_how_to_get_it() {
        let err = check_ffmpeg(Path::new("/nonexistent/ffmpeg")).expect_err("missing");
        assert!(err.contains("Install it"), "{err}");
    }
}
