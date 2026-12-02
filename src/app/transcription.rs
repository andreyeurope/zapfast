//! The window's side of voice note transcripts (this fork's feature): what
//! is waiting for OpenRouter, the transcripts to draw, and replies that
//! start from a transcript.

use std::collections::HashMap;

use super::App;
use crate::backend::Command;
use crate::model::{Action, ChatId};

impl App {
    /// Sends a voice note for transcription, once at a time per message.
    /// With `reply`, the transcript goes into the composer as a reply to
    /// the note: at once when it is known, else when it arrives.
    pub(super) fn transcribe(
        &mut self,
        chat: ChatId,
        message: String,
        reply: bool,
        ctx: &egui::Context,
    ) {
        if reply
            && let Some(text) = self
                .transcripts
                .get(&chat)
                .and_then(|texts| texts.get(&message))
                .cloned()
        {
            self.reply_with_transcript(&chat, message, &text, ctx);
            return;
        }
        let key = (chat.clone(), message.clone());
        if let Some(wants_reply) = self.transcribing.get_mut(&key) {
            // Already on its way: only remember the reply.
            *wants_reply |= reply;
            return;
        }
        // An offline backend drops commands, which would leave the note
        // "Transcribing…" with no answer ever coming.
        if self.backend.is_offline() {
            self.toast_error("Connect to WhatsApp to transcribe voice messages");
            return;
        }
        self.transcribing.insert(key, reply);
        self.backend.send(Command::Transcribe {
            chat,
            message,
            model: self.settings.transcription_model.clone(),
        });
    }

    /// Starts a reply to the note with its transcript in the composer, for
    /// the person to read over and send. Text already typed stays, with the
    /// transcript inserted at the cursor.
    fn reply_with_transcript(
        &mut self,
        chat: &str,
        message: String,
        text: &str,
        ctx: &egui::Context,
    ) {
        if self.open_chat.as_deref() != Some(chat) {
            self.toast("The transcript is ready. Open its chat and choose Reply with transcript.");
            return;
        }
        self.apply(Action::Reply(message), ctx);
        let text = match self.composer.chars().last() {
            Some(last) if !last.is_whitespace() => format!(" {text}"),
            _ => text.to_owned(),
        };
        self.insert_in_composer(ctx, &text);
    }

    /// The saved transcripts of a chat that just opened.
    pub(super) fn transcripts_loaded(&mut self, chat: ChatId, texts: HashMap<String, String>) {
        self.transcripts.entry(chat).or_default().extend(texts);
    }

    /// A transcript that finished, or why it could not be made: the wait
    /// ends under the id the app asked with, the text goes where the chat
    /// is now. One asked for as a reply goes to the composer next frame,
    /// where the context the composer needs is at hand.
    pub(super) fn transcript_done(
        &mut self,
        asked: ChatId,
        chat: ChatId,
        message: String,
        result: Result<String, String>,
    ) {
        let wants_reply = self
            .transcribing
            .remove(&(asked.clone(), message.clone()))
            .unwrap_or(false);
        match result {
            Ok(text) => {
                if wants_reply {
                    // Also under the asked id, so the queued reply finds it
                    // rather than asking OpenRouter again.
                    self.transcripts
                        .entry(asked.clone())
                        .or_default()
                        .insert(message.clone(), text.clone());
                    self.actions.push(Action::Transcribe {
                        chat: asked,
                        message: message.clone(),
                        reply: true,
                    });
                }
                self.transcripts
                    .entry(chat)
                    .or_default()
                    .insert(message, text);
            }
            Err(error) => self.toast_error(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = "fixture@s.whatsapp.net";

    fn app() -> App {
        let root =
            std::env::temp_dir().join(format!("zapfast-transcription-{}", std::process::id()));
        App::headless(crate::paths::AppDirs::under(&root), Default::default()).0
    }

    fn known(app: &mut App, text: &str) {
        app.transcripts
            .entry(CHAT.into())
            .or_default()
            .insert("note".into(), text.into());
    }

    fn reply(app: &mut App, ctx: &egui::Context) {
        app.apply(
            Action::Transcribe {
                chat: CHAT.into(),
                message: "note".into(),
                reply: true,
            },
            ctx,
        );
    }

    #[test]
    fn a_known_transcript_starts_a_reply_with_it() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.open_chat = Some(CHAT.into());
        known(&mut app, "See you at six.");
        reply(&mut app, &ctx);
        assert_eq!(app.composer, "See you at six.");
        assert_eq!(app.reply_to.as_ref().map(|to| to.id.as_str()), Some("note"));
        assert!(app.focus_composer);
        assert!(app.transcribing.is_empty(), "nothing is sent to OpenRouter");
    }

    #[test]
    fn typed_text_stays_and_the_transcript_follows_it() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.open_chat = Some(CHAT.into());
        app.composer = "You said:".into();
        known(&mut app, "See you at six.");
        reply(&mut app, &ctx);
        assert_eq!(app.composer, "You said: See you at six.");
    }

    #[test]
    fn a_reply_waits_for_a_transcript_on_its_way() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.open_chat = Some(CHAT.into());
        app.transcribing.insert((CHAT.into(), "note".into()), false);
        reply(&mut app, &ctx);
        assert!(app.transcribing[&(CHAT.into(), "note".into())]);
        assert!(app.composer.is_empty());

        app.transcript_done(
            CHAT.into(),
            CHAT.into(),
            "note".into(),
            Ok("On my way.".into()),
        );
        assert!(app.transcribing.is_empty());
        let queued = std::mem::take(&mut app.actions);
        assert!(queued.contains(&Action::Transcribe {
            chat: CHAT.into(),
            message: "note".into(),
            reply: true,
        }));
        for action in queued {
            app.apply(action, &ctx);
        }
        assert_eq!(app.composer, "On my way.");
        assert_eq!(app.reply_to.as_ref().map(|to| to.id.as_str()), Some("note"));
    }

    #[test]
    fn a_plain_transcript_does_not_touch_the_composer() {
        let mut app = app();
        app.open_chat = Some(CHAT.into());
        app.transcribing.insert((CHAT.into(), "note".into()), false);
        app.transcript_done(CHAT.into(), CHAT.into(), "note".into(), Ok("Hello.".into()));
        assert!(app.actions.is_empty());
        assert!(app.composer.is_empty());
        assert_eq!(app.transcripts[CHAT]["note"], "Hello.");
    }

    #[test]
    fn a_reply_for_a_chat_no_longer_open_leaves_the_composer_alone() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.open_chat = Some("other@s.whatsapp.net".into());
        known(&mut app, "See you at six.");
        reply(&mut app, &ctx);
        assert!(app.composer.is_empty());
        assert!(app.reply_to.is_none());
    }
}
