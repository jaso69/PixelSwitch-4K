//! Looking for pictures and videos in this computer, for the interfaces: they may be in
//! another one, so it is the engine that looks.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use anyhow::Context;
use base64::Engine as _;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Event, FileEntry, FileKind, Folder};

use crate::input::{Running, lock};
use crate::pdf::Pdf;

/// The most entries of a folder that are sent.
const MOST: usize = 3000;
const THUMB: (u32, u32) = (240, 135);

fn folder(name: &str, path: PathBuf) -> Folder {
    Folder { name: name.into(), path: path.display().to_string() }
}

/// Where to begin: memory sticks first, which is how things arrive on the day.
fn places() -> Vec<Folder> {
    let user = std::env::var("USER").unwrap_or_default();
    let mut all = Vec::new();
    for base in [format!("/media/{user}"), format!("/run/media/{user}")] {
        for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
            all.push(folder(&format!("USB: {}", e.file_name().to_string_lossy()), e.path()));
        }
    }
    use gst::glib::UserDirectory as D;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    for (name, which) in [(tr("Descargas", "Downloads"), D::Downloads), (tr("Escritorio", "Desktop"), D::Desktop), (tr("Vídeos", "Videos"), D::Videos), (tr("Imágenes", "Pictures"), D::Pictures), (tr("Documentos", "Documents"), D::Documents)] {
        // One that is not there is given as the home folder.
        if let Some(p) = gst::glib::user_special_dir(which).filter(|p| Some(p) != home.as_ref() && p.is_dir()) {
            all.push(folder(name, p));
        }
    }
    all.extend(home.map(|h| folder(tr("Carpeta personal", "Home folder"), h)));
    all.push(folder(tr("Todo el equipo", "Whole computer"), "/".into()));
    all
}

/// The folders, pictures and videos of `dir`, or of the nearest one that is there; None: of
/// the first place.
pub fn browse(dir: Option<String>) -> Event {
    let places = places();
    let dir = dir.map(PathBuf::from).filter(|d| d.is_absolute()).or_else(|| places.first().map(|p| p.path.clone().into())).unwrap_or_else(|| "/".into());
    // The memory stick may have gone, and the recordings' folder is not there until the first.
    let dir = dir.ancestors().find(|d| d.is_dir()).map(PathBuf::from).unwrap_or(dir);
    let mut entries = Vec::new();
    let mut trouble = None;
    match std::fs::read_dir(&dir) {
        Ok(found) => {
            for e in found.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                // The path has to survive the trip as text.
                let Some(path) = e.path().to_str().map(String::from) else { continue };
                if name.starts_with('.') {
                    continue;
                }
                // Following links.
                let Ok(meta) = std::fs::metadata(e.path()) else { continue };
                let kind = if meta.is_dir() { FileKind::Folder } else if let Some(k) = FileKind::of(&name) { k } else { continue };
                let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                entries.push(FileEntry { name, path, kind, size: meta.len(), modified });
            }
        }
        Err(e) => trouble = Some(if e.kind() == std::io::ErrorKind::PermissionDenied { tr("sin permiso para ver esta carpeta", "no permission to see this folder").into() } else { t!("no se puede ver esta carpeta: {e}", "this folder cannot be shown: {e}") }),
    }
    entries.sort_by_key(|e| (e.kind != FileKind::Folder, std::cmp::Reverse(e.modified)));
    entries.truncate(MOST);
    Event::Files { up: dir.parent().map(|p| p.display().to_string()), dir: dir.display().to_string(), places, entries, trouble }
}

fn shrink(p: image::DynamicImage) -> anyhow::Result<String> {
    // Over grey, for white logos with nothing behind to be seen.
    let small = p.thumbnail(THUMB.0, THUMB.1).into_rgba8();
    let rgb = image::RgbImage::from_fn(small.width(), small.height(), |x, y| {
        let [r, g, b, a] = small.get_pixel(x, y).0;
        image::Rgb([r, g, b].map(|c| ((c as u32 * a as u32 + 70 * (255 - a as u32)) / 255) as u8))
    });
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 75).encode_image(&rgb)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(jpeg))
}

/// A picture of the video a little after it begins: the beginning is often black.
fn still(path: &Path) -> anyhow::Result<image::DynamicImage> {
    let pipeline = Running(gst::Pipeline::new());
    let src = gst::ElementFactory::make("uridecodebin").property("uri", gst::glib::filename_to_uri(path, None)?.as_str()).build()?;
    let convert = gst::ElementFactory::make("videoconvert").build()?;
    let scale = gst::ElementFactory::make("videoscale").build()?;
    let caps = gst::Caps::builder("video/x-raw").field("format", "RGB").field("width", THUMB.0 as i32).field("pixel-aspect-ratio", gst::Fraction::new(1, 1)).build();
    let sink = gst_app::AppSink::builder().caps(&caps).sync(false).build();
    pipeline.0.add_many([&src, &convert, &scale, sink.upcast_ref()])?;
    gst::Element::link_many([&convert, &scale, sink.upcast_ref()])?;
    let into = convert.static_pad("sink").context("sin entrada")?;
    src.connect_pad_added(move |_, pad| {
        let video = pad.current_caps().and_then(|c| c.structure(0).map(|s| s.name().starts_with("video/"))).unwrap_or(false);
        if video && !into.is_linked() {
            let _ = pad.link(&into);
        }
    });
    let wait = gst::ClockTime::from_seconds(4);
    pipeline.0.set_state(gst::State::Paused)?;
    pipeline.0.state(wait).0?;
    if let Some(length) = pipeline.0.query_duration::<gst::ClockTime>() {
        let at = (length / 10).min(gst::ClockTime::from_seconds(5));
        if pipeline.0.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, at).is_ok() {
            let _ = pipeline.0.state(wait);
        }
    }
    let sample = sink.try_pull_preroll(wait).context("sin imagen")?;
    let info = gst_video::VideoInfo::from_caps(sample.caps().context("sin formato")?)?;
    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(sample.buffer().context("sin datos")?, &info)?;
    let (row, stride) = (info.width() as usize * 3, info.stride()[0] as usize);
    let data = frame.plane_data(0)?.chunks(stride).take(info.height() as usize).flat_map(|r| &r[..row.min(r.len())]).copied().collect();
    Ok(image::RgbImage::from_raw(info.width(), info.height(), data).context("imagen incompleta")?.into())
}

fn thumb(path: &str) -> anyhow::Result<String> {
    let p = Path::new(path);
    match FileKind::of(path) {
        Some(FileKind::Image) => shrink(image::ImageReader::open(p)?.with_guessed_format()?.decode()?),
        Some(FileKind::Video) => shrink(still(p)?),
        Some(FileKind::Pdf) => {
            let go = || false;
            let page = Pdf::open(path, &go)?.context("cerrado")?.draw(1, (THUMB.0 * 2, THUMB.1 * 2), &go)?.context("cerrado")?;
            let rgb = page.data.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
            shrink(image::RgbImage::from_raw(page.width, page.height, rgb).context("imagen incompleta")?.into())
        }
        _ => anyhow::bail!("no es una imagen, un vídeo ni un PDF"),
    }
}

/// Makes the small pictures, apart from everything else and a few at a time.
pub struct Thumbs {
    jobs: Sender<(u64, u64, String)>,
    /// The client and the folder they are for: the ones of a folder already left are not made.
    now: Arc<AtomicU64>,
}

impl Thumbs {
    pub fn start(out: Sender<(u64, Event)>) -> Thumbs {
        let (jobs, rx) = channel::<(u64, u64, String)>();
        let rx = Arc::new(std::sync::Mutex::new(rx));
        let now = Arc::new(AtomicU64::new(0));
        for _ in 0..2 {
            let (rx, out, now) = (rx.clone(), out.clone(), now.clone());
            std::thread::spawn(move || {
                // What is on air goes first.
                unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 15) };
                loop {
                    let Ok((id, asked, path)) = lock(&rx).recv() else { return };
                    if asked != now.load(Ordering::Relaxed) {
                        continue;
                    }
                    let made = std::panic::catch_unwind(|| thumb(&path).ok()).unwrap_or_default();
                    if out.send((id, Event::Thumb { path, jpeg: made })).is_err() {
                        return;
                    }
                }
            });
        }
        Thumbs { jobs, now }
    }

    /// Another folder is going to be seen.
    pub fn forget(&self) {
        self.now.fetch_add(1, Ordering::Relaxed);
    }

    pub fn ask(&self, id: u64, path: String) {
        let _ = self.jobs.send((id, self.now.load(Ordering::Relaxed), path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder() {
        let dir = std::env::temp_dir().join(format!("pixelswitch-ficheros-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Carpeta")).unwrap();
        for f in ["logo.PNG", "notas.txt", "charla.Pdf", ".oculto.png", "corto.mp4"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let Event::Files { entries, up, trouble, .. } = browse(Some(dir.display().to_string())) else { panic!() };
        std::fs::remove_dir_all(&dir).unwrap();
        let mut names: Vec<_> = entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(names.remove(0), ("Carpeta", FileKind::Folder));
        names.sort_by_key(|n| n.0);
        assert_eq!(names, [("charla.Pdf", FileKind::Pdf), ("corto.mp4", FileKind::Video), ("logo.PNG", FileKind::Image)]);
        assert!(up.is_some() && trouble.is_none());
        let Event::Files { dir, trouble, .. } = browse(Some("/no/existe".into())) else { panic!() };
        assert!(dir == "/" && trouble.is_none());
    }
}
