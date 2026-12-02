//! Voice message transcripts from OpenRouter, kept so a note is never sent
//! twice. A transcript goes with its message: deleting the message, revoking
//! it or clearing its chat removes it.

use std::collections::HashMap;

use super::{Archive, Result, params};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS transcripts (
    chat TEXT NOT NULL,
    id TEXT NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (chat, id)
);
CREATE TRIGGER IF NOT EXISTS delete_transcripts AFTER DELETE ON messages BEGIN
    DELETE FROM transcripts WHERE chat = OLD.chat AND id = OLD.id;
END;";

impl Archive {
    /// The chat's transcripts by message id, for voice notes still shown.
    pub fn transcripts(&self, chat: &str) -> Result<HashMap<String, String>> {
        let mut statement = self.connection.prepare(
            "SELECT t.id, t.text FROM transcripts t
             JOIN messages m ON m.chat = t.chat AND m.id = t.id
             WHERE t.chat = ?1 AND json_valid(m.content)
               AND json_extract(m.content, '$.kind') = 'audio'",
        )?;
        let rows = statement.query_map(params![chat], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    }

    /// The saved transcript of one voice note still shown.
    pub fn transcript(&self, chat: &str, id: &str) -> Result<Option<String>> {
        let mut statement = self.connection.prepare(
            "SELECT t.text FROM transcripts t
             JOIN messages m ON m.chat = t.chat AND m.id = t.id
             WHERE t.chat = ?1 AND t.id = ?2 AND json_valid(m.content)
               AND json_extract(m.content, '$.kind') = 'audio'",
        )?;
        let mut rows = statement.query_map(params![chat, id], |row| row.get(0))?;
        rows.next().transpose()
    }

    /// Saves a transcript, replacing an earlier one. False when the message
    /// is no longer a voice or audio message, as after a revoke.
    pub fn set_transcript(&self, chat: &str, id: &str, text: &str) -> Result<bool> {
        let changed = self.connection.execute(
            "INSERT INTO transcripts (chat, id, text)
             SELECT chat, id, ?3 FROM messages
             WHERE chat = ?1 AND id = ?2 AND json_valid(content)
               AND json_extract(content, '$.kind') = 'audio'
             ON CONFLICT(chat, id) DO UPDATE SET text = excluded.text",
            params![chat, id, text],
        )?;
        Ok(changed > 0)
    }
}

#[cfg(test)]
mod tests {
    use crate::archive::Archive;

    fn file(archive: &Archive, chat: &str, id: &str, kind: &str) {
        archive
            .connection
            .execute(
                "INSERT INTO messages (chat, id, sender, from_me, timestamp, content, status)
                 VALUES (?1, ?2, 'them', 0, 1, ?3, 0)",
                super::params![chat, id, format!(r#"{{"kind":"{kind}"}}"#)],
            )
            .unwrap();
    }

    #[test]
    fn a_transcript_is_kept_for_its_voice_note() {
        let archive = Archive::in_memory().unwrap();
        file(&archive, "chat", "note", "audio");
        assert!(archive.set_transcript("chat", "note", "first").unwrap());
        assert!(archive.set_transcript("chat", "note", "Hello").unwrap());
        let transcripts = archive.transcripts("chat").unwrap();
        assert_eq!(transcripts.len(), 1);
        assert_eq!(transcripts["note"], "Hello");
        assert_eq!(
            archive.transcript("chat", "note").unwrap().as_deref(),
            Some("Hello")
        );
        assert_eq!(archive.transcript("chat", "other").unwrap(), None);
    }

    #[test]
    fn only_audio_messages_take_a_transcript() {
        let archive = Archive::in_memory().unwrap();
        file(&archive, "chat", "gone", "revoked");
        assert!(!archive.set_transcript("chat", "gone", "Hello").unwrap());
        assert!(!archive.set_transcript("chat", "missing", "Hello").unwrap());
        assert!(archive.transcripts("chat").unwrap().is_empty());
    }

    #[test]
    fn deleting_the_message_deletes_its_transcript() {
        let archive = Archive::in_memory().unwrap();
        file(&archive, "chat", "note", "audio");
        archive.set_transcript("chat", "note", "Hello").unwrap();
        archive
            .connection
            .execute("DELETE FROM messages WHERE chat = 'chat'", [])
            .unwrap();
        let left: i64 = archive
            .connection
            .query_row("SELECT COUNT(*) FROM transcripts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }
}
