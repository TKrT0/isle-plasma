//! What a copied text is, so that its card can offer something to do with it.

use crate::theme::Rgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Flavor {
    #[default]
    Plain,
    /// A single web address.
    Link,
    Color(Rgba),
}

pub fn flavor(text: &str) -> Flavor {
    let text = text.trim();
    if text.len() > 2048 || text.contains(char::is_whitespace) && !text.starts_with("rgb") {
        return Flavor::Plain;
    }
    if let Some(color) = color(text) {
        return Flavor::Color(color);
    }
    let host = ["https://", "http://"]
        .iter()
        .find_map(|scheme| text.strip_prefix(scheme));
    match host {
        Some(host) if host.starts_with(|c: char| c.is_alphanumeric() || c == '[') => Flavor::Link,
        _ => Flavor::Plain,
    }
}

/// `#2af`, `#22AAFF`, `rgb(34, 170, 255)`.
fn color(text: &str) -> Option<Rgba> {
    if let Some(hex) = text.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let full = match hex.len() {
            3 => hex.chars().flat_map(|c| [c, c]).collect(),
            6 | 8 => hex[..6].to_string(),
            _ => return None,
        };
        let part = |i: usize| u8::from_str_radix(&full[i..i + 2], 16).ok();
        return Some(Rgba::rgb(part(0)?, part(2)?, part(4)?));
    }
    let inner = text.strip_prefix("rgb(")?.strip_suffix(')')?;
    let mut parts = inner.split(',').map(|p| p.trim().parse::<u8>().ok());
    let rgb = Rgba::rgb(parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(rgb)
}

/// Lower case without accents, to search as people type.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            c => c,
        })
        .collect()
}

/// A QR code as `size` × `size` dark or light modules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrCode {
    pub size: usize,
    pub dark: Vec<bool>,
    pub text: String,
}

impl QrCode {
    /// Reads `qrencode -t ASCII -m 0`: two characters per module.
    pub fn from_ascii(art: &str, text: String) -> Option<Self> {
        let rows: Vec<&[u8]> = art.lines().map(str::as_bytes).collect();
        let size = rows.len();
        if size < 21 || rows.iter().any(|r| r.len() != size * 2) {
            return None;
        }
        let dark = rows
            .iter()
            .flat_map(|r| r.chunks(2).map(|m| m[0] == b'#'))
            .collect();
        Some(Self { size, dark, text })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_links_and_colours_from_text() {
        for link in ["https://kde.org/a?b=c", " http://localhost:3000\n"] {
            assert_eq!(flavor(link), Flavor::Link);
        }
        let blue = Flavor::Color(Rgba::rgb(0x22, 0xaa, 0xff));
        for c in ["#2af", "#22AAFF", "#22aaff80", "rgb(34, 170, 255)"] {
            assert_eq!(flavor(c), blue, "{c}");
        }
        for plain in [
            "hola",
            "https://",
            "ver https://kde.org",
            "#12345",
            "#ñññ",
            "rgb(1,2)",
            "rgb(300,0,0)",
            "file:///etc/passwd",
            "",
        ] {
            assert_eq!(flavor(plain), Flavor::Plain, "{plain}");
        }
        assert_eq!(fold("Código ÜTIL"), "codigo util");
    }

    #[test]
    fn reads_qrencode_output() {
        let row = "##  ".repeat(10) + "##";
        let art = vec![row; 21].join("\n");
        let qr = QrCode::from_ascii(&art, "x".into()).unwrap();
        assert_eq!((qr.size, qr.dark.len()), (21, 441));
        assert!(qr.dark[0] && !qr.dark[1] && qr.dark[2]);
        assert!(QrCode::from_ascii("##\n##", "x".into()).is_none());
    }
}
