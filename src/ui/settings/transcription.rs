//! Settings for voice note transcripts (this fork's feature).

use super::*;

/// OpenRouter's key and model for voice message transcripts. The key goes
/// to the OS keyring and is never shown again; only its status is.
pub(super) fn section(locale: Locale, palette: Palette) -> Section {
    use crate::transcribe::KeyStatus;
    let mut section = Section::new(translated(locale, "Voice message transcription"));
    section.row(
        translated(locale, "OpenRouter API key"),
        translated(
            locale,
            "Transcribe sends that voice message to OpenRouter and the model's provider. The key is kept in the system keyring.",
        ),
        move |ui, app| {
            let id = egui::Id::unique("settings-openrouter-key");
            let mut draft: String = ui.data_mut(|data| data.get_temp(id).unwrap_or_default());
            let status = crate::transcribe::key_status(ui.ctx());
            let hint = match &status {
                KeyStatus::Saved => crate::i18n::gettext(app.locale, "Saved. Paste a new key to replace it"),
                _ => crate::i18n::gettext(app.locale, "Paste your key"),
            };
            let response = ui.add(
                egui::TextEdit::singleline(&mut draft)
                    .font(theme::regular(13.0))
                    .text_color(palette.text)
                    .desired_width(220.0)
                    .hint_text(hint)
                    .password(true),
            );
            // Enter or Save keeps the key; Escape drops what was typed. Only
            // leaving the field does neither, so a stray click saves nothing.
            let left = response.lost_focus();
            let escaped = left && ui.input(|input| input.key_pressed(egui::Key::Escape));
            if escaped {
                draft.clear();
            }
            let typed = !draft.trim().is_empty();
            let entered = left && typed && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let clicked = typed
                && ui
                    .small_button(crate::i18n::gettext(app.locale, "Save"))
                    .clicked();
            let saving = entered || clicked;
            if saving {
                crate::transcribe::save_key_in_background(
                    zeroize::Zeroizing::new(std::mem::take(&mut draft)),
                    ui.ctx(),
                );
            }
            if status == KeyStatus::Saved
                && !typed
                && ui
                    .small_button(crate::i18n::gettext(app.locale, "Remove"))
                    .clicked()
            {
                crate::transcribe::save_key_in_background(Default::default(), ui.ctx());
            }
            let note = match &status {
                KeyStatus::Unknown | KeyStatus::Checking => None,
                KeyStatus::Missing => {
                    Some(crate::i18n::gettext(app.locale, "No key saved").to_string())
                }
                KeyStatus::Saving => Some(crate::i18n::gettext(app.locale, "Saving…").to_string()),
                KeyStatus::Saved => None,
                KeyStatus::Failed(error) => Some(error.clone()),
            };
            if let Some(note) = note {
                ui.label(egui::RichText::new(note).color(palette.secondary).size(12.0));
            }
            if draft.is_empty() {
                ui.data_mut(|data| data.remove::<String>(id));
            } else {
                ui.data_mut(|data| data.insert_temp(id, draft));
            }
        },
    );
    section.row(
        translated(locale, "Transcription model"),
        translated(
            locale,
            "An OpenRouter speech-to-text model id. Leave empty for the default.",
        ),
        move |ui, app| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut app.settings.transcription_model)
                    .font(theme::regular(13.0))
                    .text_color(palette.text)
                    .desired_width(220.0)
                    .hint_text(crate::transcribe::DEFAULT_MODEL),
            );
            if response.changed() {
                app.actions.push(Action::SettingsChanged);
            }
        },
    );
    section
}

/// This fork never looks for updates (see [`crate::updates::ENABLED`]), so
/// its update switches would do nothing: leave them out.
pub(super) fn hide_update_rows(system: &mut Section) {
    if crate::updates::ENABLED {
        return;
    }
    system.entries.retain(|(row, _)| {
        !matches!(
            &*row.title.source,
            "Check for updates" | "Download updates automatically"
        )
    });
}
