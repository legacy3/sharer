//! What somebody has set in the accessibility settings of the desktop.
//!
//! X11 has no text size of its own, because its resolution for text already scales everything.

use std::{future::ready, pin::pin};

use ashpd::desktop::settings::{Contrast, Settings};
use futures_util::StreamExt as _;
use gpui_kit::{App, AsyncApp, Global};

use crate::ui::Legibility;

/// Where GNOME keeps its contrast. Older portals pass on only this.
const GNOME: (&str, &str) = ("org.gnome.desktop.a11y.interface", "high-contrast");

/// The last answer of the desktop portal.
struct HighContrast(bool);

impl Global for HighContrast {}

pub(in crate::app) fn legibility(cx: &App) -> Legibility {
    Legibility {
        text: cx.text_scale_factor(),
        is_high_contrast: cx
            .try_global::<HighContrast>()
            .is_some_and(|contrast| contrast.0),
        ..Legibility::default()
    }
}

/// Call `changed` as soon as the desktop says something new.
pub(in crate::app) fn watch_legibility(changed: fn(&mut App), cx: &App) {
    cx.on_text_scale_factor_change(move |cx| {
        // gpui does not draw anything after this call, but it does so after a task.
        cx.spawn(async move |cx| cx.update(changed)).detach();
    })
    .detach();
    cx.spawn(async move |cx| {
        // Without a portal, nobody can ask for a contrast on this desktop.
        let _ = watch_contrast(changed, cx).await;
    })
    .detach();
}

async fn watch_contrast(changed: fn(&mut App), cx: &mut AsyncApp) -> ashpd::Result<()> {
    let settings = Settings::new().await?;
    let mut updates = pin!(
        settings
            .receive_setting_changed()
            .await?
            .filter(|setting| ready(matches!(setting.key(), "contrast" | "high-contrast")))
    );

    loop {
        let is_high = wants_contrast(&settings).await;

        cx.update(|cx| {
            cx.set_global(HighContrast(is_high));
            changed(cx);
        });

        if updates.next().await.is_none() {
            break;
        }
    }

    Ok(())
}

async fn wants_contrast(settings: &Settings) -> bool {
    match settings.contrast().await {
        Ok(contrast) => contrast == Contrast::High,
        Err(_) => settings.read(GNOME.0, GNOME.1).await.unwrap_or(false),
    }
}
