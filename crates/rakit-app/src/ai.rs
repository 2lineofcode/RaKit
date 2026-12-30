//! Provider configuration and instructions shared by the AI entry points.
use crate::prefs::Prefs;
use gpui::App;
use rakit_terminal::ai;

pub(crate) fn configured_provider(
    settings: &rakit_core::settings::AiSettings,
    cx: &App,
) -> Result<ai::Provider, &'static str> {
    if settings.codex {
        return Ok(ai::Provider::Codex {
            session: Prefs::get(cx).codex.clone(),
            model: settings.codex_model.clone(),
            effort: settings.effort.clone(),
        });
    }
    ai::Provider::http(&settings.url, settings.model.clone(), crate::ai_key::get)
}

/// `base` followed by the user's own instructions, if any.
pub(crate) fn with_instructions(base: &str, cx: &App) -> String {
    let own = &Prefs::get(cx).settings.ai_features.instructions;
    if own.is_empty() {
        base.to_owned()
    } else {
        format!("{base}\n\nThe user also asks: {own}")
    }
}
