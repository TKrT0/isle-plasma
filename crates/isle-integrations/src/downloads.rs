//! Finished downloads. Browsers write to a partial file and rename it when it is complete;
//! that rename is the signal, so files merely saved or copied there never alert.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use inotify::{EventMask, Inotify, WatchMask};
use isle_core::{NotificationRecord, TrayIcon};
use std::path::Path;
use tracing::{debug, info, warn};

/// Suffixes of unfinished downloads: Chrome and relatives, Firefox, Opera, Epiphany.
const PARTIAL: [&str; 4] = [".crdownload", ".part", ".opdownload", ".wkdownload"];

pub(crate) fn is_partial(name: &str) -> bool {
    PARTIAL.iter().any(|s| name.ends_with(s))
}

pub async fn watch_downloads(sink: EventSink) {
    let Some(dir) = dirs::download_dir() else {
        return;
    };
    let Ok(inotify) = Inotify::init() else {
        return warn!("inotify unavailable: finished downloads are not announced");
    };
    let mask = WatchMask::MOVED_FROM | WatchMask::MOVED_TO | WatchMask::ONLYDIR;
    if let Err(err) = inotify.watches().add(&dir, mask) {
        return warn!("cannot watch {}: {err}", dir.display());
    }
    let Ok(mut events) = inotify.into_event_stream([0u8; 4096]) else {
        return;
    };
    info!(dir = %dir.display(), "announcing finished downloads");
    // The kernel reports both halves of a rename together, with the same cookie.
    let mut finishing = None;
    while let Some(Ok(event)) = events.next().await {
        let Some(name) = event.name.as_ref().and_then(|n| n.to_str()) else {
            continue;
        };
        if event.mask.contains(EventMask::MOVED_FROM) {
            finishing = is_partial(name).then_some(event.cookie);
        } else if finishing.take() == Some(event.cookie) && !is_partial(name) {
            debug!(name, "download finished");
            let (path, sink) = (dir.join(name), sink.clone());
            // Reading the size and a thumbnail touches the disk.
            tokio::task::spawn_blocking(move || {
                if let Some(record) = describe(&path) {
                    sink(SystemEvent::Downloaded(Box::new(record)));
                }
            });
        }
    }
}

fn describe(path: &Path) -> Option<NotificationRecord> {
    let size = std::fs::metadata(path).ok()?.len();
    let path = path.to_str()?;
    Some(NotificationRecord {
        app: "Descargas".into(),
        summary: path.rsplit('/').next()?.to_string(),
        body: format!("Descarga terminada · {}", human_size(size)),
        urls: vec![isle_core::path_file_url(path)],
        icon: TrayIcon::Named {
            name: "folder-download".into(),
            theme_path: String::new(),
        },
        image: isle_core::is_picture(path)
            .then(|| crate::notify_server::load_thumbnail(path))
            .flatten()
            .unwrap_or(TrayIcon::None),
        ..Default::default()
    })
}

fn human_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KB", "MB"] {
        if value < 1000.0 {
            return match unit {
                "B" => format!("{bytes} B"),
                _ => format!("{value:.0} {unit}"),
            };
        }
        value /= 1000.0;
    }
    format!("{value:.1} GB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_well() {
        assert_eq!(human_size(12), "12 B");
        assert_eq!(human_size(45_300), "45 KB");
        assert_eq!(human_size(3_200_000_000), "3.2 GB");
    }

    #[test]
    fn only_a_finished_partial_file_is_announced() {
        let dir = std::env::temp_dir().join(format!("isle-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("mi archivo.zip");
        std::fs::write(&file, b"hola").unwrap();
        let record = describe(&file).unwrap();
        assert_eq!(record.summary, "mi archivo.zip");
        assert_eq!(
            isle_core::file_url_path(&record.urls[0]).as_deref(),
            file.to_str()
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(describe(&file).is_none());
        assert!(is_partial("a.zip.crdownload") && is_partial("a.part") && !is_partial("a.zip"));
    }
}
