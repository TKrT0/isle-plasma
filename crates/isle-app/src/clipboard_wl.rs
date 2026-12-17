use isle_core::{ClipboardEntry, ClipboardKind, Flavor, PhoneOp};
use isle_integrations::AsyncPipeIo;
use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, warn};
use wayland_client::Proxy;
use wayland_client::backend::ObjectId;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_offer_v1::ExtDataControlOfferV1;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_source_v1::ExtDataControlSourceV1;

pub(crate) const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024; // 12 MiB per image
const MAX_TEXT_BYTES: usize = 1024 * 1024; // 1 MiB per text item
const MAX_TOTAL_BYTES: usize = 24 * 1024 * 1024; // 24 MiB global RAM budget across all clips
const MAX_ITEMS: usize = 100;
/// How much of a long text a search looks in.
const MAX_SEARCH_CHARS: usize = 2000;
const CLIP_IO_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub struct CapturedClip {
    pub kind: ClipboardKind,
    pub preview: String,
    pub hash: u64,
    pub payloads: Vec<(String, Arc<Vec<u8>>)>,
}

#[derive(Debug, Clone)]
pub struct StoredClip {
    pub id: i32,
    pub kind: ClipboardKind,
    pub preview: String,
    pub hash: u64,
    pub payloads: Vec<(String, Arc<Vec<u8>>)>,
    pub pinned: bool,
    search: Arc<str>,
    flavor: Flavor,
    /// If seeded from Klipper D-Bus before native capture, holds Klipper's index for fallback copy.
    pub klipper_fallback_idx: Option<i32>,
}

impl StoredClip {
    fn new(id: i32, clip: CapturedClip) -> Self {
        let text = clip.text().unwrap_or(clip.preview.as_str().into());
        let start: String = text.chars().take(MAX_SEARCH_CHARS).collect();
        Self {
            id,
            search: isle_core::clip::fold(&start).into(),
            flavor: match clip.kind {
                ClipboardKind::Text => isle_core::clip::flavor(&text),
                _ => Flavor::Plain,
            },
            kind: clip.kind,
            preview: clip.preview,
            hash: clip.hash,
            payloads: clip.payloads,
            pinned: false,
            klipper_fallback_idx: None,
        }
    }

    pub fn text(&self) -> Option<std::borrow::Cow<'_, str>> {
        plain_text(&self.payloads)
    }
}

impl CapturedClip {
    fn text(&self) -> Option<std::borrow::Cow<'_, str>> {
        plain_text(&self.payloads)
    }
}

fn plain_text(payloads: &[(String, Arc<Vec<u8>>)]) -> Option<std::borrow::Cow<'_, str>> {
    let (_, bytes) = payloads.iter().find(|(m, _)| m.starts_with("text/plain"))?;
    Some(String::from_utf8_lossy(bytes))
}

/// How to send a clip to the phone: files and links as such, the rest as text. A picture
/// becomes a file first.
pub fn phone_op(clip: &StoredClip) -> Result<PhoneOp, String> {
    let text = clip.text().unwrap_or_default();
    match clip.kind {
        ClipboardKind::Files => {
            let list = clip.payloads.iter().find(|(m, _)| m == "text/uri-list");
            let list = list.map(|(_, b)| String::from_utf8_lossy(b).into_owned());
            let urls: Vec<String> = list
                .iter()
                .flat_map(|l| l.lines().map(str::trim))
                .filter(|l| l.starts_with("file://"))
                .map(String::from)
                .collect();
            if urls.is_empty() {
                return Err("No hay ningún archivo".into());
            }
            Ok(PhoneOp::Urls(urls))
        }
        ClipboardKind::Image => {
            let picture = clip.payloads.iter().find(|(m, _)| m.starts_with("image/"));
            let (mime, data) = picture.ok_or("La imagen ya no está")?;
            let path = picture_file(mime, data).map_err(|err| err.to_string())?;
            let url = isle_core::path_file_url(&path.to_string_lossy());
            Ok(PhoneOp::Urls(vec![url]))
        }
        ClipboardKind::Text if clip.flavor == Flavor::Link => {
            Ok(PhoneOp::Urls(vec![text.trim().to_string()]))
        }
        ClipboardKind::Text => Ok(PhoneOp::Text(text.into_owned())),
    }
}

/// Writes it to the session's private folder, gone at logout; only the last one is kept.
fn picture_file(mime: &str, data: &[u8]) -> std::io::Result<std::path::PathBuf> {
    let run = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| std::io::Error::other("Sin XDG_RUNTIME_DIR"))?;
    let dir = std::path::Path::new(&run).join("isle-phone");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir)?;
    let ext = match mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => "png",
    };
    let name = isle_core::clock::now().format("Imagen %Y-%m-%d %H.%M.%S");
    let path = dir.join(format!("{name}.{ext}"));
    std::fs::write(&path, data)?;
    Ok(path)
}

pub struct WaylandClipboardStore {
    next_id: i32,
    items: Vec<StoredClip>,
    pending_offers: HashMap<ObjectId, Vec<String>>,
    pub active_sources: HashMap<ObjectId, (i32, ExtDataControlSourceV1)>,
    last_served_hash: Option<u64>,
    /// What the clipboard holds now, if isle kept it: never a password.
    current: Option<u64>,
}

impl WaylandClipboardStore {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            items: Vec::new(),
            pending_offers: HashMap::new(),
            active_sources: HashMap::new(),
            last_served_hash: None,
            current: None,
        }
    }

    /// The item to offer again when the app it was copied from closes.
    pub fn orphaned(&self) -> Option<i32> {
        let hash = self.current?;
        self.items.iter().find(|it| it.hash == hash).map(|it| it.id)
    }

    pub fn register_offer(&mut self, offer: &ExtDataControlOfferV1) {
        self.pending_offers.insert(offer.id(), Vec::new());
    }

    pub fn add_offer_mime(&mut self, offer: &ExtDataControlOfferV1, mime: String) {
        if let Some(list) = self.pending_offers.get_mut(&offer.id()) {
            list.push(mime);
        }
    }

    pub fn take_offer_mimes(&mut self, offer: &ExtDataControlOfferV1) -> Vec<String> {
        self.pending_offers.remove(&offer.id()).unwrap_or_default()
    }

    /// Starts an asynchronous non-blocking read of the selected Wayland offer via OS pipe
    /// on the shared Tokio runtime with a hard 2s timeout (zero OS threads spawned).
    pub fn begin_capture<F>(
        &mut self,
        offer: ExtDataControlOfferV1,
        pipe_io: &AsyncPipeIo,
        on_captured: F,
    ) where
        F: FnOnce(CapturedClip) + Send + 'static,
    {
        self.current = None;
        let mimes = self.take_offer_mimes(&offer);
        if mimes.is_empty() {
            offer.destroy();
            return;
        }

        // Security: never store password manager clipboard items.
        if mimes
            .iter()
            .any(|m| m.eq_ignore_ascii_case("x-kde-passwordManagerHint"))
        {
            debug!("ignoring password manager clipboard selection");
            offer.destroy();
            return;
        }

        let Some((kind, chosen_mime, max_bytes)) = pick_best_mime(&mimes) else {
            offer.destroy();
            return;
        };

        let Ok((reader, writer)) = std::io::pipe() else {
            warn!("failed to create OS pipe for clipboard capture");
            offer.destroy();
            return;
        };

        offer.receive(chosen_mime.clone(), writer.as_fd());
        // Drop write end in this process immediately so reader sees EOF when source app finishes.
        drop(writer);
        offer.destroy();

        let read_fd: OwnedFd = reader.into();
        pipe_io.read_pipe_bounded(read_fd, max_bytes, CLIP_IO_TIMEOUT, move |maybe_buf| {
            let Some(buf) = maybe_buf else {
                debug!(mime = %chosen_mime, "clipboard pipe timed out, empty, or oversized");
                return;
            };
            if let Some(clip) = build_captured_clip(kind, &chosen_mime, buf) {
                on_captured(clip);
            }
        });
    }

    /// Inserts a newly captured native Wayland item at the front (deduplicating by content hash).
    pub fn push_captured(&mut self, clip: CapturedClip) -> bool {
        self.current = Some(clip.hash);
        if self.last_served_hash == Some(clip.hash) {
            self.last_served_hash = None;
            // Move existing item to top if already present
            if let Some(pos) = self.items.iter().position(|it| it.hash == clip.hash) {
                let existing = self.items.remove(pos);
                self.items.insert(0, existing);
                return true;
            }
        }

        if let Some(pos) = self.items.iter().position(|it| it.hash == clip.hash) {
            let mut existing = self.items.remove(pos);
            // A pinned picture keeps what it was pinned with.
            if !existing.pinned {
                existing = StoredClip::new(existing.id, clip);
            }
            self.items.insert(0, existing);
            return true;
        }

        let id = self.next_id;
        self.next_id += 1;
        self.items.insert(0, StoredClip::new(id, clip));
        while self.items.len() > MAX_ITEMS && self.evict().is_some() {}
        self.enforce_memory_budget();
        true
    }

    /// Drops the oldest item that is not pinned, never the newest.
    fn evict(&mut self) -> Option<StoredClip> {
        let oldest = self.items.iter().rposition(|it| !it.pinned)?;
        (oldest > 0).then(|| self.items.remove(oldest))
    }

    /// Brings back a pinned item.
    pub fn restore(&mut self, pin: isle_core::storage::Pin) {
        let kind = match pin.mime.as_str() {
            "text/uri-list" => ClipboardKind::Files,
            mime if mime.starts_with("image/") => ClipboardKind::Image,
            _ => ClipboardKind::Text,
        };
        if let Some(clip) = build_captured_clip(kind, &pin.mime, pin.data) {
            let mut item = StoredClip::new(self.next_id, clip);
            self.next_id += 1;
            item.pinned = true;
            item.hash = pin.hash;
            self.items.insert(0, item);
        }
    }

    /// Pins or unpins, and returns the item as it is now.
    pub fn toggle_pin(&mut self, id: i32) -> Option<&StoredClip> {
        let item = self.items.iter_mut().find(|it| it.id == id)?;
        if item.payloads.is_empty() {
            return None;
        }
        item.pinned = !item.pinned;
        Some(item)
    }

    pub fn delete(&mut self, id: i32) -> Option<StoredClip> {
        let at = self.items.iter().position(|it| it.id == id)?;
        Some(self.items.remove(at))
    }

    fn enforce_memory_budget(&mut self) {
        let item_bytes = |it: &StoredClip| -> usize {
            // Multiple MIME entries often share the same Arc<Vec<u8>>; count distinct buffers once.
            let mut seen = Vec::with_capacity(it.payloads.len());
            let mut total = 0usize;
            for (_, arc) in &it.payloads {
                let ptr = Arc::as_ptr(arc) as usize;
                if !seen.contains(&ptr) {
                    seen.push(ptr);
                    total += arc.len();
                }
            }
            total
        };

        let mut total: usize = self.items.iter().map(&item_bytes).sum();
        while total > MAX_TOTAL_BYTES && self.items.len() > 1 {
            let Some(evicted) = self.evict() else {
                break;
            };
            total = total.saturating_sub(item_bytes(&evicted));
        }
    }

    /// Seeds initial text items from Klipper only when the native store is still empty.
    pub fn seed_from_klipper_if_empty(&mut self, entries: &[ClipboardEntry]) -> bool {
        if self.items.iter().any(|it| !it.pinned) || entries.is_empty() {
            return false;
        }
        for entry in entries.iter().take(6) {
            let id = self.next_id;
            self.next_id += 1;
            let bytes = Arc::new(entry.preview.as_bytes().to_vec());
            let hash = fnv1a_hash(&bytes);
            self.items.push(StoredClip {
                id,
                kind: ClipboardKind::Text,
                preview: entry.preview.clone(),
                hash,
                payloads: Vec::new(),
                pinned: false,
                search: entry.search.clone(),
                flavor: Flavor::Plain,
                klipper_fallback_idx: Some(entry.index),
            });
        }
        true
    }

    pub fn ui_entries(&self) -> Vec<ClipboardEntry> {
        self.items
            .iter()
            .map(|it| ClipboardEntry {
                index: it.id,
                kind: it.kind,
                preview: it.preview.clone(),
                search: it.search.clone(),
                flavor: it.flavor,
                pinned: it.pinned,
                full: !it.payloads.is_empty(),
            })
            .collect()
    }

    pub fn get_by_id(&self, id: i32) -> Option<&StoredClip> {
        self.items.iter().find(|it| it.id == id)
    }

    pub fn mark_served(&mut self, id: i32) {
        if let Some(pos) = self.items.iter().position(|it| it.id == id) {
            let item = self.items.remove(pos);
            self.last_served_hash = Some(item.hash);
            self.items.insert(0, item);
        }
    }

    pub fn clear(&mut self) {
        self.items.retain(|it| it.pinned);
        self.last_served_hash = None;
        self.current = None;
    }

    /// Serves requested MIME bytes into the Wayland paste pipe asynchronously (with timeout).
    pub fn handle_send(
        &self,
        source_id: &ObjectId,
        mime_type: &str,
        fd: OwnedFd,
        pipe_io: &AsyncPipeIo,
    ) {
        let Some(&(clip_id, _)) = self.active_sources.get(source_id) else {
            return;
        };
        let Some(clip) = self.get_by_id(clip_id) else {
            return;
        };
        let data = clip
            .payloads
            .iter()
            .find(|(m, _)| m == mime_type)
            .or_else(|| clip.payloads.first())
            .map(|(_, bytes)| Arc::clone(bytes));

        let Some(bytes) = data else {
            return;
        };

        pipe_io.write_pipe_all(fd, bytes, CLIP_IO_TIMEOUT);
    }

    pub fn handle_cancelled(&mut self, source_id: &ObjectId) {
        if let Some((_, source)) = self.active_sources.remove(source_id) {
            source.destroy();
        }
    }
}

fn pick_best_mime(mimes: &[String]) -> Option<(ClipboardKind, String, usize)> {
    // 1. Files copied from Dolphin / file managers
    if mimes.iter().any(|m| m == "text/uri-list") {
        return Some((
            ClipboardKind::Files,
            "text/uri-list".to_string(),
            MAX_TEXT_BYTES,
        ));
    }

    // 2. Images (Spectacle screenshots, browser Copy Image, GIMP, etc.)
    for preferred in ["image/png", "image/jpeg", "image/webp"] {
        if mimes.iter().any(|m| m == preferred) {
            return Some((ClipboardKind::Image, preferred.to_string(), MAX_IMAGE_BYTES));
        }
    }

    // 3. Plain UTF-8 text
    for preferred in ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"] {
        if mimes.iter().any(|m| m == preferred) {
            return Some((ClipboardKind::Text, preferred.to_string(), MAX_TEXT_BYTES));
        }
    }

    None
}

/// Clipboard item for a notification's attached file: the file itself (`text/uri-list`
/// and friends) plus, for images, the pixels first. Hashed like its `text/uri-list`, which
/// is what the capture reads back from our own selection, so it is not stored twice.
pub fn file_clip(url: &str, image: Option<(&str, Vec<u8>)>) -> Option<CapturedClip> {
    let mut clip = build_captured_clip(
        ClipboardKind::Files,
        "text/uri-list",
        format!("{url}\r\n").into_bytes(),
    )?;
    if let Some((mime, bytes)) = image {
        clip.kind = ClipboardKind::Image;
        clip.preview = format_image_preview(mime, &bytes);
        clip.payloads.insert(0, (mime.to_string(), Arc::new(bytes)));
    }
    Some(clip)
}

pub fn text_clip(text: &str) -> Option<CapturedClip> {
    build_captured_clip(
        ClipboardKind::Text,
        "text/plain;charset=utf-8",
        text.as_bytes().to_vec(),
    )
}

fn build_captured_clip(kind: ClipboardKind, mime: &str, raw: Vec<u8>) -> Option<CapturedClip> {
    let hash = fnv1a_hash(&raw);
    match kind {
        ClipboardKind::Image => {
            let preview = format_image_preview(mime, &raw);
            let arc = Arc::new(raw);
            Some(CapturedClip {
                kind,
                preview,
                hash,
                payloads: vec![(mime.to_string(), arc)],
            })
        }
        ClipboardKind::Files => {
            let text = String::from_utf8_lossy(&raw).into_owned();
            let uris: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .collect();
            if uris.is_empty() {
                return None;
            }
            let preview = if uris.len() == 1 {
                uris[0]
                    .rsplit('/')
                    .next()
                    .unwrap_or(uris[0])
                    .replace("%20", " ")
            } else {
                format!("{} archivos", uris.len())
            };

            let uri_bytes = Arc::new(raw);
            let gnome_payload = Arc::new(format!("copy\n{}", uris.join("\n")).into_bytes());
            let plain_paths: Vec<String> = uris
                .iter()
                .map(|u| u.strip_prefix("file://").unwrap_or(u).replace("%20", " "))
                .collect();
            let plain_bytes = Arc::new(plain_paths.join("\n").into_bytes());

            Some(CapturedClip {
                kind,
                preview,
                hash,
                payloads: vec![
                    ("text/uri-list".to_string(), uri_bytes),
                    ("x-special/gnome-copied-files".to_string(), gnome_payload),
                    (
                        "text/plain;charset=utf-8".to_string(),
                        Arc::clone(&plain_bytes),
                    ),
                    ("text/plain".to_string(), plain_bytes),
                ],
            })
        }
        ClipboardKind::Text => {
            let text = String::from_utf8_lossy(&raw).into_owned();
            let preview = normalize_text(&text);
            if preview.is_empty() {
                return None;
            }
            let arc = Arc::new(raw);
            Some(CapturedClip {
                kind,
                preview,
                hash,
                payloads: vec![
                    ("text/plain;charset=utf-8".to_string(), Arc::clone(&arc)),
                    ("text/plain".to_string(), Arc::clone(&arc)),
                    ("UTF8_STRING".to_string(), arc),
                ],
            })
        }
    }
}

fn format_image_preview(mime: &str, bytes: &[u8]) -> String {
    let fmt = match mime {
        "image/png" => "PNG",
        "image/jpeg" => "JPEG",
        "image/webp" => "WEBP",
        _ => "IMG",
    };
    // PNG IHDR header: bytes 0..8 signature, 16..20 width BE, 20..24 height BE
    if mime == "image/png" && bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if w > 0 && h > 0 {
            return format!("Imagen {fmt} · {w}×{h}");
        }
    }
    let kb = (bytes.len() / 1024).max(1);
    format!("Imagen {fmt} · {kb} KB")
}

fn normalize_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(96));
    let mut prev_space = true;
    for ch in raw.chars() {
        let c = if ch == '\n' || ch == '\r' || ch == '\t' {
            ' '
        } else {
            ch
        };
        if c.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(c);
            prev_space = false;
        }
        if out.chars().count() >= 84 {
            break;
        }
    }
    out.trim().to_string()
}

fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_png_dimensions_for_image_preview() {
        let mut fake_png = vec![0u8; 24];
        fake_png[0..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        fake_png[16..20].copy_from_slice(&1920u32.to_be_bytes());
        fake_png[20..24].copy_from_slice(&1080u32.to_be_bytes());
        assert_eq!(
            format_image_preview("image/png", &fake_png),
            "Imagen PNG · 1920×1080"
        );
    }

    #[test]
    fn clips_go_to_the_phone_as_what_they_are() {
        let sent = |clip| phone_op(&StoredClip::new(1, clip));
        let link = "https://kde.org/a?b=1";
        assert_eq!(
            sent(text_clip(link).unwrap()),
            Ok(PhoneOp::Urls(vec![link.into()]))
        );
        assert_eq!(
            sent(text_clip("  dos\nlíneas ").unwrap()),
            Ok(PhoneOp::Text("  dos\nlíneas ".into()))
        );
        let two = ["file:///a%20b.pdf", "file:///c"];
        assert_eq!(
            sent(file_clip(&two.join("\r\n"), None).unwrap()),
            Ok(PhoneOp::Urls(two.map(String::from).to_vec()))
        );
    }

    #[test]
    fn pinned_items_survive_clearing_and_crowding() {
        let mut store = WaylandClipboardStore::new();
        store.push_captured(text_clip("https://kde.org").unwrap());
        let id = store.ui_entries()[0].index;
        let pin = store.toggle_pin(id).unwrap();
        assert!(pin.pinned);
        let (mime, data) = pin.payloads[0].clone();
        let hash = pin.hash;
        for i in 0..MAX_ITEMS + 20 {
            store.push_captured(text_clip(&format!("n{i}")).unwrap());
        }
        assert_eq!(store.ui_entries().len(), MAX_ITEMS);
        assert!(store.orphaned().is_some());
        store.clear();
        assert_eq!(store.ui_entries().len(), 1);
        assert_eq!(store.orphaned(), None);

        // After a restart: the same item, not a second one when copied again.
        let mut store = WaylandClipboardStore::new();
        let data = data.to_vec();
        store.restore(isle_core::storage::Pin { hash, mime, data });
        store.push_captured(text_clip("https://kde.org").unwrap());
        let entries = store.ui_entries();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].pinned && entries[0].flavor == Flavor::Link);
    }

    #[test]
    fn deduplicates_identical_clips() {
        let mut store = WaylandClipboardStore::new();
        let c1 = build_captured_clip(ClipboardKind::Text, "text/plain", b"hola".to_vec()).unwrap();
        let c2 = build_captured_clip(ClipboardKind::Text, "text/plain", b"mundo".to_vec()).unwrap();
        let c3 = build_captured_clip(ClipboardKind::Text, "text/plain", b"hola".to_vec()).unwrap();
        store.push_captured(c1);
        store.push_captured(c2);
        store.push_captured(c3);
        let ui = store.ui_entries();
        assert_eq!(ui.len(), 2);
        assert_eq!(ui[0].preview, "hola");
        assert_eq!(ui[1].preview, "mundo");
    }
}

#[cfg(test)]
mod file_clip_tests {
    use super::*;

    #[test]
    fn image_file_offers_image_and_uri_list_hashed_like_its_recapture() {
        let url = "file:///tmp/s.png";
        let clip = file_clip(url, Some(("image/png", vec![1, 2, 3]))).unwrap();
        assert_eq!(clip.kind, ClipboardKind::Image);
        let mimes: Vec<_> = clip.payloads.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!(mimes[0], "image/png");
        assert!(mimes.contains(&"text/uri-list"));
        // Our own selection is read back as text/uri-list: same hash, no duplicate entry.
        assert_eq!(clip.hash, fnv1a_hash(format!("{url}\r\n").as_bytes()));
    }

    #[test]
    fn other_file_is_a_files_clip() {
        let clip = file_clip("file:///tmp/a.pdf", None).unwrap();
        assert_eq!(clip.kind, ClipboardKind::Files);
        assert_eq!(clip.preview, "a.pdf");
    }
}
