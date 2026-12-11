//! Tray icon images: StatusNotifierItem pixmaps, or icon theme names resolved like KDE
//! does (the app's own path, the current theme and what it inherits, breeze, hicolor,
//! /usr/share/pixmaps), rendered with resvg (SVG) or tiny-skia (PNG). Results are cached
//! per icon and size, so a still tray costs nothing.

use isle_core::TrayIcon;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tiny_skia::{Pixmap, PixmapPaint, Transform};

#[derive(Default)]
pub(crate) struct IconLoader {
    cache: HashMap<(u64, u32), Option<Pixmap>>,
    themes: Option<Vec<PathBuf>>,
}

impl IconLoader {
    /// Square premultiplied pixmap of `size_px` for `icon`, or `None` if it cannot be found.
    pub fn get(&mut self, icon: &TrayIcon, size_px: u32) -> Option<&Pixmap> {
        let key = (icon_hash(icon), size_px);
        if !self.cache.contains_key(&key) {
            if self.cache.len() > 128 {
                self.cache.clear();
            }
            let pixmap = self.load(icon, size_px);
            self.cache.insert(key, pixmap);
        }
        self.cache.get(&key).and_then(Option::as_ref)
    }

    fn load(&mut self, icon: &TrayIcon, size: u32) -> Option<Pixmap> {
        match icon {
            TrayIcon::None => None,
            TrayIcon::Pixmap {
                width,
                height,
                rgba,
            } => {
                let mut data = rgba.clone();
                for px in data.as_chunks_mut::<4>().0 {
                    let a = px[3] as u16;
                    for c in &mut px[..3] {
                        *c = ((*c as u16 * a + 127) / 255) as u8;
                    }
                }
                let src = Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(*width, *height)?)?;
                Some(fit(&src, size))
            }
            TrayIcon::Named { name, theme_path } => {
                let path = self.find(name, theme_path, size)?;
                render_file(&path, size)
            }
        }
    }

    fn find(&mut self, name: &str, theme_path: &str, size: u32) -> Option<PathBuf> {
        if name.starts_with('/') {
            return Path::new(name).exists().then(|| PathBuf::from(name));
        }
        if !theme_path.is_empty()
            && let Some(p) = search_tree(Path::new(theme_path), name, 4)
        {
            return Some(p);
        }
        let themes = self.themes.get_or_insert_with(theme_dirs).clone();
        for theme in &themes {
            if let Some(p) = find_in_theme(theme, name, size) {
                return Some(p);
            }
        }
        ["svg", "png"]
            .iter()
            .map(|ext| PathBuf::from(format!("/usr/share/pixmaps/{name}.{ext}")))
            .find(|p| p.exists())
    }
}

fn icon_hash(icon: &TrayIcon) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match icon {
        TrayIcon::None => 0u8.hash(&mut h),
        TrayIcon::Pixmap {
            width,
            height,
            rgba,
        } => (width, height, rgba).hash(&mut h),
        TrayIcon::Named { name, theme_path } => (name, theme_path).hash(&mut h),
    }
    h.finish()
}

/// Theme directories to search, most specific first: the KDE icon theme and its
/// `Inherits` chain, then breeze and hicolor, in user then system locations.
fn theme_dirs() -> Vec<PathBuf> {
    let bases: Vec<PathBuf> = [
        dirs::data_dir().map(|d| d.join("icons")),
        dirs::home_dir().map(|d| d.join(".icons")),
        Some(PathBuf::from("/usr/share/icons")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let current =
        std::fs::read_to_string(dirs::config_dir().unwrap_or_default().join("kdeglobals"))
            .ok()
            .and_then(|kg| ini_value(&kg, "Icons", "Theme"))
            .unwrap_or_else(|| "breeze".to_string());

    let mut names = vec![current];
    let mut i = 0;
    while i < names.len() && names.len() < 12 {
        let name = names[i].clone();
        if let Some(index) = bases
            .iter()
            .map(|b| b.join(&name).join("index.theme"))
            .find(|p| p.exists())
            .and_then(|p| std::fs::read_to_string(p).ok())
            && let Some(inherits) = ini_value(&index, "Icon Theme", "Inherits")
        {
            for parent in inherits.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if !names.iter().any(|n| n == parent) {
                    names.push(parent.to_string());
                }
            }
        }
        i += 1;
    }
    for fallback in ["breeze", "hicolor"] {
        if !names.iter().any(|n| n == fallback) {
            names.push(fallback.to_string());
        }
    }
    names
        .iter()
        .flat_map(|n| bases.iter().map(move |b| b.join(n)))
        .filter(|p| p.is_dir())
        .collect()
}

/// `key=value` under `[group]` in an INI-style file.
fn ini_value(text: &str, group: &str, key: &str) -> Option<String> {
    let header = format!("[{group}]");
    let mut in_group = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_group = line == header;
        } else if in_group
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

/// Best file for `name` in one theme: scalable SVG first, else the PNG closest above `size`.
fn find_in_theme(theme: &Path, name: &str, size: u32) -> Option<PathBuf> {
    let index = std::fs::read_to_string(theme.join("index.theme")).ok();
    let dirs: Vec<(String, u32)> = match &index {
        Some(index) => ini_value(index, "Icon Theme", "Directories")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(|d| {
                let sz = ini_value(index, d, "Size")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                (d.to_string(), sz)
            })
            .collect(),
        None => return search_tree(theme, name, 3),
    };
    let mut best: Option<(u32, PathBuf)> = None;
    for (dir, dir_size) in &dirs {
        let svg = theme.join(dir).join(format!("{name}.svg"));
        if svg.exists() {
            return Some(svg);
        }
        let png = theme.join(dir).join(format!("{name}.png"));
        if png.exists() {
            // Prefer the smallest size ≥ target, else the largest below it.
            let score = if *dir_size >= size {
                *dir_size - size
            } else {
                10_000 + (size - dir_size)
            };
            if best.as_ref().is_none_or(|(s, _)| score < *s) {
                best = Some((score, png));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Depth-limited search for `name.svg` / `name.png` under `root`.
fn search_tree(root: &Path, name: &str, depth: u32) -> Option<PathBuf> {
    for ext in ["svg", "png"] {
        let p = root.join(format!("{name}.{ext}"));
        if p.exists() {
            return Some(p);
        }
    }
    if depth == 0 {
        return None;
    }
    let mut subdirs: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    // "scalable" and bigger sizes sort after small ones; reverse so they win.
    subdirs.sort();
    subdirs.reverse();
    subdirs.iter().find_map(|d| search_tree(d, name, depth - 1))
}

fn render_file(path: &Path, size: u32) -> Option<Pixmap> {
    let data = std::fs::read(path).ok()?;
    if path.extension().is_some_and(|e| e == "png") {
        let src = Pixmap::decode_png(&data).ok()?;
        return Some(fit(&src, size));
    }
    let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).ok()?;
    let svg = tree.size();
    let scale = size as f32 / svg.width().max(svg.height()).max(1.0);
    let mut pixmap = Pixmap::new(size, size)?;
    let dx = (size as f32 - svg.width() * scale) * 0.5;
    let dy = (size as f32 - svg.height() * scale) * 0.5;
    resvg::render(
        &tree,
        Transform::from_row(scale, 0.0, 0.0, scale, dx, dy),
        &mut pixmap.as_mut(),
    );
    Some(pixmap)
}

/// Scales `src` into a centred `size`×`size` square.
fn fit(src: &Pixmap, size: u32) -> Pixmap {
    let mut out = Pixmap::new(size.max(1), size.max(1)).expect("non-zero size");
    let scale = size as f32 / src.width().max(src.height()).max(1) as f32;
    let dx = (size as f32 - src.width() as f32 * scale) * 0.5;
    let dy = (size as f32 - src.height() as f32 * scale) * 0.5;
    out.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &PixmapPaint {
            quality: tiny_skia::FilterQuality::Bicubic,
            ..PixmapPaint::default()
        },
        Transform::from_row(scale, 0.0, 0.0, scale, dx, dy),
        None,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ini_values_by_group() {
        let ini = "[Icons]\nTheme=kora\n[Other]\nTheme=x\n";
        assert_eq!(ini_value(ini, "Icons", "Theme").as_deref(), Some("kora"));
        assert_eq!(ini_value(ini, "Missing", "Theme"), None);
    }

    #[test]
    fn premultiplies_pixmap_icons() {
        let icon = TrayIcon::Pixmap {
            width: 1,
            height: 1,
            rgba: vec![200, 100, 50, 128],
        };
        let px = IconLoader::default().get(&icon, 1).cloned().unwrap();
        let d = px.data();
        assert_eq!(d[3], 128);
        assert!(d[0] <= 101 && d[0] >= 99);
    }
}
