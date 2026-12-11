//! Live reload: watches `~/.config/isle/config.toml` plus the KDE / Punchi Dock theme files.
//! inotify on the tokio reactor (no thread of its own), and only for finished writes and
//! renames: opening or reading a file in `~/.config` (apps do it constantly) wakes nothing.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use inotify::{Inotify, WatchMask};
use tracing::{debug, warn};

const WATCHED: [&str; 4] = [
    "config.toml",
    "punchi-dock-quickshell.json",
    "kdeglobals",
    "plasma-org.kde.plasma.desktop-appletsrc",
];

pub async fn watch_config(sink: EventSink) {
    let Some(config_dir) = dirs::config_dir() else {
        return;
    };
    let Ok(inotify) = Inotify::init() else {
        warn!("inotify unavailable: config changes need a restart");
        return;
    };
    // CLOSE_WRITE: edited in place; MOVED_TO: saved atomically (KConfig, most editors).
    let mask = WatchMask::CLOSE_WRITE | WatchMask::MOVED_TO | WatchMask::CREATE;
    for dir in [config_dir.clone(), config_dir.join("isle")] {
        if dir.exists()
            && let Err(err) = inotify.watches().add(&dir, mask)
        {
            warn!("failed to watch {}: {err}", dir.display());
        }
    }
    let Ok(mut events) = inotify.into_event_stream([0u8; 4096]) else {
        return;
    };
    // The event loop debounces (300 ms) and diffs the config, so bursts are harmless.
    while let Some(Ok(event)) = events.next().await {
        if event
            .name
            .as_ref()
            .and_then(|n| n.to_str())
            .is_some_and(|name| WATCHED.contains(&name))
        {
            debug!(name = ?event.name, "config/theme file written");
            sink(SystemEvent::ConfigOrThemeChanged);
        }
    }
}
