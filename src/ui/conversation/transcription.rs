//! Voice note transcripts in the conversation (this fork's feature): the
//! "Transcribe" and "Reply with transcript" menu items and the text under
//! the voice player.

use super::*;

/// Whether the message has a transcript to draw as its body.
pub(super) fn has_transcript(view: &View<'_>, message: &Message) -> bool {
    view.transcripts
        .is_some_and(|texts| texts.contains_key(&message.id))
}

fn pending(view: &View<'_>, message: &Message) -> bool {
    view.transcribing
        .contains_key(&(view.chat.id.clone(), message.id.clone()))
}

/// For a downloaded voice note: "Transcribe" while it has no transcript
/// (greyed out as "Transcribing…" while OpenRouter works on it), and
/// "Reply with transcript", which puts the transcript in the composer as a
/// reply to the note for the person to check and send.
pub(super) fn menu_item(
    ui: &mut egui::Ui,
    view: &View<'_>,
    message: &Message,
    origin: MenuOrigin,
    actions: &mut Vec<Action>,
) {
    let Content::Audio {
        media,
        voice_note: true,
        ..
    } = &message.content
    else {
        return;
    };
    if media.path.is_none() {
        return;
    }
    let transcribe = |reply| Action::Transcribe {
        chat: view.chat.id.clone(),
        message: message.id.clone(),
        reply,
    };
    let pending = pending(view, message);
    if !has_transcript(view, message) {
        let label = if pending {
            crate::i18n::gettext(view.locale, "Transcribing…")
        } else {
            crate::i18n::gettext(view.locale, "Transcribe")
        };
        if widgets::menu_item_enabled(ui, &view.palette, Some(Icon::FileText), &label, !pending) {
            actions.push(transcribe(false));
            ui.close();
        }
    }
    // Asking while the transcript is on its way only adds the reply.
    if widgets::menu_item(
        ui,
        &view.palette,
        Some(Icon::Reply),
        &crate::i18n::gettext(view.locale, "Reply with transcript"),
    ) {
        // A starred row has no composer: open the chat at the note first,
        // as the menu's Reply does.
        if matches!(origin, MenuOrigin::List) {
            actions.push(Action::OpenMessage {
                chat: view.chat.id.clone(),
                message: message.id.clone(),
            });
        }
        actions.push(transcribe(true));
        ui.close();
    }
}

/// Draws the transcript under the voice player like a caption, selectable
/// and with the time and ticks after it, or a note while it is on its way.
/// Returns the footer slot: the transcript's, or the player's `footer`.
pub(super) fn below_player(
    ui: &mut egui::Ui,
    view: &View<'_>,
    message: &Message,
    width: f32,
    reserve: f32,
    footer: Option<Rect>,
    actions: &mut Vec<Action>,
) -> Option<Rect> {
    if let Some(text) = view.transcripts.and_then(|texts| texts.get(&message.id)) {
        ui.add_space(4.0);
        return rich_body(
            ui,
            view,
            message,
            text,
            width,
            Some(reserve),
            Some(width),
            actions,
        );
    }
    if pending(view, message) {
        ui.add_space(6.0);
        widgets::rich_text(
            ui,
            &crate::i18n::gettext(view.locale, "Transcribing…"),
            theme::regular(12.0),
            view.palette.secondary,
        );
    }
    footer
}
