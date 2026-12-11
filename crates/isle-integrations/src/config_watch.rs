use crate::events::{EventSink, SystemEvent};
use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tracing::{debug, warn};

/// Watches `~/.config/isle/config.toml` plus Punchi Dock / KDE theme files for live hot-reload.
/// Strictly ignores read/access/metadata events and debounces bursts so reading config files
/// can never trigger a self-reloading feedback loop.
pub struct ConfigWatcher {
    _watcher: RecommendedWatcher,
}

impl ConfigWatcher {
    pub fn start(sink: EventSink) -> Option<Self> {
        let config_dir = dirs::config_dir()?;
        let isle_dir = config_dir.join("isle");

        let watched_names: Vec<String> = vec![
            "config.toml".to_string(),
            "punchi-dock-quickshell.json".to_string(),
            "kdeglobals".to_string(),
            "plasma-org.kde.plasma.desktop-appletsrc".to_string(),
        ];

        let last_emit = Mutex::new(Instant::now() - Duration::from_secs(10));

        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            let Ok(event) = res else {
                return;
            };

            // ONLY react to actual writes, creates, renames, or removals — NEVER Access/Open/Close(NoWrite)!
            let is_write = matches!(
                event.kind,
                EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Name(_) | ModifyKind::Any)
                    | EventKind::Create(_)
                    | EventKind::Remove(_)
            );
            if !is_write {
                return;
            }

            let interesting = event.paths.iter().any(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| watched_names.iter().any(|w| w == name))
            });
            if !interesting {
                return;
            }

            // Light 60ms coalesce; trailing-edge 300ms debounce & diff check happen on the event loop.
            let now = Instant::now();
            if let Ok(mut guard) = last_emit.lock() {
                if now.duration_since(*guard) < Duration::from_millis(60) {
                    return;
                }
                *guard = now;
            }

            debug!(kind = ?event.kind, paths = ?event.paths, "detected theme/config write");
            sink(SystemEvent::ConfigOrThemeChanged);
        })
        .ok()?;

        for dir in [config_dir, isle_dir] {
            if dir.exists()
                && let Err(err) = watcher.watch(&dir, RecursiveMode::NonRecursive)
            {
                warn!("failed to watch {}: {err}", dir.display());
            }
        }

        Some(Self { _watcher: watcher })
    }
}
