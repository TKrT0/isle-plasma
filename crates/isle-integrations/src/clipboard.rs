use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use isle_core::{ClipboardEntry, ClipboardKind};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tracing::{debug, info, warn};
use zbus::{Connection, proxy};

#[derive(Debug, Clone, Copy)]
pub enum ClipboardCommand {
    SelectItem(i32),
    ClearHistory,
}

#[derive(Clone)]
pub struct ClipboardController {
    tx: UnboundedSender<ClipboardCommand>,
}

impl ClipboardController {
    pub fn new() -> (Self, UnboundedReceiver<ClipboardCommand>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    pub fn select_item(&self, index: i32) {
        let _ = self.tx.send(ClipboardCommand::SelectItem(index));
    }

    pub fn clear_history(&self) {
        let _ = self.tx.send(ClipboardCommand::ClearHistory);
    }
}

#[proxy(
    interface = "org.kde.klipper.klipper",
    default_service = "org.kde.klipper",
    default_path = "/klipper"
)]
trait Klipper {
    #[zbus(name = "getClipboardHistoryMenu")]
    fn get_clipboard_history_menu(&self) -> zbus::Result<Vec<String>>;

    #[zbus(name = "getClipboardHistoryItem")]
    fn get_clipboard_history_item(&self, index: i32) -> zbus::Result<String>;

    #[zbus(name = "setClipboardContents")]
    fn set_clipboard_contents(&self, item: &str) -> zbus::Result<()>;

    #[zbus(name = "clearClipboardHistory")]
    fn clear_clipboard_history(&self) -> zbus::Result<()>;

    #[zbus(name = "clearClipboardContents")]
    fn clear_clipboard_contents(&self) -> zbus::Result<()>;

    #[zbus(signal, name = "clipboardHistoryUpdated")]
    fn clipboard_history_updated(&self) -> zbus::Result<()>;
}

pub async fn watch_klipper_clipboard(
    sink: EventSink,
    mut cmd_rx: UnboundedReceiver<ClipboardCommand>,
    seed_only: bool,
) {
    let conn = match Connection::session().await {
        Ok(c) => c,
        Err(err) => {
            warn!("session D-Bus unavailable for Klipper: {err}");
            return;
        }
    };

    let proxy = match KlipperProxy::new(&conn).await {
        Ok(p) => p,
        Err(err) => {
            warn!("failed to create Klipper proxy: {err}");
            return;
        }
    };

    // Initial history fetch
    refresh_history(&proxy, &sink).await;

    if seed_only {
        // Native Wayland ext_data_control_v1 handles live captures; only keep command fallback
        // for items seeded at startup so we don't query Klipper over D-Bus on every Ctrl+C.
        debug!("Klipper seeded once; live clipboard handled natively via ext_data_control_v1");
        while let Some(cmd) = cmd_rx.recv().await {
            handle_klipper_cmd(&proxy, &sink, cmd, false).await;
        }
        return;
    }

    let mut updates = match proxy.receive_clipboard_history_updated().await {
        Ok(s) => s,
        Err(err) => {
            warn!("failed to subscribe to Klipper.clipboardHistoryUpdated: {err}");
            return;
        }
    };

    info!("connected to KDE Klipper clipboard history");

    loop {
        tokio::select! {
            Some(_) = updates.next() => {
                refresh_history(&proxy, &sink).await;
            }
            Some(cmd) = cmd_rx.recv() => {
                handle_klipper_cmd(&proxy, &sink, cmd, true).await;
            }
            else => break,
        }
    }
}

async fn handle_klipper_cmd(
    proxy: &KlipperProxy<'_>,
    sink: &EventSink,
    cmd: ClipboardCommand,
    refresh_after_select: bool,
) {
    match cmd {
        ClipboardCommand::SelectItem(idx) => match proxy.get_clipboard_history_item(idx).await {
            Ok(full_text) if !full_text.is_empty() => {
                if let Err(err) = proxy.set_clipboard_contents(&full_text).await {
                    warn!("failed to set clipboard contents: {err}");
                } else {
                    debug!(index = idx, "copied Klipper history item to clipboard");
                    if refresh_after_select {
                        refresh_history(proxy, sink).await;
                    }
                }
            }
            Ok(_) => {}
            Err(err) => warn!("failed to read Klipper item {idx}: {err}"),
        },
        ClipboardCommand::ClearHistory => {
            if let Err(err) = proxy.clear_clipboard_history().await {
                warn!("failed to clear Klipper history: {err}");
            }
            if let Err(err) = proxy.clear_clipboard_contents().await {
                debug!("clearClipboardContents note: {err}");
            }
            debug!("cleared Klipper clipboard history");
            sink(SystemEvent::ClipboardUpdated(Vec::new()));
        }
    }
}

async fn refresh_history(proxy: &KlipperProxy<'_>, sink: &EventSink) {
    match proxy.get_clipboard_history_menu().await {
        Ok(raw_items) => {
            let entries: Vec<ClipboardEntry> = raw_items
                .into_iter()
                .enumerate()
                .filter_map(|(i, raw)| {
                    let preview = normalize_preview(&raw);
                    if preview.is_empty() {
                        None
                    } else {
                        Some(ClipboardEntry {
                            index: i as i32,
                            kind: ClipboardKind::Text,
                            search: isle_core::clip::fold(&preview).into(),
                            flavor: Default::default(),
                            pinned: false,
                            full: false,
                            preview,
                        })
                    }
                })
                .take(6)
                .collect();
            debug!(count = entries.len(), "updated Klipper clipboard history");
            sink(SystemEvent::ClipboardUpdated(entries));
        }
        Err(err) => {
            debug!("could not fetch Klipper history: {err}");
        }
    }
}

pub fn normalize_preview(raw: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_multiline_clipboard_text() {
        let s = "  hello\n\t  world\r\nfoo  ";
        assert_eq!(normalize_preview(s), "hello world foo");
    }
}
