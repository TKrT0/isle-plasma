//! Cards for the files tab: what is in the tray and the latest downloads and captures.
//! Nothing is watched: the list is read each time the tab opens, in its own thread.

use crate::events::{EventSink, SystemEvent};
use crate::notify_server::load_thumbnail;
use isle_core::{FileCard, TrayIcon, file_url_path, is_picture, path_file_url};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const RECENT: usize = 12;

/// Decoding a screenshot takes a while; each one is done once while it is listed.
static THUMBS: Mutex<Option<HashMap<(String, SystemTime), TrayIcon>>> = Mutex::new(None);

struct Found {
    path: String,
    kind: &'static str,
    changed: SystemTime,
}

/// Lists the cards at once, and again with the pictures if there are new ones to decode.
pub fn list(tray: Vec<String>, sink: &EventSink) {
    let mut found: Vec<Found> = tray
        .iter()
        .filter_map(|url| {
            let path = file_url_path(url)?;
            let changed = std::fs::metadata(&path).ok()?.modified().ok()?;
            let kind = "";
            Some(Found {
                path,
                kind,
                changed,
            })
        })
        .collect();
    let kept = found.len();
    let mut recent = recent(&places());
    recent.retain(|f| found.iter().all(|t| t.path != f.path));
    found.extend(recent);

    let old = THUMBS.lock().unwrap().take().unwrap_or_default();
    let key = |f: &Found| (f.path.clone(), f.changed);
    let cards = |thumbs: &HashMap<_, TrayIcon>| {
        let card = |(i, f): (usize, &Found)| FileCard {
            url: path_file_url(&f.path),
            name: f.path.rsplit('/').next().unwrap_or(&f.path).to_string(),
            detail: if i < kept {
                "Bandeja".to_string()
            } else {
                format!("{} · {}", f.kind, when(f.changed))
            },
            tray: i < kept,
            image: match thumbs.get(&key(f)) {
                Some(thumb) => thumb.clone(),
                None => TrayIcon::Named {
                    name: icon_name(Path::new(&f.path)).into(),
                    theme_path: String::new(),
                },
            },
        };
        SystemEvent::FilesListed(found.iter().enumerate().map(card).collect())
    };
    sink(cards(&old));
    let mut fresh = false;
    let mut thumbs = HashMap::new();
    for f in found.iter().filter(|f| is_picture(&f.path)) {
        let thumb = old.get(&key(f)).cloned().or_else(|| {
            fresh = true;
            load_thumbnail(&f.path)
        });
        if let Some(thumb) = thumb {
            thumbs.insert(key(f), thumb);
        }
    }
    if fresh {
        sink(cards(&thumbs));
    }
    *THUMBS.lock().unwrap() = Some(thumbs);
}

/// Where downloads and captures land: the pictures folder and its folder of captures.
fn places() -> Vec<(PathBuf, &'static str)> {
    let mut places = Vec::new();
    places.extend(dirs::download_dir().map(|d| (d, "Descarga")));
    if let Some(pictures) = dirs::picture_dir() {
        let inside = std::fs::read_dir(&pictures).into_iter().flatten().flatten();
        for dir in inside.filter(|e| e.path().is_dir()) {
            let name = dir.file_name().to_string_lossy().to_lowercase();
            if name.starts_with("captura") || name.starts_with("screenshot") {
                places.push((dir.path(), "Captura"));
            }
        }
        places.push((pictures, "Imagen"));
    }
    places
}

fn recent(places: &[(PathBuf, &'static str)]) -> Vec<Found> {
    let mut found = Vec::new();
    for (dir, kind) in places {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') || crate::downloads::is_partial(&name) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if let (true, Ok(changed), Some(path)) =
                (meta.is_file(), meta.modified(), entry.path().to_str())
            {
                found.push(Found {
                    path: path.to_string(),
                    kind,
                    changed,
                });
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.changed));
    found.truncate(RECENT);
    found
}

fn when(at: SystemTime) -> String {
    use isle_core::when::{from_epoch, moment_label};
    let epoch = |t: SystemTime| {
        t.duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
    };
    moment_label(from_epoch(epoch(at)), from_epoch(epoch(SystemTime::now())))
}

fn icon_name(path: &Path) -> &'static str {
    if path.is_dir() {
        return "folder";
    }
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    match ext.to_ascii_lowercase().as_str() {
        "pdf" => "application-pdf",
        "zip" | "gz" | "xz" | "zst" | "7z" | "rar" | "tar" | "deb" | "rpm" => "package-x-generic",
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "avif" => "image-x-generic",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "video-x-generic",
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => "audio-x-generic",
        "doc" | "docx" | "odt" => "x-office-document",
        "xls" | "xlsx" | "ods" | "csv" => "x-office-spreadsheet",
        "ppt" | "pptx" | "odp" => "x-office-presentation",
        _ => "text-x-generic",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_newest_finished_files() {
        let dir = std::env::temp_dir().join(format!("isle-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("carpeta")).unwrap();
        for (i, name) in ["viejo.pdf", "nuevo.zip", "a.part", ".oculto"]
            .iter()
            .enumerate()
        {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            let at = UNIX_EPOCH + std::time::Duration::from_secs(1_000 + i as u64);
            file.set_modified(at).unwrap();
        }
        let found = recent(&[(dir.clone(), "Descarga")]);
        std::fs::remove_dir_all(&dir).unwrap();
        let names: Vec<_> = found
            .iter()
            .map(|f| f.path.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(names, ["nuevo.zip", "viejo.pdf"]);
    }
}
