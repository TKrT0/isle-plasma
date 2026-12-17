//! Files in and out of the tray by dragging, over plain `wl_data_device`.

use super::IsleApp;
use isle_core::{FileCardOp, IslandCommand, TrayIcon};
use isle_integrations::SystemEvent;
use smithay_client_toolkit::compositor::CompositorState;
use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use smithay_client_toolkit::data_device_manager::data_source::{DataSourceHandler, DragSource};
use smithay_client_toolkit::data_device_manager::{DataDeviceManagerState, WritePipe};
use smithay_client_toolkit::delegate_data_device;
use smithay_client_toolkit::reexports::client::protocol::wl_data_device::WlDataDevice;
use smithay_client_toolkit::reexports::client::protocol::wl_data_device_manager::DndAction;
use smithay_client_toolkit::reexports::client::protocol::wl_data_source::WlDataSource;
use smithay_client_toolkit::reexports::client::protocol::{wl_shm, wl_surface::WlSurface};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::shm::{Shm, slot::Buffer, slot::SlotPool};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, warn};

const URIS: &str = "text/uri-list";
const MAX_URIS_BYTES: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(2);
/// The dragged file's picture (px). ponytail: not scaled on HiDPI screens, only softer.
const ICON_PX: u32 = 48;

pub struct Dnd {
    manager: DataDeviceManagerState,
    pub device: Option<DataDevice>,
    /// Being dragged out of the island.
    out: Option<DragOut>,
    /// Dropped here, until its files are read.
    dropped: Option<DragOffer>,
}

struct DragOut {
    source: DragSource,
    urls: Vec<String>,
    icon: Option<DragIcon>,
}

struct DragIcon {
    surface: WlSurface,
    _pool: SlotPool,
    _buffer: Buffer,
}

impl Drop for DragIcon {
    fn drop(&mut self) {
        self.surface.destroy();
    }
}

impl Dnd {
    pub fn new(manager: DataDeviceManagerState) -> Self {
        Self {
            manager,
            device: None,
            out: None,
            dropped: None,
        }
    }

    pub fn attach(
        &mut self,
        seat: &wayland_client::protocol::wl_seat::WlSeat,
        qh: &QueueHandle<IsleApp>,
    ) {
        if self.device.is_none() {
            self.device = Some(self.manager.get_data_device(qh, seat));
        }
    }
}

impl DragIcon {
    fn new(
        picture: &tiny_skia::Pixmap,
        compositor: &CompositorState,
        shm: &Shm,
        qh: &QueueHandle<IsleApp>,
    ) -> Option<Self> {
        let (w, h) = (picture.width() as i32, picture.height() as i32);
        let mut pool = SlotPool::new((w * h * 4) as usize, shm).ok()?;
        let (buffer, canvas) = pool
            .create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)
            .ok()?;
        for (dst, src) in canvas
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(picture.pixels())
        {
            *dst = [src.blue(), src.green(), src.red(), src.alpha()];
        }
        let surface = compositor.create_surface(qh);
        buffer.attach_to(&surface).ok()?;
        surface.damage_buffer(0, 0, w, h);
        Some(Self {
            surface,
            _pool: pool,
            _buffer: buffer,
        })
    }
}

impl IsleApp {
    /// Starts dragging `urls`, with the button that pressed the card still down.
    pub fn drag_out(&mut self, urls: Vec<String>, qh: &QueueHandle<Self>) {
        let (Some(dnd), Some(serial)) = (&mut self.dnd, self.click_serial) else {
            return;
        };
        let Some(device) = dnd.device.as_ref().filter(|_| !urls.is_empty()) else {
            return;
        };
        let picture = self.state.files.iter().find(|f| f.url == urls[0]);
        let picture = picture.map_or(&TrayIcon::None, |f| &f.image);
        let icon = self
            .renderer
            .icon_pixmap(picture, ICON_PX)
            .and_then(|p| DragIcon::new(p, &self.compositor_state, &self.shm, qh));
        // Where it lands decides, as when dragging from a file manager; Dolphin and skwir ask.
        let actions = DndAction::Copy | DndAction::Move;
        let source = dnd.manager.create_drag_and_drop_source(qh, [URIS], actions);
        let surface = icon.as_ref().map(|i| &i.surface);
        source.start_drag(device, self.island.wl_surface(), surface, serial);
        if let Some(surface) = surface {
            surface.commit();
        }
        debug!(files = urls.len(), "dragging out of the island");
        dnd.out = Some(DragOut { source, urls, icon });
    }

    /// The files of a drop, once read: into the tray.
    pub fn on_dropped(&mut self, list: &[u8], qh: &QueueHandle<Self>) {
        let urls = local_files(list);
        if let Some(offer) = self.dnd.as_mut().and_then(|d| d.dropped.take()) {
            if !urls.is_empty() && offer.selected_action == DndAction::Copy {
                offer.finish();
            }
            offer.destroy();
        }
        let (title, subtitle) = match urls.as_slice() {
            [] => ("No se guardó", "Solo se pueden dejar archivos".to_string()),
            [url] => ("En la bandeja", file_name(url)),
            many => ("En la bandeja", format!("{} archivos", many.len())),
        };
        let failed = urls.is_empty();
        self.run_file_op(urls, FileCardOp::Keep, qh);
        self.toast(title, subtitle, failed, qh);
    }

    fn end_drag_out(&mut self, source: &WlDataSource) -> Option<DragOut> {
        let out = &mut self.dnd.as_mut()?.out;
        out.take_if(|o| o.source.inner() == source)
    }
}

pub fn file_name(url: &str) -> String {
    let path = isle_core::file_url_path(url).unwrap_or_default();
    let path = path.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// Files of this computer in a `text/uri-list`, spelled the way isle does.
fn local_files(list: &[u8]) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(list).lines() {
        let line = line.trim().trim_end_matches('/');
        let line = line.replacen("file://localhost/", "file:///", 1);
        let path = isle_core::file_url_path(&line).filter(|p| p.starts_with('/'));
        if let Some(url) = path.map(|p| isle_core::path_file_url(&p))
            && !urls.contains(&url)
        {
            urls.push(url);
        }
    }
    urls
}

impl DataDeviceHandler for IsleApp {
    fn enter(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &WlDataDevice,
        _: f64,
        _: f64,
        surface: &WlSurface,
    ) {
        let Some(dnd) = self.dnd.as_ref().filter(|d| d.out.is_none()) else {
            return;
        };
        let offer = dnd.device.as_ref().and_then(|d| d.data().drag_offer());
        let Some(offer) = offer.filter(|_| self.island.is(surface)) else {
            return;
        };
        if !offer.with_mime_types(|mimes| mimes.iter().any(|m| m == URIS)) {
            return;
        }
        offer.accept_mime_type(offer.serial, Some(URIS.to_string()));
        offer.set_actions(DndAction::Copy, DndAction::Copy);
        self.apply_command(IslandCommand::DropHover(true), qh);
    }

    fn leave(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &WlDataDevice) {
        self.apply_command(IslandCommand::DropHover(false), qh);
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}

    /// The clipboard itself is followed through `ext-data-control`.
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, conn: &Connection, qh: &QueueHandle<Self>, _: &WlDataDevice) {
        if !self.state.drop_hover {
            return;
        }
        self.apply_command(IslandCommand::DropHover(false), qh);
        let Some(dnd) = &mut self.dnd else { return };
        let Some(offer) = dnd.device.as_ref().and_then(|d| d.data().drag_offer()) else {
            return;
        };
        let Ok((reader, writer)) = std::io::pipe() else {
            return warn!("no pipe to read what was dropped");
        };
        offer.inner().receive(URIS.to_string(), writer.as_fd());
        drop(writer);
        let _ = conn.flush();
        dnd.dropped = Some(offer);
        let sink = self.event_sink.clone();
        self.pipe_io.read_pipe_bounded(
            OwnedFd::from(reader),
            MAX_URIS_BYTES,
            TIMEOUT,
            move |list| {
                sink(SystemEvent::Dropped(list.unwrap_or_default()));
            },
        );
    }
}

impl DataOfferHandler for IsleApp {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for IsleApp {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        _: String,
        fd: WritePipe,
    ) {
        let out = self.dnd.as_ref().and_then(|d| d.out.as_ref());
        if let Some(out) = out.filter(|o| o.source.inner() == source) {
            let list = format!("{}\r\n", out.urls.join("\r\n")).into_bytes();
            self.pipe_io
                .write_pipe_all(OwnedFd::from(fd), Arc::new(list), TIMEOUT);
        }
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        self.end_drag_out(source);
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        let out = self.dnd.as_mut().and_then(|d| d.out.as_mut());
        if let Some(out) = out.filter(|o| o.source.inner() == source) {
            out.icon = None;
        }
    }

    /// Delivered: what came from the tray has served its purpose there.
    fn dnd_finished(&mut self, _: &Connection, qh: &QueueHandle<Self>, source: &WlDataSource) {
        if let Some(out) = self.end_drag_out(source) {
            self.run_file_op(out.urls, FileCardOp::Release, qh);
        }
    }

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

delegate_data_device!(IsleApp);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_local_files() {
        let list = b"# nota\r\nfile:///home/a%20b/\r\nfile:///x/\xc3\xb1.txt\r\nhttps://kde.org/a.png\r\nfile://localhost/x/%C3%B1.txt\r\nfile://otro/x\r\n";
        let urls = local_files(list);
        assert_eq!(urls, ["file:///home/a%20b", "file:///x/%C3%B1.txt"]);
        assert_eq!(file_name(&urls[0]), "a b");
    }
}
