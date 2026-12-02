//! Voice message transcripts through OpenRouter (this fork's feature).
//!
//! A downloaded voice note goes to [`crate::transcribe`] on a blocking
//! thread; the answer comes back as [`Command::Transcribed`], is saved in the
//! archive and reaches the app as [`Event::Transcript`]. The API key is read
//! from the keyring on that thread and never travels in a command or event.

use super::*;

impl Worker {
    /// Starts transcribing a voice note. `chat` is the id the app asked
    /// with; the answer names it so the app can end its wait. A note that
    /// already has a transcript gets it back without being sent again.
    pub(super) fn transcribe(&mut self, chat: ChatId, message: String, model: String) {
        let canonical = self.canonical_str(&chat);
        if let Ok(Some(text)) = self.archive.transcript(&canonical, &message) {
            self.emit(Event::Transcript {
                asked: chat,
                chat: canonical,
                message,
                result: Ok(text),
            });
            return;
        }
        let media = self
            .archive
            .message(&canonical, &message)
            .ok()
            .flatten()
            .and_then(|found| match found.content {
                Content::Audio {
                    media,
                    voice_note: true,
                    ..
                } => media.path.map(|path| (path, media.mime)),
                _ => None,
            });
        let Some((path, mime)) = media else {
            self.emit(Event::Transcript {
                asked: chat,
                chat: canonical,
                message,
                result: Err("Download the voice message first".to_owned()),
            });
            return;
        };
        let commands = self.commands.clone();
        let session = self.account_session;
        tokio::task::spawn_blocking(move || {
            let result = crate::transcribe::api_key().and_then(|key| {
                let key = key.ok_or_else(|| {
                    "Add an OpenRouter API key in Settings to transcribe".to_owned()
                })?;
                let audio = std::fs::read(&path)
                    .map_err(|error| format!("Could not read the voice message: {error}"))?;
                let audio = crate::transcribe::Audio::new(audio, &path, &mime);
                crate::transcribe::transcribe(audio, &model, &key)
            });
            let _ = commands.send(Command::Transcribed {
                chat,
                message,
                session,
                result,
            });
        });
    }

    /// Saves a finished transcript and tells the app. Dropped after a
    /// logout, so it can never reach another account's archive.
    pub(super) fn transcribed(
        &mut self,
        chat: ChatId,
        message: String,
        session: u64,
        result: Result<String, String>,
    ) {
        if session != self.account_session {
            return;
        }
        // The chat may have moved from its LID to the phone number meanwhile.
        let canonical = self.canonical_str(&chat);
        let result = result.and_then(|text| {
            match self.archive.set_transcript(&canonical, &message, &text) {
                Ok(true) => Ok(text),
                Ok(false) => Err("The voice message was deleted".to_owned()),
                Err(error) => Err(format!("Could not save the transcript: {error}")),
            }
        });
        self.emit(Event::Transcript {
            asked: chat,
            chat: canonical,
            message,
            result,
        });
    }

    /// Sends the chat's saved transcripts when it opens.
    pub(super) fn emit_transcripts(&self, chat: &str) {
        if let Ok(texts) = self.archive.transcripts(chat)
            && !texts.is_empty()
        {
            self.emit(Event::Transcripts {
                chat: chat.to_owned(),
                texts,
            });
        }
    }
}
