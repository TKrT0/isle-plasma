//! Text and QR codes out of pictures, and QR codes out of text, with the tools people
//! already have for it: `zbarimg`, `tesseract` and `qrencode`. Everything here blocks: call
//! it from a thread.

use crate::events::{EventSink, SystemEvent};
use isle_core::QrCode;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A picture in the private runtime directory, deleted when dropped.
struct TempPicture(PathBuf);

impl TempPicture {
    fn new(name: &str) -> Option<Self> {
        let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
        Some(Self(
            dir.join(format!("isle-{name}-{}.png", std::process::id())),
        ))
    }
}

impl Drop for TempPicture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| missing(program, &err))?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn missing(program: &str, err: &std::io::Error) -> String {
    match err.kind() {
        ErrorKind::NotFound => format!("Falta instalar {program}"),
        _ => format!("{program}: {err}"),
    }
}

/// The QR or bar code in a picture, or else its text.
fn read_picture(path: &Path) -> Result<(String, bool), String> {
    let file = path.to_string_lossy();
    // Without zbar there is still the text. `binary` keeps it from guessing the encoding,
    // which turns accents into Chinese.
    // ponytail: two codes in one region come out joined; split them if anyone needs it.
    if let Ok(code) = run(
        "zbarimg",
        &["--raw", "-q", "--nodbus", "--oneshot", "-Sbinary", &file],
    ) && !code.trim().is_empty()
    {
        return Ok((code.trim_end().to_string(), true));
    }
    // Screen text is far smaller than the print tesseract was trained on.
    let big = TempPicture::new("ocr").ok_or("Sin XDG_RUNTIME_DIR")?;
    let picture = image::open(path)
        .map_err(|err| err.to_string())?
        .into_luma8();
    let (w, h) = picture.dimensions();
    let by = (6000 / w.max(h).max(1)).clamp(1, 3);
    image::imageops::resize(
        &picture,
        w * by,
        h * by,
        image::imageops::FilterType::CatmullRom,
    )
    .save(&big.0)
    .map_err(|err| err.to_string())?;
    let langs = run("tesseract", &["--list-langs"])?;
    let langs = if langs.lines().any(|l| l == "spa") {
        "spa+eng"
    } else {
        "eng"
    };
    let big = big.0.to_string_lossy().into_owned();
    let text = run("tesseract", &[&big, "stdout", "-l", langs, "--psm", "6"])?;
    let text = text.trim();
    if text.is_empty() {
        return Err("No encontré texto".into());
    }
    Ok((text.to_string(), false))
}

fn report(read: Result<(String, bool), String>, sink: &EventSink) {
    sink(match read {
        Ok((text, code)) => SystemEvent::Scanned { text, code },
        Err(why) => SystemEvent::InfoToast {
            title: "No se copió".into(),
            failed: true,
            subtitle: why,
        },
    });
}

/// Lets the user choose a region of the screen and reads it. Silent if they cancel.
pub fn scan_region(sink: &EventSink) {
    let Some(shot) = TempPicture::new("scan") else {
        return;
    };
    let path = shot.0.to_string_lossy().into_owned();
    // The delay lets the island close first.
    let args = ["-b", "-n", "-r", "-d", "400", "-o", &path];
    if let Err(why) = run("spectacle", &args) {
        return report(Err(why), sink);
    }
    if shot.0.exists() {
        report(read_picture(&shot.0), sink);
    }
}

/// Reads a picture from the clipboard.
pub fn scan_bytes(bytes: &[u8], sink: &EventSink) {
    let read = TempPicture::new("scan")
        .ok_or_else(|| "Sin XDG_RUNTIME_DIR".to_string())
        .and_then(|file| {
            std::fs::write(&file.0, bytes).map_err(|err| err.to_string())?;
            read_picture(&file.0)
        });
    report(read, sink);
}

pub fn encode_qr(text: &str) -> Result<QrCode, String> {
    let program = "qrencode";
    let mut child = Command::new(program)
        .args(["-8", "-l", "L", "-m", "0", "-t", "ASCII", "-o", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| missing(program, &err))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|err| err.to_string())?;
    }
    let out = child.wait_with_output().map_err(|err| err.to_string())?;
    let art = String::from_utf8_lossy(&out.stdout);
    QrCode::from_ascii(&art, text.to_string()).ok_or_else(|| "No cabe en un QR".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs qrencode and zbarimg"]
    fn a_code_reads_back() {
        let text = "https://kde.org/ñandú?a=1";
        let qr = encode_qr(text).unwrap();
        // Drawn as isle does: four light modules around.
        let side = (qr.size as u32 + 8) * 4;
        let picture = image::GrayImage::from_fn(side, side, |x, y| {
            let at = |p: u32| (p / 4).checked_sub(4).filter(|p| (*p as usize) < qr.size);
            let dark = at(x)
                .zip(at(y))
                .is_some_and(|(x, y)| qr.dark[y as usize * qr.size + x as usize]);
            image::Luma([if dark { 0 } else { 255 }])
        });
        let file = TempPicture::new("test").unwrap();
        picture.save(&file.0).unwrap();
        assert_eq!(read_picture(&file.0).unwrap(), (text.to_string(), true));
    }
}
