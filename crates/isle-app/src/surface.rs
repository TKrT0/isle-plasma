//! One layer-shell surface with everything KWin needs to show it: its SHM pool, HiDPI
//! viewport, native blur region, input region and frame pacing.
//!
//! The island pill and the status pill are each one `IslandSurface`, created with the same
//! [`SurfaceGlobals`] and sharing the app's `Renderer` and theme while keeping their own
//! buffers and regions.

use crate::renderer::PixelRect;
use crate::wayland::IsleApp;
use isle_core::{PillRect, RectI32};
use smithay_client_toolkit::compositor::{CompositorState, Region};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    KeyboardInteractivity, Layer, LayerShell, LayerSurface,
};
use smithay_client_toolkit::shm::Shm;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use tracing::{info, warn};
use wayland_client::QueueHandle;
use wayland_client::protocol::{wl_shm, wl_surface};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1;
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

/// Globals bound once at startup and shared by every surface the app creates.
pub(crate) struct SurfaceGlobals<'a> {
    pub compositor: &'a CompositorState,
    pub layer_shell: &'a LayerShell,
    pub shm: &'a Shm,
    pub viewporter: Option<&'a WpViewporter>,
    pub fractional: Option<&'a WpFractionalScaleManagerV1>,
    pub bg_effect: Option<&'a ExtBackgroundEffectManagerV1>,
    pub qh: &'a QueueHandle<IsleApp>,
}

/// Which surface a per-surface protocol object (fractional scale) belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceKind {
    Island,
    Status,
    Workspace,
    Panel,
}

/// Blur geometry last sent to KWin, to skip identical region updates.
type BlurKey = (Vec<(i32, i32, i32, i32, i32)>, bool);

pub(crate) struct IslandSurface {
    pub layer: LayerSurface,
    viewport: Option<WpViewport>,
    _fractional_scale: Option<WpFractionalScaleV1>,
    bg_effect: Option<ExtBackgroundEffectSurfaceV1>,
    pool: SlotPool,
    /// Logical canvas size in surface coordinates.
    width: u32,
    height: u32,
    pub scale_factor: f32,
    pub configured: bool,
    pub frame_pending: bool,
    pub needs_redraw: bool,
    last_blur_key: Option<BlurKey>,
    last_input_rects: Option<Vec<RectI32>>,
    last_kbd_interactivity: KeyboardInteractivity,
}

impl IslandSurface {
    /// Creates a layer surface of `width`×`height` logical pixels. The caller positions it
    /// (anchor, margins, exclusive zone) and commits it before the first configure.
    pub fn create(
        globals: &SurfaceGlobals<'_>,
        kind: SurfaceKind,
        layer: Layer,
        namespace: &str,
        width: u32,
        height: u32,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let qh = globals.qh;
        let surface = globals.compositor.create_surface(qh);

        let bg_effect = globals
            .bg_effect
            .map(|mgr| mgr.get_background_effect(&surface, qh, ()));

        let (viewport, fractional_scale) = match (globals.viewporter, globals.fractional) {
            (Some(vp), Some(fs)) => {
                let v = vp.get_viewport(&surface, qh, ());
                let f = fs.get_fractional_scale(&surface, qh, kind);
                info!(
                    namespace,
                    "bound wp_fractional_scale_v1 + wp_viewport for HiDPI"
                );
                (Some(v), Some(f))
            }
            _ => (None, None),
        };

        let layer =
            globals
                .layer_shell
                .create_layer_surface(qh, surface, layer, Some(namespace), None);
        // Start with None so KWin never steals focus on startup/autostart; the app switches
        // to OnDemand after the first configure.
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(width, height);

        let pool = SlotPool::new((width * height * 4 * 4) as usize, globals.shm)?;

        Ok(Self {
            layer,
            viewport,
            _fractional_scale: fractional_scale,
            bg_effect,
            pool,
            width,
            height,
            scale_factor: 1.0,
            configured: false,
            frame_pending: false,
            needs_redraw: true,
            last_blur_key: None,
            last_input_rects: None,
            last_kbd_interactivity: KeyboardInteractivity::None,
        })
    }

    /// Logical height of the surface.
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Resizes the surface (redraw after the next configure). Shrinking also replaces the
    /// SHM pool, so the memory a large frame used is given back.
    pub fn resize(&mut self, shm: &Shm, width: u32, height: u32) {
        if (width, height) == (self.width, self.height) {
            return;
        }
        let shrinking = width * height < self.width * self.height;
        self.width = width;
        self.height = height;
        if shrinking && let Ok(pool) = SlotPool::new((width * height * 4 * 4) as usize, shm) {
            self.pool = pool;
        }
        self.layer.set_size(width, height);
        self.invalidate_regions();
        self.needs_redraw = true;
        // No buffer of the new size until the compositor configures it.
        self.configured = false;
        self.frame_pending = false;
        self.layer.commit();
    }

    pub fn wl_surface(&self) -> &wl_surface::WlSurface {
        self.layer.wl_surface()
    }

    /// True when `surface` is this surface (for routing pointer, keyboard and frame events).
    pub fn is(&self, surface: &wl_surface::WlSurface) -> bool {
        self.layer.wl_surface() == surface
    }

    /// True when the compositor scales through `wp_viewport` (fractional HiDPI).
    pub fn has_viewport(&self) -> bool {
        self.viewport.is_some()
    }

    pub fn set_kbd_interactivity(&mut self, desired: KeyboardInteractivity) {
        if desired != self.last_kbd_interactivity {
            self.layer.set_keyboard_interactivity(desired);
            self.last_kbd_interactivity = desired;
        }
    }

    /// Forgets the regions sent to KWin so the next frame re-sends them (after a reload).
    pub fn invalidate_regions(&mut self) {
        self.last_blur_key = None;
        self.last_input_rects = None;
    }

    /// Clamped output scale used for buffer sizing.
    pub fn scale(&self) -> f32 {
        self.scale_factor.clamp(1.0, 4.0)
    }

    /// Buffer size in physical pixels for the current scale.
    pub fn buffer_size(&self) -> (u32, u32) {
        let scale = self.scale();
        (
            ((self.width as f32) * scale).round().max(1.0) as u32,
            ((self.height as f32) * scale).round().max(1.0) as u32,
        )
    }

    /// Allocates the next SHM buffer; render into the returned canvas, then `present` it.
    pub fn create_buffer(&mut self) -> Option<(Buffer, &mut [u8])> {
        let (w, h) = self.buffer_size();
        match self
            .pool
            .create_buffer(w as i32, h as i32, (w * 4) as i32, wl_shm::Format::Argb8888)
        {
            Ok(b) => Some(b),
            Err(err) => {
                warn!("failed to allocate shm buffer: {err}");
                None
            }
        }
    }

    /// Input region: clicks outside `rects` pass through to the windows below.
    pub fn sync_input_region(&mut self, compositor: &CompositorState, rects: &[RectI32]) {
        if self.last_input_rects.as_deref() == Some(rects) {
            return;
        }
        let Ok(region) = Region::new(compositor) else {
            return;
        };
        for rect in rects.iter().filter(|r| r.width > 0 && r.height > 0) {
            region.add(rect.x, rect.y, rect.width, rect.height);
        }
        self.layer
            .wl_surface()
            .set_input_region(Some(region.wl_region()));
        self.last_input_rects = Some(rects.to_vec());
    }

    /// Native KWin blur behind `pills` via ext_background_effect_v1. While springs move the
    /// region is quantized to 4 px steps so KWin does not rebuild ~64 scanline rects every
    /// frame; it snaps to exact 1 px geometry once the motion settles.
    pub fn sync_blur_region(
        &mut self,
        compositor: &CompositorState,
        pills: &[PillRect],
        want_blur: bool,
        animating: bool,
    ) {
        let shapes: Vec<(i32, i32, i32, i32, i32)> = if want_blur {
            pills
                .iter()
                .filter(|p| !p.is_empty())
                .map(|p| blur_shape(*p, animating))
                .collect()
        } else {
            Vec::new()
        };
        let want_blur = want_blur && !shapes.is_empty();
        let key = (shapes, want_blur);
        if self.last_blur_key.as_ref() == Some(&key) {
            return;
        }
        let Some(bg_surface) = &self.bg_effect else {
            return;
        };
        if want_blur {
            if let Ok(region) = Region::new(compositor) {
                for &(bx, by, bw, bh, br) in &key.0 {
                    let q_pill = PillRect {
                        x: bx as f32,
                        y: by as f32,
                        width: bw as f32,
                        height: bh as f32,
                        radius: br as f32,
                    };
                    for r in q_pill.blur_region_rects() {
                        region.add(r.x, r.y, r.width, r.height);
                    }
                }
                bg_surface.set_blur_region(Some(region.wl_region()));
            }
        } else {
            bg_surface.set_blur_region(None);
        }
        self.last_blur_key = Some(key);
    }

    /// Attaches a rendered buffer with minimal damage and commits. Requests a frame
    /// callback only while `animating`, so a still surface costs nothing.
    pub fn present(
        &mut self,
        qh: &QueueHandle<IsleApp>,
        buffer: Buffer,
        damage: Option<PixelRect>,
        animating: bool,
    ) {
        let wl_surface = self.layer.wl_surface();
        if let Some(vp) = &self.viewport {
            vp.set_destination(self.width as i32, self.height as i32);
        } else {
            wl_surface.set_buffer_scale(self.scale().round().max(1.0) as i32);
        }
        match damage {
            Some(d) => wl_surface.damage_buffer(d.x0 as i32, d.y0 as i32, d.width(), d.height()),
            // Some damage so KWin repaints and the frame callback below does come.
            None => wl_surface.damage_buffer(0, 0, 1, 1),
        }
        // Always ask for a frame callback, and draw again only after it: while the screen
        // is off or locked KWin keeps the buffers it was given, and every unthrottled
        // redraw would take a fresh one from the pool (hundreds of MB after a suspend).
        let _ = animating;
        wl_surface.frame(qh, wl_surface.clone());
        self.frame_pending = true;
        if let Err(err) = buffer.attach_to(wl_surface) {
            warn!("failed to attach buffer: {err}");
            return;
        }
        wl_surface.commit();
    }
}

/// Blur shape for one pill: exact once still, 4 px steps while it animates.
fn blur_shape(pill: PillRect, animating: bool) -> (i32, i32, i32, i32, i32) {
    let quant = |v: f32, step: i32| -> i32 { ((v.round() as i32) / step) * step };
    if animating {
        (
            quant(pill.x, 2),
            pill.y.round() as i32,
            quant(pill.width, 4).max(4),
            quant(pill.height, 4).max(4),
            quant(pill.radius, 4),
        )
    } else {
        (
            pill.x.round() as i32,
            pill.y.round() as i32,
            pill.width.round() as i32,
            pill.height.round() as i32,
            pill.radius.round() as i32,
        )
    }
}
