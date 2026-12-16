//! Text shaping, glyph/icon caches and blitting.

use super::*;

impl Renderer {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_text(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        y: f32,
        font_size_logical: f32,
        bold: bool,
        color: Rgba,
        scale: f32,
    ) -> f32 {
        if color.a == 0 || text.is_empty() {
            return 0.0;
        }
        let font_px = font_size_logical * scale;
        let style_key = (((font_px * 100.0).round().max(1.0) as u32) << 1) | u32::from(bold);
        self.text_cache_gen = self.text_cache_gen.wrapping_add(1);
        let current_gen = self.text_cache_gen;

        let origin_x = (x * scale).round() as i32;
        let origin_y = (y * scale).round() as i32;

        // Fast path: blit cached rasterized glyph mask with dynamic color/alpha tinting.
        if let Some(entry) = self
            .text_cache
            .get_mut(&style_key)
            .and_then(|m| m.get_mut(text))
        {
            entry.last_used = current_gen;
            blit_cached_text(pixmap, entry, origin_x, origin_y, color);
            return (entry.min_x + entry.width) as f32 / scale;
        }

        // Cache miss: shape & rasterize once with white base color so monochrome text is reusable across all colors/alphas.
        let line_h = (font_px * 1.25).ceil();
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(font_px, line_h));
        buffer.set_size(
            &mut self.font_system,
            Some(800.0 * scale),
            Some(line_h * 2.0),
        );

        let family =
            if self.font_family.eq_ignore_ascii_case("sans serif") || self.font_family.is_empty() {
                Family::SansSerif
            } else {
                Family::Name(&self.font_family)
            };
        let mut attrs = Attrs::new().family(family);
        if bold {
            attrs = attrs.weight(Weight::SEMIBOLD);
        }

        buffer.set_text(&mut self.font_system, text, &attrs, Shaping::Advanced);
        buffer.shape_until_scroll(&mut self.font_system, false);

        let mut samples: Vec<(i32, i32, u8, u8, u8, u8)> = Vec::new();
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;
        let mut is_mono = true;

        buffer.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            CosmicColor::rgba(255, 255, 255, 255),
            |gx, gy, _gw, _gh, glyph_color| {
                let sa = glyph_color.a();
                if sa == 0 {
                    return;
                }
                let (r, g, b) = (glyph_color.r(), glyph_color.g(), glyph_color.b());
                if r != 255 || g != 255 || b != 255 {
                    is_mono = false;
                }
                if gx < min_x {
                    min_x = gx;
                }
                if gy < min_y {
                    min_y = gy;
                }
                if gx > max_x {
                    max_x = gx;
                }
                if gy > max_y {
                    max_y = gy;
                }
                samples.push((gx, gy, r, g, b, sa));
            },
        );

        let cached = if samples.is_empty() {
            CachedText {
                min_x: 0,
                min_y: 0,
                width: 0,
                height: 0,
                pixels: CachedPixels::Alpha(Vec::new()),
                last_used: current_gen,
            }
        } else {
            let cw = max_x - min_x + 1;
            let ch = max_y - min_y + 1;
            let pixels = if is_mono {
                let mut mask = vec![0u8; (cw * ch) as usize];
                for &(gx, gy, _, _, _, sa) in &samples {
                    let idx = ((gy - min_y) * cw + (gx - min_x)) as usize;
                    let dst_a = mask[idx] as u32;
                    let src_a = sa as u32;
                    mask[idx] = (src_a + (dst_a * (255 - src_a) + 127) / 255).min(255) as u8;
                }
                CachedPixels::Alpha(mask)
            } else {
                let mut rgba = vec![0u8; (cw * ch * 4) as usize];
                for &(gx, gy, r, g, b, sa) in &samples {
                    let idx = (((gy - min_y) * cw + (gx - min_x)) * 4) as usize;
                    blend_premul_pixel(&mut rgba[idx..idx + 4], r, g, b, sa);
                }
                CachedPixels::Rgba(rgba)
            };
            CachedText {
                min_x,
                min_y,
                width: cw,
                height: ch,
                pixels,
                last_used: current_gen,
            }
        };

        blit_cached_text(pixmap, &cached, origin_x, origin_y, color);
        let ink_w = (cached.min_x + cached.width) as f32 / scale;

        // Keep cache bounded (~256 unique strings, < ~400 KB) by evicting cold entries.
        if self.text_cache_count >= 256 {
            let cutoff = current_gen.saturating_sub(96);
            let mut kept = 0usize;
            self.text_cache.retain(|_, bucket| {
                bucket.retain(|_, v| v.last_used >= cutoff);
                kept += bucket.len();
                !bucket.is_empty()
            });
            self.text_cache_count = kept;
            if self.text_cache_count >= 224 {
                self.text_cache.clear();
                self.text_cache_count = 0;
            }
        }

        let bucket = self.text_cache.entry(style_key).or_default();
        if bucket.insert(text.to_string(), cached).is_none() {
            self.text_cache_count += 1;
        }
        ink_w
    }

    /// Logical width of `text` as `draw_text` renders it (shaped once, then cached).
    pub(in crate::renderer) fn text_width(
        &mut self,
        text: &str,
        font_size_logical: f32,
        bold: bool,
        scale: f32,
    ) -> f32 {
        let mut probe = Pixmap::new(1, 1).expect("1x1 pixmap");
        self.draw_text(
            &mut probe,
            text,
            -10_000.0,
            0.0,
            font_size_logical,
            bold,
            Rgba::rgb(255, 255, 255),
            scale,
        )
    }

    pub(in crate::renderer) fn draw_cached_icon(
        &mut self,
        pixmap: &mut Pixmap,
        icon: CachedIconId,
        cx_px: f32,
        cy_px: f32,
        size_px: f32,
        color: Rgba,
    ) {
        if color.a == 0 || size_px <= 0.5 {
            return;
        }
        let size_tenths = (size_px * 10.0).round().max(1.0) as u32;
        let key = (icon, size_tenths);
        let origin_x = cx_px.round() as i32;
        let origin_y = cy_px.round() as i32;

        if let Some(cached) = self.icon_cache.get(&key) {
            blit_cached_text(pixmap, cached, origin_x, origin_y, color);
            return;
        }

        // Rasterize the icon once into a tiny scratch pixmap in white; its alpha channel
        // becomes a reusable coverage mask for any tint/opacity.
        let dim = (size_px.ceil() as u32 + 12).max(16);
        let half = (dim / 2) as f32;
        let Some(mut scratch) = Pixmap::new(dim, dim) else {
            return;
        };
        let white = Rgba::rgb(255, 255, 255);
        match icon {
            CachedIconId::Sun => icons::draw_sun(&mut scratch, half, half, size_px, white),
            CachedIconId::Sliders => icons::draw_sliders(&mut scratch, half, half, size_px, white),
            CachedIconId::Bluetooth => {
                icons::draw_bluetooth(&mut scratch, half, half, size_px, white)
            }
            CachedIconId::NightLight => {
                icons::draw_night_light(&mut scratch, half, half, size_px, white)
            }
            CachedIconId::Mic => icons::draw_mic(&mut scratch, half, half, size_px, white),
            CachedIconId::MicMuted => {
                icons::draw_mic_muted(&mut scratch, half, half, size_px, white)
            }
            CachedIconId::Play => {
                icons::draw_play_pause(&mut scratch, half, half, size_px, false, white)
            }
            CachedIconId::Pause => {
                icons::draw_play_pause(&mut scratch, half, half, size_px, true, white)
            }
            CachedIconId::Reset => icons::draw_reset(&mut scratch, half, half, size_px, white),
            CachedIconId::Timer => icons::draw_timer_icon(&mut scratch, half, half, size_px, white),
            CachedIconId::Clipboard => {
                icons::draw_clipboard_icon(&mut scratch, half, half, size_px, white)
            }
            CachedIconId::Calendar => {
                icons::draw_calendar_icon(&mut scratch, half, half, size_px, white)
            }
            CachedIconId::Usage => icons::draw_usage_icon(&mut scratch, half, half, size_px, white),
            CachedIconId::AgyMark => icons::draw_agy_mark(&mut scratch, half, half, size_px, white),
            CachedIconId::Bell => icons::draw_bell(&mut scratch, half, half, size_px, white),
            CachedIconId::Cup => icons::draw_cup(&mut scratch, half, half, size_px, white),
            CachedIconId::Dropper => icons::draw_dropper(&mut scratch, half, half, size_px, white),
            CachedIconId::Moon => icons::draw_moon(&mut scratch, half, half, size_px, white),
            CachedIconId::Close => icons::draw_close(&mut scratch, half, half, size_px, white),
            CachedIconId::Check => icons::draw_check(&mut scratch, half, half, size_px, white),
            CachedIconId::Bolt => icons::draw_bolt(&mut scratch, half, half, size_px, white),
            CachedIconId::Trash => icons::draw_trash(&mut scratch, half, half, size_px, white),
            CachedIconId::Shelf => icons::draw_shelf_icon(&mut scratch, half, half, size_px, white),
            CachedIconId::Reminders => {
                icons::draw_reminders_icon(&mut scratch, half, half, size_px, white)
            }
            CachedIconId::Image => icons::draw_image_icon(&mut scratch, half, half, size_px, white),
            CachedIconId::File => icons::draw_file_icon(&mut scratch, half, half, size_px, white),
            CachedIconId::TextLines => {
                icons::draw_text_lines_icon(&mut scratch, half, half, size_px, white)
            }
        }

        let data = scratch.data();
        let dim_i = dim as i32;
        let half_i = (dim / 2) as i32;
        let mut min_x = dim_i;
        let mut min_y = dim_i;
        let mut max_x = -1i32;
        let mut max_y = -1i32;

        for y in 0..dim_i {
            for x in 0..dim_i {
                let a = data[((y * dim_i + x) * 4 + 3) as usize];
                if a > 0 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }

        let cached = if max_x < min_x {
            CachedText {
                min_x: 0,
                min_y: 0,
                width: 0,
                height: 0,
                pixels: CachedPixels::Alpha(Vec::new()),
                last_used: 0,
            }
        } else {
            let cw = max_x - min_x + 1;
            let ch = max_y - min_y + 1;
            let mut mask = vec![0u8; (cw * ch) as usize];
            for y in min_y..=max_y {
                for x in min_x..=max_x {
                    let a = data[((y * dim_i + x) * 4 + 3) as usize];
                    mask[((y - min_y) * cw + (x - min_x)) as usize] = a;
                }
            }
            CachedText {
                min_x: min_x - half_i,
                min_y: min_y - half_i,
                width: cw,
                height: ch,
                pixels: CachedPixels::Alpha(mask),
                last_used: 0,
            }
        };

        blit_cached_text(pixmap, &cached, origin_x, origin_y, color);
        if self.icon_cache.len() >= 128 {
            self.icon_cache.clear();
        }
        self.icon_cache.insert(key, cached);
    }
}

/// Builds a slim `FontSystem` loading only the configured family (regular/semibold/bold) plus
/// sans-serif and emoji fallbacks via `fc-match`, avoiding indexing hundreds of unused system fonts.
pub(in crate::renderer) fn build_slim_font_system(font_family: &str) -> FontSystem {
    let mut queries: Vec<String> = Vec::with_capacity(7);
    let trimmed = font_family.trim();
    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("sans serif") {
        queries.push(trimmed.to_string());
        queries.push(format!("{trimmed}:weight=semibold"));
        queries.push(format!("{trimmed}:weight=bold"));
    }
    queries.push("sans-serif".to_string());
    queries.push("sans-serif:weight=semibold".to_string());
    queries.push("sans-serif:weight=bold".to_string());
    queries.push("Noto Color Emoji".to_string());

    let mut seen = HashSet::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    for q in &queries {
        if let Ok(out) = Command::new("fc-match")
            .args(["--format=%{file}", q])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            && out.status.success()
            && let Ok(raw) = String::from_utf8(out.stdout)
        {
            let p = PathBuf::from(raw.trim());
            if p.is_file() && seen.insert(p.clone()) {
                paths.push(p);
            }
        }
    }

    if paths.is_empty() {
        return FontSystem::new();
    }

    let mut db = cosmic_text::fontdb::Database::new();
    for path in &paths {
        let _ = db.load_font_file(path);
    }
    if db.is_empty() {
        return FontSystem::new();
    }

    let first_family = db
        .faces()
        .next()
        .and_then(|f| f.families.first())
        .map(|(name, _)| name.clone());
    if let Some(first_family) = first_family {
        db.set_sans_serif_family(first_family);
    }

    let locale = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .ok()
        .and_then(|s| s.split('.').next().map(|l| l.replace('_', "-")))
        .filter(|s| !s.is_empty() && s != "C" && s != "POSIX")
        .unwrap_or_else(|| "en-US".to_string());

    FontSystem::new_with_locale_and_db(locale, db)
}

pub(in crate::renderer) fn blit_cached_text(
    pixmap: &mut Pixmap,
    cached: &CachedText,
    origin_x: i32,
    origin_y: i32,
    color: Rgba,
) {
    if cached.width <= 0 || cached.height <= 0 {
        return;
    }
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    let base_x = origin_x + cached.min_x;
    let base_y = origin_y + cached.min_y;
    let x_start = base_x.max(0);
    let y_start = base_y.max(0);
    let x_end = (base_x + cached.width).min(w);
    let y_end = (base_y + cached.height).min(h);
    if x_start >= x_end || y_start >= y_end {
        return;
    }

    let pixels = pixmap.data_mut();
    let cw = cached.width;
    let ca = color.a as u32;

    match &cached.pixels {
        CachedPixels::Alpha(mask) => {
            for row in y_start..y_end {
                let src_row = ((row - base_y) * cw) as usize;
                let dst_row = (row * w) as usize;
                for col in x_start..x_end {
                    let cov = mask[src_row + (col - base_x) as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let sa = if ca == 255 {
                        cov
                    } else {
                        (cov * ca + 127) / 255
                    };
                    if sa == 0 {
                        continue;
                    }
                    let idx = (dst_row + col as usize) * 4;
                    blend_premul_pixel(
                        &mut pixels[idx..idx + 4],
                        color.r,
                        color.g,
                        color.b,
                        sa as u8,
                    );
                }
            }
        }
        CachedPixels::Rgba(rgba) => {
            for row in y_start..y_end {
                let src_row = ((row - base_y) * cw) as usize;
                let dst_row = (row * w) as usize;
                for col in x_start..x_end {
                    let s_idx = (src_row + (col - base_x) as usize) * 4;
                    let sa = rgba[s_idx + 3] as u32;
                    if sa == 0 {
                        continue;
                    }
                    let eff_a = if ca == 255 { sa } else { (sa * ca + 127) / 255 };
                    if eff_a == 0 {
                        continue;
                    }
                    let sr = if ca == 255 {
                        rgba[s_idx] as u32
                    } else {
                        (rgba[s_idx] as u32 * ca + 127) / 255
                    };
                    let sg = if ca == 255 {
                        rgba[s_idx + 1] as u32
                    } else {
                        (rgba[s_idx + 1] as u32 * ca + 127) / 255
                    };
                    let sb = if ca == 255 {
                        rgba[s_idx + 2] as u32
                    } else {
                        (rgba[s_idx + 2] as u32 * ca + 127) / 255
                    };
                    let inv = 255 - eff_a;
                    let idx = (dst_row + col as usize) * 4;
                    pixels[idx] = (sr + (pixels[idx] as u32 * inv + 127) / 255).min(255) as u8;
                    pixels[idx + 1] =
                        (sg + (pixels[idx + 1] as u32 * inv + 127) / 255).min(255) as u8;
                    pixels[idx + 2] =
                        (sb + (pixels[idx + 2] as u32 * inv + 127) / 255).min(255) as u8;
                    pixels[idx + 3] =
                        (eff_a + (pixels[idx + 3] as u32 * inv + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

#[inline]
pub(in crate::renderer) fn blend_premul_pixel(dst: &mut [u8], sr: u8, sg: u8, sb: u8, sa: u8) {
    let alpha = sa as u32;
    let inv = 255 - alpha;
    let sr_p = (sr as u32 * alpha + 127) / 255;
    let sg_p = (sg as u32 * alpha + 127) / 255;
    let sb_p = (sb as u32 * alpha + 127) / 255;

    dst[0] = (sr_p + (dst[0] as u32 * inv + 127) / 255).min(255) as u8;
    dst[1] = (sg_p + (dst[1] as u32 * inv + 127) / 255).min(255) as u8;
    dst[2] = (sb_p + (dst[2] as u32 * inv + 127) / 255).min(255) as u8;
    dst[3] = (alpha + (dst[3] as u32 * inv + 127) / 255).min(255) as u8;
}

pub(in crate::renderer) fn wrap_lines(
    text: &str,
    max_chars: usize,
    max_lines: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let word_len = word.chars().count();
        let cur_len = current.chars().count();
        if cur_len > 0 && cur_len + 1 + word_len > max_chars {
            lines.push(std::mem::take(&mut current));
            if lines.len() >= max_lines {
                break;
            }
        }
        if !current.is_empty() {
            current.push(' ');
        }
        if current.chars().count() + word_len > max_chars {
            let take = max_chars.saturating_sub(current.chars().count());
            current.extend(word.chars().take(take));
            lines.push(std::mem::take(&mut current));
            if lines.len() >= max_lines {
                break;
            }
        } else {
            current.push_str(word);
        }
    }
    if !current.is_empty() && lines.len() < max_lines {
        lines.push(current);
    }
    if lines.len() == max_lines
        && text.chars().count() > max_chars * max_lines
        && let Some(last) = lines.last_mut()
    {
        let trimmed: String = last.chars().take(max_chars.saturating_sub(1)).collect();
        *last = format!("{trimmed}…");
    }
    lines
}

pub(in crate::renderer) fn truncate(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}
