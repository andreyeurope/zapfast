//! The window's side of voice note transcripts (this fork's feature): what
//! is waiting for OpenRouter and the transcripts to draw.

use std::collections::HashMap;

use super::App;
use crate::backend::Command;
use crate::model::ChatId;

impl App {
    /// Sends a voice note for transcription, once at a time per message.
    pub(super) fn transcribe(&mut self, chat: ChatId, message: String) {
        // An offline backend drops commands, which would leave the note
        // "Transcribing…" with no answer ever coming.
        if self.backend.is_offline() {
            self.toast_error("Connect to WhatsApp to transcribe voice messages");
            return;
        }
        if self.transcribing.insert((chat.clone(), message.clone())) {
            self.backend.send(Command::Transcribe {
                chat,
                message,
                model: self.settings.transcription_model.clone(),
            });
        }
    }

    /// The saved transcripts of a chat that just opened.
    pub(super) fn transcripts_loaded(&mut self, chat: ChatId, texts: HashMap<String, String>) {
        self.transcripts.entry(chat).or_default().extend(texts);
    }

    /// A transcript that finished, or why it could not be made: the wait
    /// ends under the id the app asked with, the text goes where the chat
    /// is now.
    pub(super) fn transcript_done(
        &mut self,
        asked: ChatId,
        chat: ChatId,
        message: String,
        result: Result<String, String>,
    ) {
        self.transcribing.remove(&(asked, message.clone()));
        match result {
            Ok(text) => {
                self.transcripts
                    .entry(chat)
                    .or_default()
                    .insert(message, text);
            }
            Err(error) => self.toast_error(error),
        }
    }
}
