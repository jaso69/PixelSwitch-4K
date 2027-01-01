//! PDF pages as pictures. They are drawn by Poppler's own programs and not in here: a broken
//! document takes them down, and not the mixer.

use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, bail, ensure};

/// Some pages, full of drawings, take seconds.
const PATIENCE: Duration = Duration::from_secs(30);

/// BGRA, tightly packed.
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct Pdf {
    path: String,
    pub pages: usize,
    changed: Option<SystemTime>,
}

fn changed(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// What it writes; None: it was no longer wanted.
fn ask(command: &mut Command, stop: &dyn Fn() -> bool) -> anyhow::Result<Option<Vec<u8>>> {
    let name = command.get_program().to_string_lossy().into_owned();
    // Numbers with a point, and messages that can be recognised.
    let mut child = command.env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().with_context(|| t!("falta el programa «{name}» (paquete poppler-utils)", "the program “{name}” is missing (package poppler-utils)"))?;
    let (mut out, mut err) = (child.stdout.take().context("sin salida")?, child.stderr.take().context("sin salida")?);
    let out = std::thread::spawn(move || {
        let mut data = Vec::new();
        out.read_to_end(&mut data).map(|_| data)
    });
    let err = std::thread::spawn(move || {
        // All of it is read, or the program would wait, but only the beginning matters.
        let mut data = Vec::new();
        let _ = err.by_ref().take(4096).read_to_end(&mut data);
        let _ = std::io::copy(&mut err, &mut std::io::sink());
        String::from_utf8_lossy(&data).into_owned()
    });
    let begun = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s);
        }
        if stop() || begun.elapsed() > PATIENCE {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(4));
    };
    let (out, err) = (out.join(), err.join().unwrap_or_default());
    let Some(status) = status else {
        ensure!(stop(), tr("la página tarda demasiado", "the page is taking too long"));
        return Ok(None);
    };
    if !status.success() {
        if err.contains("Incorrect password") {
            bail!(tr("el PDF pide contraseña: guarda una copia sin ella", "the PDF asks for a password: save a copy without it"));
        }
        bail!(t!("el PDF no se puede leer: {}", "the PDF cannot be read: {}", err.lines().next().unwrap_or(tr("está dañado", "it is damaged"))));
    }
    Ok(Some(out.ok().context("sin salida")??))
}

/// A line of `pdfinfo`, without its title.
fn field<'a>(text: &'a str, title: impl Fn(&str) -> bool) -> Option<&'a str> {
    text.lines().filter_map(|l| l.split_once(':')).find(|(t, _)| title(t)).map(|(_, v)| v.trim())
}

/// How wide and tall it is seen, from what `pdfinfo` says of one page, and whether that is
/// after turning it on its side.
fn shape(text: &str) -> Option<((f64, f64), bool)> {
    let of = |what: &'static str| field(text, move |t| t.starts_with("Page ") && t.ends_with(what));
    let mut size = of(" size")?.split_whitespace().filter_map(|w| w.parse::<f64>().ok());
    let (w, h) = (size.next()?, size.next()?);
    let lying = of(" rot").is_some_and(|r| matches!(r, "90" | "270"));
    let (w, h) = if lying { (h, w) } else { (w, h) };
    (w > 0.0 && h > 0.0).then_some(((w, h), lying))
}

/// The largest with that shape that fits.
fn fit((w, h): (f64, f64), (width, height): (u32, u32)) -> (u32, u32) {
    let scale = (width as f64 / w).min(height as f64 / h);
    (((w * scale).round() as u32).clamp(1, width), ((h * scale).round() as u32).clamp(1, height))
}

/// A picture as `pdftoppm` gives it: `P6`, width, height, 255, and red, green and blue.
fn ppm(raw: &[u8]) -> Option<Page> {
    let mut rest = raw;
    let mut word = || {
        let from = rest.iter().position(|b| !b.is_ascii_whitespace())?;
        let to = from + rest[from..].iter().position(u8::is_ascii_whitespace)?;
        let w = std::str::from_utf8(&rest[from..to]).ok()?;
        rest = &rest[to + 1..];
        Some(w)
    };
    if word()? != "P6" {
        return None;
    }
    let (width, height) = (word()?.parse::<u32>().ok()?, word()?.parse::<u32>().ok()?);
    if word()? != "255" || width == 0 || height == 0 {
        return None;
    }
    let pixels = rest.get(..(width as usize).checked_mul(height as usize)?.checked_mul(3)?)?;
    Some(Page { width, height, data: pixels.as_chunks::<3>().0.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect() })
}

impl Pdf {
    pub fn open(path: &str, stop: &dyn Fn() -> bool) -> anyhow::Result<Option<Pdf>> {
        ensure!(path.starts_with('/'), tr("la ruta tiene que ser completa", "it has to be a full path"));
        ensure!(std::path::Path::new(path).is_file(), tr("no se encuentra el fichero", "the file cannot be found"));
        let changed = changed(path);
        let Some(text) = ask(Command::new("pdfinfo").arg(path), stop)? else { return Ok(None) };
        let pages = field(&String::from_utf8_lossy(&text), |t| t == "Pages").and_then(|p| p.parse().ok()).filter(|p| *p > 0).context(tr("el PDF no tiene páginas", "the PDF has no pages"))?;
        Ok(Some(Pdf { path: path.into(), pages, changed }))
    }

    /// Another version has been saved over it. Gone, as when its memory stick is taken out,
    /// it is not another one.
    pub fn stale(&self) -> bool {
        changed(&self.path).is_some_and(|c| Some(c) != self.changed)
    }

    /// Page `n`, from 1, as large as fits; None: it was no longer wanted.
    pub fn draw(&self, n: usize, room: (u32, u32), stop: &dyn Fn() -> bool) -> anyhow::Result<Option<Page>> {
        let n = n.to_string();
        let Some(text) = ask(Command::new("pdfinfo").args(["-f", &n, "-l", &n]).arg(&self.path), stop)? else { return Ok(None) };
        let (size, lying) = shape(&String::from_utf8_lossy(&text)).context(tr("página sin tamaño", "page with no size"))?;
        let (w, h) = fit(size, room);
        // It wants them as they are before turning the page.
        let (x, y) = if lying { (h, w) } else { (w, h) };
        // As it is seen on a screen: without what a printer would cut off.
        let mut draw = Command::new("pdftoppm");
        draw.args(["-q", "-cropbox", "-f", &n, "-l", &n, "-scale-to-x", &x.to_string(), "-scale-to-y", &y.to_string()]).arg(&self.path);
        let Some(raw) = ask(&mut draw, stop)? else { return Ok(None) };
        Ok(Some(ppm(&raw).context(tr("la página no se puede dibujar", "the page cannot be drawn"))?))
    }
}

/// One with as many pages as sizes, each of a plain colour, for the tests.
#[cfg(test)]
pub fn example(pages: &[(u32, u32, u32, [u8; 3])]) -> Vec<u8> {
    let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string()];
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 3 + i * 2)).collect();
    objects.push(format!("<</Type/Pages/Count {}/Kids[{kids}]>>", pages.len()));
    for (i, (w, h, rotate, [r, g, b])) in pages.iter().enumerate() {
        objects.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w} {h}]/Rotate {rotate}/Contents {} 0 R>>", 4 + i * 2));
        let paint = format!("{} {} {} rg 0 0 {w} {h} re f", *r as f32 / 255.0, *g as f32 / 255.0, *b as f32 / 255.0);
        objects.push(format!("<</Length {}>>stream\n{paint}\nendstream", paint.len()));
    }
    let mut out = "%PDF-1.4\n".to_string();
    let mut places = String::new();
    for (i, o) in objects.iter().enumerate() {
        places += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let table = out.len();
    let n = objects.len() + 1;
    out += &format!("xref\n0 {n}\n0000000000 65535 f \n{places}trailer<</Size {n}/Root 1 0 R>>\nstartxref\n{table}\n%%EOF\n");
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_pdfinfo_says() {
        let text = "Title: Page 1 size: no\nPages:           12\nPage    3 size:  595.276 x 841.89 pts (A4)\nPage    3 rot:   90\n";
        assert_eq!(field(text, |t| t == "Pages"), Some("12"));
        assert_eq!(shape(text), Some(((841.89, 595.276), true)));
        assert_eq!(fit((841.89, 595.276), (1920, 1080)), (1527, 1080));
        assert_eq!(fit((1600.0, 900.0), (1920, 1080)), (1920, 1080));
        assert_eq!(fit((9000.0, 1.0), (1920, 1080)), (1920, 1));
    }

    #[test]
    fn pictures() {
        let p = ppm(b"P6\n2 1\n255\n\x01\x02\x03\x0a\x0b\x0c").unwrap();
        assert_eq!((p.width, p.height, p.data), (2, 1, vec![3, 2, 1, 255, 12, 11, 10, 255]));
        assert!(ppm(b"P6\n2 2\n255\n\x01\x02\x03").is_none() && ppm(b"P6 9").is_none() && ppm(b"").is_none());
    }

    #[test]
    fn a_document() {
        let path = std::env::temp_dir().join(format!("pixelswitch-{}.pdf", std::process::id()));
        std::fs::write(&path, example(&[(1600, 900, 0, [255, 0, 0]), (600, 800, 90, [0, 0, 255])])).unwrap();
        let name = path.display().to_string();
        let go = || false;
        let pdf = Pdf::open(&name, &go).unwrap().unwrap();
        assert_eq!(pdf.pages, 2);
        let draw = |n| pdf.draw(n, (1920, 1080), &go).unwrap().unwrap();
        let (a, b) = (draw(1), draw(2));
        assert_eq!((a.width, a.height, &a.data[..4]), (1920, 1080, &[0, 0, 255, 255][..]));
        // On its side: wider than tall.
        assert_eq!((b.width, b.height, &b.data[..4]), (1440, 1080, &[255, 0, 0, 255][..]));
        assert!(pdf.draw(1, (1920, 1080), &|| true).unwrap().is_none());
        assert!(!pdf.stale());
        std::fs::write(&path, "nada").unwrap();
        assert!(pdf.stale() && Pdf::open(&name, &go).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(!pdf.stale() && Pdf::open(&name, &go).is_err() && Pdf::open("-v", &go).is_err());
    }
}
