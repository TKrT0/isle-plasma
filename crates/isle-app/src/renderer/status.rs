//! Status pill at the top-right corner: network, volume, battery and Do Not Disturb.
//! It is its own layer surface, drawn only when [`StatusView`] changes.

use super::*;
use isle_core::{NetworkKind, StatusView};

/// Logical canvas of the status surface (pill plus shadow room).
pub const STATUS_CANVAS_WIDTH: u32 = 240;
pub const STATUS_CANVAS_HEIGHT: u32 = 48;

const PILL_HEIGHT: f32 = 32.0;
/// Room for the drop shadow to the right of the pill.
const RIGHT_PAD: f32 = 10.0;
const SIDE: f32 = 13.0;
const ICON: f32 = 15.0;
const GAP: f32 = 11.0;
const PCT_FONT: f32 = 12.2;

enum Item {
    Network,
    Volume,
    Battery(String),
    Dnd,
}

fn items(view: &StatusView) -> Vec<Item> {
    let mut out = Vec::with_capacity(4);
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
    out
}

fn item_width(item: &Item) -> f32 {
    match item {
        // Monospace UI font: ~0.6 em per glyph.
        Item::Battery(text) => 17.0 + 4.0 + text.chars().count() as f32 * PCT_FONT * 0.6,
        Item::Dnd => 13.0,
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
    ) -> (Option<PillRect>, Option<PixelRect>) {
        let Some(mut pixmap) = self.status_frame.begin(buf_w, buf_h) else {
            dst_argb8888.fill(0);
            return (None, None);
        };
        let pill = status_pill_rect(view);
        let dirty = pill.and_then(|pill| {
            self.draw_status(&mut pixmap, view, theme, pill, scale);
            pill_dirty_rect(pill, scale, buf_w, buf_h)
        });
        let damage = self.status_frame.finish(pixmap, dst_argb8888, buf_w, dirty);
        (pill, damage)
    }

    fn draw_status(
        &mut self,
        pixmap: &mut Pixmap,
        view: &StatusView,
        theme: &ResolvedTheme,
        pill: PillRect,
        scale: f32,
    ) {
        ensure_capsule(
            &mut self.status_capsule,
            theme,
            pill,
            1.0,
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
                Item::Network => {
                    let net = view.network.as_ref().expect("network item implies status");
                    let icx = (x + ICON * 0.5) * scale;
                    match net.kind {
                        NetworkKind::Wifi => icons::draw_wifi(
                            pixmap,
                            icx,
                            cy * scale,
                            ICON * scale,
                            net.bars,
                            false,
                            fg,
                        ),
                        NetworkKind::Wired | NetworkKind::Other => {
                            icons::draw_ethernet(pixmap, icx, cy * scale, ICON * scale, fg)
                        }
                        NetworkKind::Disconnected => icons::draw_wifi(
                            pixmap,
                            icx,
                            cy * scale,
                            ICON * scale,
                            0,
                            true,
                            fg.with_alpha(0.7),
                        ),
                    }
                }
                Item::Volume => {
                    let (percent, muted) = view.volume.expect("volume item implies level");
                    let color = if muted { theme.negative } else { fg };
                    icons::draw_speaker(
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use isle_core::{BatteryStatus, NetworkStatus};

    fn view() -> StatusView {
        StatusView {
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
            hovered: false,
            hidden: false,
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
            network: None,
            volume: None,
            battery: None,
            dnd: false,
            hovered: false,
            hidden: false,
        };
        assert!(status_pill_rect(&empty).is_none());
    }
}
