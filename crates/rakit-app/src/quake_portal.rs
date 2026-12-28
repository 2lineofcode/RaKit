//! Wayland compositors authorize shortcuts and decide window placement.
use super::Message;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use async_channel::{Receiver, Sender};
use futures_lite::{StreamExt, future};

fn trigger(chord: &str) -> Option<String> {
    super::hotkey(chord)?;
    let (mods, key) = chord.rsplit_once('+')?;
    let key = if key == "Backquote" { "grave" } else { key };
    Some(format!("{}+{key}", mods.to_uppercase()))
}

pub(super) async fn listen(chord: String, id: u32, send: Sender<Message>, stop: Receiver<()>) {
    let result = async {
        let portal = GlobalShortcuts::new().await?;
        let session = portal.create_session(Default::default()).await?;
        let events = async {
            let mut events = portal.receive_activated().await?;
            let preference = trigger(&chord);
            let shortcut =
                NewShortcut::new("quake", "RaKit Quake").preferred_trigger(preference.as_deref());
            let bound = portal
                .bind_shortcuts(&session, &[shortcut], None, Default::default())
                .await?
                .response()?;
            if !bound.shortcuts().iter().any(|s| s.id() == "quake") {
                return Ok(false);
            }
            let path = serde_json::to_value(&session).unwrap_or_default();
            while let Some(event) = events.next().await {
                if event.shortcut_id() == "quake"
                    && path.as_str() == Some(event.session_handle().as_str())
                {
                    let _ = send.try_send(Message::Toggle(id));
                }
            }
            Ok::<bool, ashpd::Error>(false)
        };
        let outcome = future::race(events, async {
            let _ = stop.recv().await;
            Ok(true)
        })
        .await;
        let _ = session.close().await;
        outcome
    }
    .await;
    if !matches!(result, Ok(true)) && !stop.is_closed() {
        let _ = send.try_send(Message::PortalFailed(id));
    }
}

#[test]
fn maps_modifiers_and_keysyms() {
    assert_eq!(
        trigger("Ctrl+Alt+Backquote").as_deref(),
        Some("CTRL+ALT+grave")
    );
    assert_eq!(trigger("Super+Shift+F2").as_deref(), Some("SUPER+SHIFT+F2"));
    assert!(trigger("X").is_none());
}
