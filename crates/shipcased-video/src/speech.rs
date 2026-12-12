//! The narration: text to speech through ElevenLabs, cached on disk by a hash of the text
//! and the voice, so a second run of the same video costs nothing.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// The narration's sample rate: what ElevenLabs' `pcm_24000` returns, on every plan.
pub const SAMPLE_RATE: u32 = 24_000;

/// ElevenLabs' default voice and model for shipcased: a natural, conversational premade
/// voice ("Chris") that every account has, and ElevenLabs' newest model, the most natural
/// (`docs/video.md`, "Voice").
pub const DEFAULT_VOICE: &str = "iP95p4xoKVk53GoZ742B";
pub const DEFAULT_VOICE_MODEL: &str = "eleven_v4";

/// Something that turns text into speech: 16-bit mono samples at [`SAMPLE_RATE`].
pub trait Voice {
    /// Names the voice and its settings: a cached clip is reused only for the same name.
    fn name(&self) -> String;
    fn speak(&self, text: &str) -> Result<Vec<i16>, String>;
}

/// ElevenLabs' text-to-speech API (`POST /v1/text-to-speech/{voice_id}`), raw PCM out.
pub struct ElevenLabs {
    key: String,
    voice: String,
    model: String,
    base_url: String,
    client: reqwest::Client,
    runtime: tokio::runtime::Runtime,
}

impl ElevenLabs {
    /// `base_url` defaults to `https://api.elevenlabs.io`.
    pub fn new(
        key: &str,
        voice: &str,
        model: &str,
        base_url: Option<&str>,
    ) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|err| err.to_string())?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|err| err.to_string())?;
        Ok(Self {
            key: key.trim().to_owned(),
            voice: voice.to_owned(),
            model: model.to_owned(),
            base_url: base_url
                .unwrap_or("https://api.elevenlabs.io")
                .trim_end_matches('/')
                .to_owned(),
            client,
            runtime,
        })
    }
}

impl Voice for ElevenLabs {
    fn name(&self) -> String {
        format!("elevenlabs/{}/{}/pcm_{SAMPLE_RATE}", self.model, self.voice)
    }

    fn speak(&self, text: &str) -> Result<Vec<i16>, String> {
        let url = format!(
            "{}/v1/text-to-speech/{}?output_format=pcm_{SAMPLE_RATE}",
            self.base_url, self.voice
        );
        let body = serde_json::json!({ "text": text, "model_id": self.model });
        self.runtime.block_on(async {
            let response = self
                .client
                .post(url)
                .header("xi-api-key", &self.key)
                .json(&body)
                .send()
                .await
                .map_err(|err| err.to_string())?;
            let status = response.status();
            let bytes = response.bytes().await.map_err(|err| err.to_string())?;
            if !status.is_success() {
                let detail = String::from_utf8_lossy(&bytes);
                let detail: String = detail.chars().take(300).collect();
                return Err(format!("ElevenLabs answered {status}: {detail}"));
            }
            if bytes.len() < 2 {
                return Err("ElevenLabs returned no audio".to_owned());
            }
            Ok(samples(&bytes))
        })
    }
}

/// 16-bit little-endian PCM bytes as samples (an odd last byte is dropped).
fn samples(bytes: &[u8]) -> Vec<i16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect()
}

/// A voice that "speaks" a quiet tone, a fixed time per character: for tests and for
/// trying the pacing without an API key.
pub struct Tone {
    pub seconds_per_char: f64,
}

impl Voice for Tone {
    fn name(&self) -> String {
        format!("tone/{}", self.seconds_per_char)
    }

    fn speak(&self, text: &str) -> Result<Vec<i16>, String> {
        let seconds = text.chars().count() as f64 * self.seconds_per_char;
        let count = (seconds * f64::from(SAMPLE_RATE)).round() as usize;
        Ok((0..count)
            .map(|i| {
                let t = i as f64 / f64::from(SAMPLE_RATE);
                ((t * 440.0 * std::f64::consts::TAU).sin() * 3000.0) as i16
            })
            .collect())
    }
}

/// A voice with a cache in front of it, counting what it spent.
pub struct Narrator<'a> {
    voice: &'a dyn Voice,
    cache: Option<PathBuf>,
    /// Characters sent to the voice (not served from the cache).
    pub characters_sent: usize,
    /// Clips served from the cache.
    pub cached: usize,
    /// The most characters the video's narration may have, cached clips included: the
    /// lines after the one that would pass it are silent, with captions. `None`: no limit.
    pub max_chars: Option<usize>,
}

impl<'a> Narrator<'a> {
    /// `cache`: a directory for the clips, created when needed; `None` caches nothing.
    pub fn new(voice: &'a dyn Voice, cache: Option<PathBuf>) -> Self {
        Self {
            voice,
            cache,
            characters_sent: 0,
            cached: 0,
            max_chars: None,
        }
    }

    /// The voice's name, for messages.
    pub fn voice_name(&self) -> String {
        self.voice.name()
    }

    /// The speech for `text`, from the cache when it was made before.
    pub fn speak(&mut self, text: &str) -> Result<Vec<i16>, String> {
        let file = self.cache.as_ref().map(|dir| {
            let mut hash = sha1_smol::Sha1::new();
            hash.update(self.voice.name().as_bytes());
            hash.update(&[0]);
            hash.update(text.as_bytes());
            dir.join(format!("{}.pcm", hash.digest()))
        });
        if let Some(bytes) = file.as_ref().and_then(|file| std::fs::read(file).ok())
            && bytes.len() >= 2
        {
            self.cached += 1;
            return Ok(samples(&bytes));
        }
        let speech = self.voice.speak(text)?;
        self.characters_sent += text.chars().count();
        if let Some(file) = file {
            // A clip that can't be cached is still used.
            let _ = store(&file, &speech);
        }
        Ok(speech)
    }
}

/// Writes a clip next to its final name, then renames it, so a cut-off run never leaves
/// half a clip in the cache.
fn store(file: &Path, speech: &[i16]) -> std::io::Result<()> {
    let bytes: Vec<u8> = speech.iter().flat_map(|s| s.to_le_bytes()).collect();
    write_cached(file, &bytes)
}

/// Writes a cache file whole or not at all: to a temporary name no other run uses (two runs
/// can share a cache: a self-hosted runner, two local runs), then renamed. A reader sees the
/// old file or the new one, never half of one, and two writers never mix their bytes.
pub fn write_cached(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.subsec_nanos());
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(format!(
        ".{}-{nanos}-{}.partial",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let partial = file.with_file_name(name);
    let written = std::fs::write(&partial, bytes).and_then(|()| std::fs::rename(&partial, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

/// Where clips are cached by default: `$XDG_CACHE_HOME/shipcased/speech`, else
/// `~/.cache/shipcased/speech` (`~/Library/Caches` on macOS, `%LOCALAPPDATA%` on Windows).
pub fn default_cache() -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let base = if cfg!(windows) {
        env("LOCALAPPDATA").map(PathBuf::from)
    } else if let Some(dir) = env("XDG_CACHE_HOME") {
        Some(PathBuf::from(dir))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|home| PathBuf::from(home).join("Library/Caches"))
    } else {
        env("HOME").map(|home| PathBuf::from(home).join(".cache"))
    };
    base.map(|base| base.join("shipcased").join("speech"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Counting<'a>(&'a Cell<usize>);

    impl Voice for Counting<'_> {
        fn name(&self) -> String {
            "counting".to_owned()
        }
        fn speak(&self, text: &str) -> Result<Vec<i16>, String> {
            self.0.set(self.0.get() + 1);
            Ok(vec![1; text.len()])
        }
    }

    #[test]
    fn a_clip_is_made_once_then_read_from_the_cache() {
        let dir = tempfile::tempdir().expect("temp dir");
        let calls = Cell::new(0);
        let voice = Counting(&calls);
        let mut narrator = Narrator::new(&voice, Some(dir.path().to_owned()));
        assert_eq!(narrator.speak("Click Save.").expect("speech").len(), 11);
        assert_eq!(narrator.speak("Click Save.").expect("speech").len(), 11);
        assert_eq!(narrator.speak("Click Cancel.").expect("speech").len(), 13);
        assert_eq!(calls.get(), 2);
        assert_eq!(narrator.characters_sent, 24);
        assert_eq!(narrator.cached, 1);
    }

    /// Two writers of the same clip at once (two runs sharing a cache): each writes its own
    /// temporary file, so the clip is one of theirs, whole.
    #[test]
    fn concurrent_writes_of_a_clip_never_mix() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("clip.pcm");
        std::thread::scope(|scope| {
            for byte in [1u8, 2] {
                let file = &file;
                scope.spawn(move || {
                    for _ in 0..50 {
                        write_cached(file, &vec![byte; 200_000]).expect("written");
                    }
                });
            }
        });
        let bytes = std::fs::read(&file).expect("the clip");
        assert_eq!(bytes.len(), 200_000);
        assert!(
            bytes.iter().all(|b| *b == bytes[0]),
            "two writers' bytes mixed"
        );
        assert_eq!(
            std::fs::read_dir(dir.path()).expect("dir").count(),
            1,
            "no temporary file left"
        );
    }

    #[test]
    fn the_tone_lasts_its_time_per_character() {
        let speech = Tone {
            seconds_per_char: 0.05,
        }
        .speak("ten chars!")
        .expect("speech");
        assert_eq!(speech.len(), SAMPLE_RATE as usize / 2);
    }

    #[test]
    fn an_unreachable_api_is_an_error() {
        let voice = ElevenLabs::new(
            "key",
            DEFAULT_VOICE,
            DEFAULT_VOICE_MODEL,
            Some("http://127.0.0.1:9"),
        )
        .expect("client");
        assert!(voice.speak("Hello.").is_err());
    }
}
