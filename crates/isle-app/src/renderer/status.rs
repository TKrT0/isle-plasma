//! Status pill at the top-right corner: tray icons, network, volume, battery and Do Not
//! Disturb, plus the open tray menu below it. It is its own layer surface, drawn only when
//! [`StatusView`] changes.

use super::*;
use isle_core::{MenuToggle, NetworkKind, StatusView, TrayMenu};

/// Logical canvas of the status surface: the pill, an open tray menu and shadow room.
/// Only the drawn areas are touched, so the empty canvas costs no memory.
pub const STATUS_CANVAS_WIDTH: u32 = 420;
pub const STATUS_CANVAS_HEIGHT: u32 = 440;
/// Canvas height while no menu is open (pill plus shadow).
pub const STATUS_PILL_CANVAS_HEIGHT: u32 = 48;

const MENU_W: f32 = 264.0;
const MENU_HEADER: f32 = 30.0;
const MENU_ROW: f32 = 26.0;
const MENU_SEP: f32 = 9.0;
const MENU_PAD: f32 = 6.0;

/// What a click on the status surface hits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StatusHitKind {
    /// The pill outside any tray icon: opens the Control tab.
    Pill,
    /// Tray icon by index in `StatusView::tray`.
    Tray(usize),
    Layout,
    Usb,
    Network,
    MenuRow(i32),
    MenuBack,
    /// Menu background (swallows clicks between rows).
    Menu,
}

#[derive(Debug, Clone, Copy)]
pub struct StatusHit {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub kind: StatusHitKind,
}

impl StatusHit {
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

/// Result of drawing the status surface.
#[derive(Debug, Clone, Default)]
pub struct StatusFrame {
    pub pill: Option<PillRect>,
    pub menu: Option<PillRect>,
    /// Topmost first.
    pub hits: Vec<StatusHit>,
    /// Menu rows that fit, for wheel scrolling.
    pub menu_rows_visible: usize,
}

impl StatusFrame {
    pub fn hit(&self, x: f32, y: f32) -> Option<StatusHitKind> {
        self.hits.iter().find(|h| h.contains(x, y)).map(|h| h.kind)
    }
}

const PILL_HEIGHT: f32 = 28.0;
/// Room for the drop shadow to the right of the pill.
const RIGHT_PAD: f32 = 10.0;
const SIDE: f32 = 13.0;
const ICON: f32 = 15.0;
const GAP: f32 = 11.0;
const PCT_FONT: f32 = 12.2;

enum Item {
    Camera,
    Tray(usize),
    Usb,
    Layout(String),
    Network,
    Volume,
    Battery(String),
    Dnd,
    KeepAwake,
}

fn items(view: &StatusView) -> Vec<Item> {
    let mut out = Vec::new();
    if view.camera {
        out.push(Item::Camera);
    }
    out.extend((0..view.tray.len()).map(Item::Tray));
    if view.usb > 0 {
        out.push(Item::Usb);
    }
    if let Some(layout) = &view.layout {
        out.push(Item::Layout(layout.clone()));
    }
    if view.network.is_some() {
        out.push(Item::Network);
    }
    if view.volume.is_some() {
        out.push(Item::Volume);
    }
    if let Some(b) = view.battery {
        out.push(Item::Battery(format!("{}%", b.percent)));
    }
    if view.dnd {
        out.push(Item::Dnd);
    }
    if view.keep_awake {
        out.push(Item::KeepAwake);
    }
    out
}

fn item_width(item: &Item) -> f32 {
    match item {
        // Monospace UI font: ~0.6 em per glyph.
        Item::Battery(text) => 17.0 + 4.0 + text.chars().count() as f32 * PCT_FONT * 0.6,
        Item::Dnd => 13.0,
        Item::Tray(_) => 16.0,
        Item::Camera => 7.0,
        Item::Layout(text) => text.chars().count() as f32 * PCT_FONT * 0.6,
        _ => ICON,
    }
}

/// Where the pill sits in the status canvas (right-aligned), or `None` when hidden/empty.
pub fn status_pill_rect(view: &StatusView) -> Option<PillRect> {
    if view.hidden {
        return None;
    }
    let items = items(view);
    if items.is_empty() {
        return None;
    }
    let content: f32 = items.iter().map(item_width).sum::<f32>() + GAP * (items.len() - 1) as f32;
    let width = (content + SIDE * 2.0).round();
    Some(PillRect {
        x: STATUS_CANVAS_WIDTH as f32 - RIGHT_PAD - width,
        y: 0.0,
        width,
        height: PILL_HEIGHT,
        radius: PILL_HEIGHT * 0.5,
    })
}

impl Renderer {
    pub fn render_status(
        &mut self,
        view: &StatusView,
        theme: &ResolvedTheme,
        dst_argb8888: &mut [u8],
        buf_w: u32,
        buf_h: u32,
        scale: f32,
    ) -> (StatusFrame, Option<PixelRect>) {
        let mut frame = StatusFrame::default();
        let Some(mut pixmap) = self.status_frame.begin(buf_w, buf_h) else {
            dst_argb8888.fill(0);
            return (frame, None);
        };
        frame.pill =
            status_pill_rect(view).map(|full| tuck_rect(full, view.tuck, view.lift, true).0);
        let tucked = view.tuck as f32 / 1000.0 >= TUCK_CONTENT_MAX;
        let mut dirty = None;
        if let Some(pill) = frame.pill {
            if let Some(menu) = &view.tray_menu {
                let p = (view.menu_in as f32 / 1000.0).clamp(0.0, 1.0);
                if p >= 0.999 {
                    self.draw_tray_menu(&mut pixmap, view, menu, theme, pill, scale, &mut frame);
                } else if let Some(mut layer) = Pixmap::new(pixmap.width(), pixmap.height()) {
                    // Entrance: fades in while dropping the last 6 px into place.
                    self.draw_tray_menu(&mut layer, view, menu, theme, pill, scale, &mut frame);
                    let dy = (-(1.0 - p) * 6.0 * scale).round() as i32;
                    pixmap.draw_pixmap(
                        0,
                        dy,
                        layer.as_ref(),
                        &tiny_skia::PixmapPaint {
                            opacity: p,
                            ..Default::default()
                        },
                        tiny_skia::Transform::identity(),
                        None,
                    );
                }
            }
            if tucked {
                self.draw_tucked_capsule(&mut pixmap, theme, pill, view.hovered, scale);
            } else {
                self.draw_status(&mut pixmap, view, theme, pill, scale, &mut frame);
            }
            dirty = pill_dirty_rect(pill, scale, buf_w, buf_h);
            if let Some(menu) = frame.menu
                && let Some(m) = pill_dirty_rect(menu, scale, buf_w, buf_h)
            {
                dirty = Some(dirty.map_or(m, |d| d.union(m)));
            }
        }
        let damage = self.status_frame.finish(pixmap, dst_argb8888, buf_w, dirty);
        (frame, damage)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_tray_menu(
        &mut self,
        pixmap: &mut Pixmap,
        view: &StatusView,
        menu: &TrayMenu,
        theme: &ResolvedTheme,
        pill: PillRect,
        scale: f32,
        frame: &mut StatusFrame,
    ) {
        let x = (pill.x + pill.width - MENU_W).max(8.0);
        let y = pill.y + pill.height + 8.0;
        let max_h = STATUS_CANVAS_HEIGHT as f32 - y - 16.0;
        let rows: Vec<&MenuNode> = menu.rows().collect();
        let row_h = |n: &MenuNode| if n.separator { MENU_SEP } else { MENU_ROW };

        // Rows that fit from the scroll offset.
        let mut used = MENU_HEADER + MENU_PAD * 2.0;
        let mut shown = Vec::new();
        for node in rows.iter().skip(menu.scroll) {
            if used + row_h(node) > max_h {
                break;
            }
            used += row_h(node);
            shown.push(*node);
        }
        frame.menu_rows_visible = shown.len();
        let h = used;
        let rect = PillRect {
            x,
            y,
            width: MENU_W,
            height: h,
            radius: 14.0,
        };
        frame.menu = Some(rect);

        ensure_capsule(
            &mut self.status_menu_capsule,
            theme,
            rect,
            1.0,
            false,
            scale,
        );
        if let Some(cap) = &self.status_menu_capsule {
            let dst_x = (rect.x * scale).round() as i32 - cap.pad_px;
            let dst_y = (rect.y * scale).round() as i32 - cap.pad_px;
            copy_pixmap_opaque(pixmap, &cap.pixmap, dst_x, dst_y);
        }

        let pointer = view.pointer;
        let hovered = |rx: f32, ry: f32, rw: f32, rh: f32| {
            pointer.is_some_and(|(px, py)| px >= rx && px <= rx + rw && py >= ry && py <= ry + rh)
        };
        let fg = theme.text_primary;

        // Header: app name, or "‹ Submenu" to go back.
        let hy = y + MENU_PAD;
        if menu.depth() > 0 {
            let hov = hovered(x + 4.0, hy, MENU_W - 8.0, MENU_HEADER - 4.0);
            if hov
                && let Some(p) = rounded_rect_path(
                    (x + 4.0) * scale,
                    hy * scale,
                    (MENU_W - 8.0) * scale,
                    (MENU_HEADER - 4.0) * scale,
                    8.0 * scale,
                )
            {
                fill_path(pixmap, &p, Rgba::rgb(255, 255, 255).with_alpha(0.10));
            }
            let label = format!("‹  {}", truncate(&menu.current().label, 30));
            self.draw_text(pixmap, &label, x + 12.0, hy + 6.0, 12.0, true, fg, scale);
            frame.hits.push(StatusHit {
                x: x + 4.0,
                y: hy,
                w: MENU_W - 8.0,
                h: MENU_HEADER - 4.0,
                kind: StatusHitKind::MenuBack,
            });
        } else {
            self.draw_text(
                pixmap,
                &truncate(&menu.title, 32),
                x + 12.0,
                hy + 6.0,
                11.0,
                true,
                theme.text_secondary.with_alpha(0.8),
                scale,
            );
        }

        let has_toggles = rows.iter().any(|n| n.toggle != MenuToggle::None);
        let text_x = x + if has_toggles { 32.0 } else { 14.0 };
        let mut ry = y + MENU_PAD + MENU_HEADER;
        for node in &shown {
            let rh = row_h(node);
            if node.separator {
                fill_rect(
                    pixmap,
                    (x + 12.0) * scale,
                    (ry + rh * 0.5) * scale,
                    (MENU_W - 24.0) * scale,
                    1.0_f32.max(scale.round()),
                    Rgba::rgb(255, 255, 255).with_alpha(0.12),
                );
                ry += rh;
                continue;
            }
            let a = if node.enabled { 1.0 } else { 0.4 };
            if node.enabled
                && hovered(x + 4.0, ry, MENU_W - 8.0, rh)
                && let Some(p) = rounded_rect_path(
                    (x + 4.0) * scale,
                    ry * scale,
                    (MENU_W - 8.0) * scale,
                    rh * scale,
                    8.0 * scale,
                )
            {
                fill_path(pixmap, &p, Rgba::rgb(255, 255, 255).with_alpha(0.12));
            }
            match node.toggle {
                MenuToggle::Check(true) => self.draw_cached_icon(
                    pixmap,
                    CachedIconId::Check,
                    (x + 18.0) * scale,
                    (ry + rh * 0.5) * scale,
                    12.0 * scale,
                    fg.with_alpha(a),
                ),
                MenuToggle::Radio(on) => {
                    let c = Rgba::rgb(255, 255, 255);
                    draw_circle(
                        pixmap,
                        (x + 18.0) * scale,
                        (ry + rh * 0.5) * scale,
                        4.5 * scale,
                        c.with_alpha(0.35 * a),
                    );
                    if on {
                        draw_circle(
                            pixmap,
                            (x + 18.0) * scale,
                            (ry + rh * 0.5) * scale,
                            2.6 * scale,
                            c.with_alpha(a),
                        );
                    }
                }
                _ => {}
            }
            self.draw_text(
                pixmap,
                &truncate(&node.label, 32),
                text_x,
                ry + 6.5,
                12.0,
                false,
                fg.with_alpha(a),
                scale,
            );
            if node.is_submenu() {
                self.draw_text(
                    pixmap,
                    "›",
                    x + MENU_W - 22.0,
                    ry + 5.5,
                    13.0,
                    true,
                    fg.with_alpha(0.7 * a),
                    scale,
                );
            }
            if node.enabled {
                frame.hits.push(StatusHit {
                    x: x + 4.0,
                    y: ry,
                    w: MENU_W - 8.0,
                    h: rh,
                    kind: StatusHitKind::MenuRow(node.id),
                });
            }
            ry += rh;
        }

        // Slim scroll indicator when the level has more rows than fit.
        if rows.len() > shown.len() && !rows.is_empty() {
            let track_y = y + MENU_PAD + MENU_HEADER;
            let track_h = h - MENU_PAD * 2.0 - MENU_HEADER;
            let thumb_h = (track_h * shown.len() as f32 / rows.len() as f32).max(14.0);
            let thumb_y = track_y
                + (track_h - thumb_h) * menu.scroll as f32
                    / (rows.len() - shown.len()).max(1) as f32;
            if let Some(p) = rounded_rect_path(
                (x + MENU_W - 6.0) * scale,
                thumb_y * scale,
                3.0 * scale,
                thumb_h * scale,
                1.5 * scale,
            ) {
                fill_path(pixmap, &p, Rgba::rgb(255, 255, 255).with_alpha(0.35));
            }
        }
        frame.hits.push(StatusHit {
            x,
            y,
            w: MENU_W,
            h,
            kind: StatusHitKind::Menu,
        });
    }

    /// Just the glass capsule: the status pill while tucked into a line.
    fn draw_tucked_capsule(
        &mut self,
        pixmap: &mut Pixmap,
        theme: &ResolvedTheme,
        pill: PillRect,
        hovered: bool,
        scale: f32,
    ) {
        ensure_capsule(&mut self.status_capsule, theme, pill, 1.0, hovered, scale);
        if let Some(cap) = &self.status_capsule {
            let dst_x = (pill.x * scale).round() as i32 - cap.pad_px;
            let dst_y = (pill.y * scale).round() as i32 - cap.pad_px;
            copy_pixmap_opaque(pixmap, &cap.pixmap, dst_x, dst_y);
        }
        draw_sliver_tint(pixmap, pill, 1.0, scale);
    }

    fn draw_status(
        &mut self,
        pixmap: &mut Pixmap,
        view: &StatusView,
        theme: &ResolvedTheme,
        pill: PillRect,
        scale: f32,
        frame: &mut StatusFrame,
    ) {
        ensure_capsule(
            &mut self.status_capsule,
            theme,
            pill,
            1.0 - (view.merge as f32 / 1000.0).clamp(0.0, 1.0),
            view.hovered,
            scale,
        );
        if let Some(cap) = &self.status_capsule {
            let dst_x = (pill.x * scale).round() as i32 - cap.pad_px;
            let dst_y = (pill.y * scale).round() as i32 - cap.pad_px;
            copy_pixmap_opaque(pixmap, &cap.pixmap, dst_x, dst_y);
        }

        let cy = pill.y + pill.height * 0.5;
        let fg = theme.text_primary;
        let mut x = pill.x + SIDE;
        for item in items(view) {
            let w = item_width(&item);
            match &item {
                Item::Tray(i) => {
                    let tray = &view.tray[*i];
                    let (ix, iy) = (x - 4.0, cy - 12.0);
                    let hovered = view.pointer.is_some_and(|(px, py)| {
                        px >= ix && px <= ix + 24.0 && py >= iy && py <= iy + 24.0
                    });
                    let open = view.tray_menu.as_ref().is_some_and(|m| m.key == tray.key);
                    if (hovered || open)
                        && let Some(p) =
                            PathBuilder::from_circle((x + 8.0) * scale, cy * scale, 12.0 * scale)
                    {
                        fill_path(pixmap, &p, Rgba::rgb(255, 255, 255).with_alpha(0.14));
                    }
                    let size = (16.0 * scale).round().max(1.0) as u32;
                    if let Some(icon) = self.tray_icons.get(tray.shown_icon(), size) {
                        pixmap.draw_pixmap(
                            (x * scale).round() as i32,
                            ((cy - 8.0) * scale).round() as i32,
                            icon.as_ref(),
                            &tiny_skia::PixmapPaint::default(),
                            Transform::identity(),
                            None,
                        );
                    } else {
                        // Unknown icon: a neutral dot, still clickable.
                        draw_circle(
                            pixmap,
                            (x + 8.0) * scale,
                            cy * scale,
                            4.0 * scale,
                            fg.with_alpha(0.6),
                        );
                    }
                    frame.hits.push(StatusHit {
                        x: ix,
                        y: pill.y,
                        w: 24.0,
                        h: pill.height,
                        kind: StatusHitKind::Tray(*i),
                    });
                }
                Item::Camera => {
                    // Privacy dot: some app has the camera open.
                    draw_circle(
                        pixmap,
                        (x + 3.5) * scale,
                        cy * scale,
                        3.5 * scale,
                        theme.signal_green,
                    );
                }
                Item::Usb => {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Usb,
                        (x + ICON * 0.5) * scale,
                        cy * scale,
                        ICON * scale,
                        fg,
                    );
                    frame.hits.push(StatusHit {
                        x: x - 4.0,
                        y: pill.y,
                        w: ICON + 8.0,
                        h: pill.height,
                        kind: StatusHitKind::Usb,
                    });
                }
                Item::Layout(text) => {
                    self.draw_text(pixmap, text, x, cy - 7.6, PCT_FONT, true, fg, scale);
                    frame.hits.push(StatusHit {
                        x: x - 4.0,
                        y: pill.y,
                        w: w + 8.0,
                        h: pill.height,
                        kind: StatusHitKind::Layout,
                    });
                }
                Item::Network => {
                    let net = view.network.as_ref().expect("network item implies status");
                    let icx = (x + ICON * 0.5) * scale;
                    match net.kind {
                        NetworkKind::Wifi => self.draw_wifi(
                            pixmap,
                            icx,
                            cy * scale,
                            ICON * scale,
                            net.bars,
                            false,
                            fg,
                        ),
                        NetworkKind::Wired | NetworkKind::Other => self.draw_cached_icon(
                            pixmap,
                            CachedIconId::Ethernet,
                            icx,
                            cy * scale,
                            ICON * scale,
                            fg,
                        ),
                        NetworkKind::Disconnected => self.draw_wifi(
                            pixmap,
                            icx,
                            cy * scale,
                            ICON * scale,
                            0,
                            true,
                            fg.with_alpha(0.7),
                        ),
                    }
                    frame.hits.push(StatusHit {
                        x: x - 4.0,
                        y: pill.y,
                        w: ICON + 8.0,
                        h: pill.height,
                        kind: StatusHitKind::Network,
                    });
                }
                Item::Volume => {
                    let (percent, muted) = view.volume.expect("volume item implies level");
                    let color = if muted { theme.negative } else { fg };
                    self.draw_speaker(
                        pixmap,
                        (x + ICON * 0.5) * scale,
                        cy * scale,
                        ICON * scale,
                        percent,
                        muted,
                        color,
                    );
                }
                Item::Battery(text) => {
                    let battery = view.battery.expect("battery item implies status");
                    let charging = battery.state == BatteryChargeState::Charging;
                    let low = battery.percent <= 20 && !charging;
                    let color = if low { theme.negative } else { fg };
                    icons::draw_battery(
                        pixmap,
                        (x + 8.5) * scale,
                        cy * scale,
                        17.0 * scale,
                        battery.percent,
                        charging,
                        color,
                    );
                    self.draw_text(
                        pixmap,
                        text,
                        x + 21.0,
                        cy - 7.6,
                        PCT_FONT,
                        true,
                        color,
                        scale,
                    );
                }
                Item::KeepAwake => {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Cup,
                        (x + 7.5) * scale,
                        cy * scale,
                        14.0 * scale,
                        theme.text_primary,
                    );
                }
                Item::Dnd => {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Moon,
                        (x + 6.5) * scale,
                        cy * scale,
                        13.0 * scale,
                        theme.accent,
                    );
                }
            }
            x += w + GAP;
        }
        frame.hits.push(StatusHit {
            x: pill.x,
            y: pill.y,
            w: pill.width,
            h: pill.height,
            kind: StatusHitKind::Pill,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use isle_core::{BatteryStatus, NetworkStatus};

    fn view() -> StatusView {
        StatusView {
            tray: Vec::new(),
            tray_menu: None,
            layout: None,
            camera: false,
            usb: 0,
            pointer: None,
            network: Some(NetworkStatus {
                kind: NetworkKind::Wifi,
                bars: 3,
                name: "casa".into(),
                wifi_enabled: true,
            }),
            volume: Some((40, false)),
            battery: Some(BatteryStatus {
                percent: 64,
                state: BatteryChargeState::Discharging,
            }),
            dnd: false,
            keep_awake: false,
            hovered: false,
            hidden: false,
            tuck: 0,
            lift: 0,
            flush: false,
            merge: 0,
            menu_in: 1000,
        }
    }

    #[test]
    fn pill_grows_with_content_and_hides() {
        let full = status_pill_rect(&view()).unwrap();
        let mut dnd = view();
        dnd.dnd = true;
        assert!(status_pill_rect(&dnd).unwrap().width > full.width);
        assert!(full.x + full.width <= STATUS_CANVAS_WIDTH as f32);
        let mut hidden = view();
        hidden.hidden = true;
        assert!(status_pill_rect(&hidden).is_none());
        let empty = StatusView {
            tray: Vec::new(),
            tray_menu: None,
            layout: None,
            camera: false,
            usb: 0,
            pointer: None,
            network: None,
            volume: None,
            battery: None,
            dnd: false,
            keep_awake: false,
            hovered: false,
            hidden: false,
            tuck: 0,
            lift: 0,
            flush: false,
            merge: 0,
            menu_in: 1000,
        };
        assert!(status_pill_rect(&empty).is_none());
    }
}
