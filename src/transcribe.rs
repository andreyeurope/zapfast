//! Voice message transcription through OpenRouter.
//!
//! This fork sends a voice note the person asks to transcribe to
//! OpenRouter's speech-to-text endpoint, which passes it to the model chosen
//! in Settings. The audio leaves the computer: only a click on "Transcribe"
//! sends it, one message at a time. The API key lives in the OS keyring,
//! never in the settings file, a command, an event or a log line.

use std::time::Duration;

/// OpenRouter's OpenAI-compatible transcription endpoint.
pub const ENDPOINT: &str = "https://openrouter.ai/api/v1/audio/transcriptions";
/// The model used when Settings leaves the field empty.
pub const DEFAULT_MODEL: &str = "openai/whisper-large-v3-turbo";
/// OpenRouter refuses uploads above 25 MB.
const LARGEST_UPLOAD: usize = 25 * 1024 * 1024;
/// Upstream providers give up after about a minute; leave room for the
/// upload on a slow connection.
const TIMEOUT: Duration = Duration::from_secs(150);
/// The longest transcript kept, in characters. A two-hour note is far
/// below this; it bounds what a misbehaving response can make us store.
const LONGEST_TRANSCRIPT: usize = 100_000;
/// The longest provider error shown to the person, in characters.
const LONGEST_ERROR: usize = 200;
/// Sample rate of the WAV fallback: what speech models work at.
const WAV_RATE: u32 = 16_000;

/// The keyring service the archive key also uses.
const KEYRING_SERVICE: &str = "rocks.zapfast.ZapFast";
/// The keyring identity of the OpenRouter key: a fixed name that no archive
/// key identity (`archive-<hash>`) can take.
const KEYRING_IDENTITY: &str = "openrouter-api-key";

/// The saved OpenRouter key, or `None` when there is none. Blocks on the OS
/// keyring, so it never runs on the UI thread.
pub fn api_key() -> Result<Option<zeroize::Zeroizing<String>>, String> {
    let entry = keyring_entry()?;
    match entry.get_secret() {
        Ok(secret) => {
            let secret = zeroize::Zeroizing::new(secret);
            let key = std::str::from_utf8(&secret)
                .map_err(|_| "The saved OpenRouter key is unreadable".to_owned())?;
            Ok(Some(zeroize::Zeroizing::new(key.to_owned())))
        }
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(error) => Err(format!("{:#}", crate::archive::keyring_error(error))),
    }
}

/// Saves the OpenRouter key, or removes it when `key` is blank. Blocks on the
/// OS keyring, so it never runs on the UI thread.
pub fn set_api_key(key: &str) -> Result<(), String> {
    let entry = keyring_entry()?;
    let key = key.trim();
    if key.is_empty() {
        return match entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(error) => Err(format!("{:#}", crate::archive::keyring_error(error))),
        };
    }
    entry
        .set_secret(key.as_bytes())
        .map_err(|error| format!("{:#}", crate::archive::keyring_error(error)))?;
    match api_key()? {
        Some(saved) if saved.as_str() == key => Ok(()),
        _ => Err("The OS keyring did not keep the OpenRouter key".to_owned()),
    }
}

/// What Settings shows about the saved key. Keyring calls block, so they run
/// on their own thread and leave their answer here.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum KeyStatus {
    #[default]
    Unknown,
    Checking,
    Missing,
    Saving,
    Saved,
    Failed(String),
}

static KEY_STATUS: std::sync::Mutex<KeyStatus> = std::sync::Mutex::new(KeyStatus::Unknown);

fn set_status(status: KeyStatus) {
    *KEY_STATUS.lock().unwrap_or_else(|p| p.into_inner()) = status;
}

/// The key's status, checking the keyring the first time it is asked.
pub fn key_status(ctx: &egui::Context) -> KeyStatus {
    let mut status = KEY_STATUS.lock().unwrap_or_else(|p| p.into_inner());
    if *status == KeyStatus::Unknown {
        *status = KeyStatus::Checking;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let found = match api_key() {
                Ok(Some(_)) => KeyStatus::Saved,
                Ok(None) => KeyStatus::Missing,
                Err(error) => KeyStatus::Failed(error),
            };
            // A save that started meanwhile knows better than this check.
            let mut status = KEY_STATUS.lock().unwrap_or_else(|p| p.into_inner());
            if *status == KeyStatus::Checking {
                *status = found;
            }
            drop(status);
            ctx.request_repaint();
        });
    }
    status.clone()
}

/// Saves `key` in the keyring, or removes the saved key when it is blank,
/// without blocking the caller.
pub fn save_key_in_background(key: zeroize::Zeroizing<String>, ctx: &egui::Context) {
    set_status(KeyStatus::Saving);
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        set_status(match set_api_key(&key) {
            Ok(()) if key.trim().is_empty() => KeyStatus::Missing,
            Ok(()) => KeyStatus::Saved,
            Err(error) => KeyStatus::Failed(error),
        });
        ctx.request_repaint();
    });
}

fn keyring_entry() -> Result<keyring_core::Entry, String> {
    let store = crate::archive::platform_store().map_err(|error| format!("{error:#}"))?;
    store
        .build(KEYRING_SERVICE, KEYRING_IDENTITY, None)
        .map_err(|error| format!("{:#}", crate::archive::keyring_error(error)))
}

/// The model to ask for: the Settings value, or [`DEFAULT_MODEL`].
pub fn model_or_default(model: &str) -> &str {
    match model.trim() {
        "" => DEFAULT_MODEL,
        model => model,
    }
}

/// A downloaded voice note as it is sent: its bytes, a file name whose
/// extension tells the provider the format, and its media type.
pub struct Audio {
    bytes: Vec<u8>,
    file_name: String,
    mime: String,
}

impl Audio {
    /// The file at `path`, whose WhatsApp media type is `mime` (usually
    /// `audio/ogg; codecs=opus`).
    pub fn new(bytes: Vec<u8>, path: &std::path::Path, mime: &str) -> Self {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| !extension.is_empty() && extension.len() <= 5)
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| {
                if mime.starts_with("audio/ogg") {
                    "ogg".to_owned()
                } else {
                    "audio".to_owned()
                }
            });
        let mime = match mime.split(';').next().unwrap_or("").trim() {
            "" => "application/octet-stream".to_owned(),
            essence => essence.to_owned(),
        };
        Self {
            bytes,
            file_name: format!("voice.{extension}"),
            mime,
        }
    }

    /// Whether the WAV fallback can read it: only OGG/Opus decodes here.
    fn is_ogg(&self) -> bool {
        self.mime == "audio/ogg"
            || self.file_name.ends_with(".ogg")
            || self.file_name.ends_with(".opus")
    }
}

/// Transcribes a voice note with `model`.
///
/// Sends the file as it is first. If the provider refuses an OGG/Opus note's
/// format, sends it again as 16 kHz WAV, which every speech model accepts.
/// Blocks for up to a few minutes, so it never runs on the UI thread.
pub fn transcribe(audio: Audio, model: &str, api_key: &str) -> Result<String, String> {
    if audio.bytes.len() > LARGEST_UPLOAD {
        return Err("The voice message is too long to transcribe".to_owned());
    }
    let model = model_or_default(model).to_owned();
    let client = client()?;
    let ogg = audio.is_ogg().then(|| audio.bytes.clone());
    match send(
        &client,
        &model,
        api_key,
        audio.bytes,
        &audio.file_name,
        &audio.mime,
    ) {
        Err(Failure::Format) => {
            let Some(ogg) = ogg else {
                return Err(Failure::Format.into_message());
            };
            // Decode no more than fits in an upload as 16-bit WAV, rather
            // than an hour of samples only to refuse them.
            let fits = (LARGEST_UPLOAD - 44) / 2 * (crate::voice::RATE / WAV_RATE) as usize;
            let samples = crate::voice::decode_at_most(&ogg, fits).map_err(|error| {
                if error.contains("too long") {
                    "The voice message is too long to transcribe".to_owned()
                } else {
                    error
                }
            })?;
            let wav = wav(&downsample(&samples));
            match send(&client, &model, api_key, wav, "voice.wav", "audio/wav") {
                Err(Failure::Format) => {
                    Err("This model can't transcribe voice messages".to_owned())
                }
                other => other.map_err(Failure::into_message),
            }
        }
        other => other.map_err(Failure::into_message),
    }
}

/// Why a request failed.
#[derive(Debug, PartialEq)]
enum Failure {
    /// The provider could not read the audio format.
    Format,
    /// Anything else, as a sentence for the person.
    Other(String),
}

impl Failure {
    fn into_message(self) -> String {
        match self {
            Failure::Format => "The audio format was refused".to_owned(),
            Failure::Other(message) => message,
        }
    }
}

/// A blocking HTTPS client that honours the Settings proxy.
fn client() -> Result<reqwest::blocking::Client, String> {
    crate::proxy::https_ready();
    let mut builder = reqwest::blocking::Client::builder().timeout(TIMEOUT);
    if let Some(proxy) = crate::proxy::reqwest_proxy() {
        builder = builder.proxy(proxy);
    }
    builder
        .build()
        .map_err(|error| format!("Could not prepare the transcription request: {error}"))
}

fn send(
    client: &reqwest::blocking::Client,
    model: &str,
    api_key: &str,
    audio: Vec<u8>,
    file_name: &str,
    mime: &str,
) -> Result<String, Failure> {
    let part = reqwest::blocking::multipart::Part::bytes(audio)
        .file_name(file_name.to_owned())
        .mime_str(mime)
        .map_err(|error| Failure::Other(format!("Could not prepare the audio: {error}")))?;
    let form = reqwest::blocking::multipart::Form::new()
        .text("model", model.to_owned())
        .part("file", part);
    let response = client
        .post(ENDPOINT)
        .bearer_auth(api_key)
        .header("X-OpenRouter-Title", "ZapFast")
        .multipart(form)
        .send()
        .map_err(|error| {
            // reqwest's message names the URL, never the headers.
            Failure::Other(if error.is_timeout() {
                "OpenRouter took too long to answer".to_owned()
            } else {
                format!("Could not reach OpenRouter: {error}")
            })
        })?;
    let status = response.status().as_u16();
    let body = response
        .text()
        .map_err(|error| Failure::Other(format!("Could not read OpenRouter's answer: {error}")))?;
    outcome(status, &body)
}

/// Turns OpenRouter's status and body into a transcript or a failure.
fn outcome(status: u16, body: &str) -> Result<String, Failure> {
    if (200..300).contains(&status) {
        return transcript_text(body)
            .ok_or_else(|| Failure::Other("OpenRouter's answer had no transcript".to_owned()));
    }
    let detail = error_message(body);
    let format_problem = detail.as_deref().is_some_and(|message| {
        let message = message.to_ascii_lowercase();
        [
            "format",
            "codec",
            "unsupported",
            "decode",
            "invalid file",
            "audio file",
        ]
        .iter()
        .any(|word| message.contains(word))
    });
    if matches!(status, 400 | 415 | 422) && format_problem {
        return Err(Failure::Format);
    }
    let summary = match status {
        401 | 403 => "OpenRouter refused the API key".to_owned(),
        402 => "The OpenRouter account has no credits left".to_owned(),
        404 => "OpenRouter doesn't know this transcription model".to_owned(),
        408 | 504 => "OpenRouter took too long to answer".to_owned(),
        413 => "The voice message is too long to transcribe".to_owned(),
        429 => "OpenRouter is rate limiting requests; try again shortly".to_owned(),
        _ => format!("OpenRouter answered with HTTP {status}"),
    };
    Err(Failure::Other(match detail {
        Some(detail) if !summary.contains(&detail) => format!("{summary}: {detail}"),
        _ => summary,
    }))
}

/// The `text` of a successful answer, trimmed and bounded.
fn transcript_text(body: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Answer {
        text: String,
    }
    let answer: Answer = serde_json::from_str(body).ok()?;
    let text = answer.text.trim();
    if text.is_empty() {
        // Silence or noise: say so rather than show an empty transcript.
        return Some("(No speech)".to_owned());
    }
    Some(text.chars().take(LONGEST_TRANSCRIPT).collect())
}

/// OpenRouter's `{"error": {"message": ...}}`, shortened to one line. When
/// OpenRouter only says "Provider returned error", the provider's own words
/// in `error.metadata.raw` are what explain it.
fn error_message(body: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Answer {
        error: Detail,
    }
    #[derive(serde::Deserialize)]
    struct Detail {
        #[serde(default)]
        message: String,
        #[serde(default)]
        metadata: Option<Metadata>,
    }
    #[derive(serde::Deserialize)]
    struct Metadata {
        #[serde(default)]
        raw: Option<serde_json::Value>,
        #[serde(default)]
        provider_name: Option<String>,
    }
    let answer: Answer = serde_json::from_str(body).ok()?;
    let metadata = answer.error.metadata;
    let raw = metadata
        .as_ref()
        .and_then(|metadata| metadata.raw.as_ref())
        .map(|raw| match raw {
            serde_json::Value::String(text) => provider_words(text),
            other => provider_words(&other.to_string()),
        })
        .filter(|raw| !raw.is_empty());
    let text = match raw {
        Some(raw) => {
            let provider = metadata.and_then(|metadata| metadata.provider_name);
            match provider {
                Some(provider) => format!("{provider}: {raw}"),
                None => raw,
            }
        }
        None => answer.error.message,
    };
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    let mut short: String = line.chars().take(LONGEST_ERROR).collect();
    if short.len() < line.len() {
        short.push('…');
    }
    Some(short)
}

/// A provider's raw error: the `message` inside it when it is JSON in
/// OpenAI's shape, else the text itself.
fn provider_words(raw: &str) -> String {
    let parsed: Option<serde_json::Value> = serde_json::from_str(raw).ok();
    parsed
        .as_ref()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .or_else(|| value.pointer("/message"))
                .or_else(|| value.pointer("/detail"))
        })
        .and_then(|message| message.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| raw.to_owned())
}

/// 48 kHz mono to 16 kHz by averaging each three samples. Speech keeps
/// almost nothing above 8 kHz, so the simple filter is enough here.
fn downsample(samples: &[f32]) -> Vec<f32> {
    let step = (crate::voice::RATE / WAV_RATE) as usize;
    samples
        .chunks(step)
        .map(|chunk| chunk.iter().sum::<f32>() / chunk.len() as f32)
        .collect()
}

/// A 16-bit mono PCM WAV file at [`WAV_RATE`].
fn wav(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&WAV_RATE.to_le_bytes());
    out.extend_from_slice(&(WAV_RATE * 2).to_le_bytes()); // bytes per second
    out.extend_from_slice(&2u16.to_le_bytes()); // bytes per frame
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_model_falls_back_to_the_default() {
        assert_eq!(model_or_default("  "), DEFAULT_MODEL);
        assert_eq!(
            model_or_default(" google/gemini-3.5-transcribe "),
            "google/gemini-3.5-transcribe"
        );
    }

    #[test]
    fn a_successful_answer_gives_its_trimmed_text() {
        let body = r#"{"text":"  Hello there.\n","usage":{"seconds":3,"cost":0.0001}}"#;
        assert_eq!(outcome(200, body), Ok("Hello there.".to_owned()));
    }

    #[test]
    fn an_empty_transcript_says_there_was_no_speech() {
        assert_eq!(
            outcome(200, r#"{"text":"   "}"#),
            Ok("(No speech)".to_owned())
        );
    }

    #[test]
    fn a_success_without_text_is_a_failure() {
        assert!(matches!(outcome(200, "{}"), Err(Failure::Other(_))));
        assert!(matches!(outcome(200, "not json"), Err(Failure::Other(_))));
    }

    #[test]
    fn a_refused_format_asks_for_the_wav_fallback() {
        let body = r#"{"error":{"code":400,"message":"Unsupported audio format: ogg"}}"#;
        assert_eq!(outcome(400, body), Err(Failure::Format));
    }

    #[test]
    fn other_bad_requests_are_not_format_problems() {
        let body = r#"{"error":{"code":400,"message":"model is required"}}"#;
        assert_eq!(
            outcome(400, body),
            Err(Failure::Other(
                "OpenRouter answered with HTTP 400: model is required".to_owned()
            ))
        );
    }

    #[test]
    fn known_statuses_get_plain_sentences() {
        let body = r#"{"error":{"code":402,"message":"Insufficient credits"}}"#;
        assert_eq!(
            outcome(402, body),
            Err(Failure::Other(
                "The OpenRouter account has no credits left: Insufficient credits".to_owned()
            ))
        );
        assert_eq!(
            outcome(401, ""),
            Err(Failure::Other("OpenRouter refused the API key".to_owned()))
        );
    }

    #[test]
    fn long_provider_errors_are_shortened_to_one_line() {
        let long = "word\n".repeat(200);
        let body = serde_json::json!({ "error": { "message": long } }).to_string();
        let message = error_message(&body).unwrap();
        assert!(!message.contains('\n'));
        assert!(message.chars().count() <= LONGEST_ERROR + 1);
        assert!(message.ends_with('…'));
    }

    #[test]
    fn a_wrapped_provider_error_is_read_from_its_raw_text() {
        let raw =
            r#"{"error":{"message":"Invalid file format. Supported formats: flac, mp3, wav"}}"#;
        let body = serde_json::json!({
            "error": {
                "code": 400,
                "message": "Provider returned error",
                "metadata": { "raw": raw, "provider_name": "OpenAI" }
            }
        })
        .to_string();
        assert_eq!(
            error_message(&body).as_deref(),
            Some("OpenAI: Invalid file format. Supported formats: flac, mp3, wav")
        );
        assert_eq!(outcome(400, &body), Err(Failure::Format));
    }

    #[test]
    fn a_voice_note_keeps_its_format_and_bare_media_type() {
        let note = Audio::new(
            vec![1],
            std::path::Path::new("/media/ABC123.ogg"),
            "audio/ogg; codecs=opus",
        );
        assert_eq!(note.file_name, "voice.ogg");
        assert_eq!(note.mime, "audio/ogg");
        assert!(note.is_ogg());
        let other = Audio::new(
            vec![1],
            std::path::Path::new("/media/clip.m4a"),
            "audio/mp4",
        );
        assert_eq!(other.file_name, "voice.m4a");
        assert!(!other.is_ogg());
        let bare = Audio::new(vec![1], std::path::Path::new("/media/blob"), "audio/ogg");
        assert_eq!(bare.file_name, "voice.ogg");
    }

    #[test]
    fn downsampling_keeps_a_third_of_the_samples() {
        let samples = vec![0.3f32; 48_000];
        let out = downsample(&samples);
        assert_eq!(out.len(), 16_000);
        assert!((out[0] - 0.3).abs() < 1e-6);
    }

    #[test]
    fn the_wav_header_describes_16_khz_mono_pcm() {
        let file = wav(&[0.0, 1.0, -1.0]);
        assert_eq!(&file[0..4], b"RIFF");
        assert_eq!(&file[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(file[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u16::from_le_bytes(file[22..24].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(file[40..44].try_into().unwrap()), 6);
        assert_eq!(file.len(), 44 + 6);
        assert_eq!(i16::from_le_bytes([file[46], file[47]]), i16::MAX);
    }
}
