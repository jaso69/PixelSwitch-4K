//! An input: a thread that keeps its source going, whatever happens to it, and leaves
//! the latest frame where the engine picks it up. The engine never waits for one.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context;
use gst::glib::translate::ToGlibPtr;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_sdp as gst_sdp;
use gstreamer_video as gst_video;
use gst_video::prelude::*;
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Format, Kind, Pattern, Signal};
use tracing::{info, warn};

use crate::decklink;
use crate::feed::Feed;
use crate::gpu::{Gpu, colour};
use crate::pdf::{Page, Pdf};
use crate::sound::{self, Pace};
use crate::upload::{Load, Plane, Put, Uploads};

/// Without frames for this long, a live source has lost its signal.
const SILENCE: Duration = Duration::from_secs(2);
/// And after this long it is started again.
const RESTART: Duration = Duration::from_secs(6);
/// Longest wait between attempts.
const PATIENCE: Duration = Duration::from_secs(5);
/// Jitter buffer of network streams.
const NETWORK_MS: u32 = 200;
/// Longest side of an image: what every GPU takes.
const IMAGE_MAX: u32 = 4096;

/// A picture ready for the GPU: the engine only has to order its copy.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// NV12, or BGRA.
    pub nv12: bool,
    pub aspect: f64,
    /// How its values become colours.
    pub colour: [f32; 8],
    pub pixels: Pixels,
}

pub enum Pixels {
    Ready(Load),
    /// Where memory cannot be shared with the GPU: each plane, and its bytes per row.
    Plain(Vec<(Vec<u8>, u32)>),
}

/// Copies pictures to where the GPU reads them, in the input's own thread.
struct Loader {
    gpu: Arc<Gpu>,
    uploads: Uploads,
}

impl Loader {
    /// None: the GPU is behind, and this picture is skipped.
    fn load(&mut self, planes: &[Plane]) -> Option<Pixels> {
        match self.uploads.put(&self.gpu, planes) {
            Put::Done(l) => Some(Pixels::Ready(l)),
            Put::Full => None,
            Put::Never => Some(Pixels::Plain(planes.iter().map(|p| (p.data.to_vec(), p.stride as u32)).collect())),
        }
    }

    /// BGRA, tightly packed.
    fn still(&mut self, width: u32, height: u32, data: &[u8]) -> Option<Frame> {
        let line = width as usize * 4;
        let pixels = self.load(&[Plane { data, stride: line, line, rows: height as usize }])?;
        Some(Frame { width, height, nv12: false, aspect: width as f64 / height as f64, colour: [0.0; 8], pixels })
    }

    /// NV12 or BGRx.
    fn video(&mut self, sample: &gst::Sample) -> anyhow::Result<Option<Frame>> {
        let info = gst_video::VideoInfo::from_caps(sample.caps().context("sin formato")?)?;
        let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(sample.buffer().context("sin datos")?, &info)?;
        let nv12 = info.format() == gst_video::VideoFormat::Nv12;
        let (width, height) = (info.width(), info.height());
        let sizes = if nv12 { vec![(width, height), (width.div_ceil(2) * 2, height.div_ceil(2))] } else { vec![(width * 4, height)] };
        let mut planes = Vec::with_capacity(2);
        for (n, (line, rows)) in sizes.into_iter().enumerate() {
            planes.push(Plane { data: frame.plane_data(n as u32)?, stride: frame.plane_stride()[n] as usize, line: line as usize, rows: rows as usize });
        }
        let par = info.par();
        let par = if par.numer() > 0 && par.denom() > 0 { par.numer() as f64 / par.denom() as f64 } else { 1.0 };
        let Some(pixels) = self.load(&planes) else { return Ok(None) };
        Ok(Some(Frame { width, height, nv12, aspect: width as f64 * par / height as f64, colour: if nv12 { colour(&info) } else { [0.0; 8] }, pixels }))
    }
}

struct Status {
    signal: Signal,
    info: String,
    last: Instant,
}

struct Shared {
    frame: Mutex<Option<Frame>>,
    status: Mutex<Status>,
    stop: AtomicBool,
    /// Some frame has come since the last attempt.
    seen: AtomicBool,
    /// Of a PDF: the page asked for, and how many it has (0: it is not known yet).
    page: AtomicUsize,
    pages: AtomicUsize,
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Shared {
    fn set(&self, signal: Signal, info: impl Into<String>) {
        let mut s = lock(&self.status);
        s.signal = signal;
        s.info = info.into();
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Waits without keeping a closing input alive. False: it is closing.
    fn sleep(&self, time: Duration) -> bool {
        let until = Instant::now() + time;
        while Instant::now() < until && !self.stopped() {
            std::thread::sleep(Duration::from_millis(50));
        }
        !self.stopped()
    }
}

pub struct Input {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Input {
    /// `before`: what the input had until now; it is let go first, since a capture card
    /// can only be opened once.
    pub fn start(gpu: &Arc<Gpu>, kind: Kind, format: Format, sound: Arc<Feed>, mut before: Option<Input>) -> Input {
        let shared = Arc::new(Shared {
            frame: Mutex::new(None),
            status: Mutex::new(Status { signal: if kind == Kind::None { Signal::Empty } else { Signal::Connecting }, info: String::new(), last: Instant::now() }),
            stop: AtomicBool::new(false),
            seen: AtomicBool::new(false),
            page: AtomicUsize::new(if let Kind::Pdf { page, .. } = &kind { *page } else { 0 }),
            pages: AtomicUsize::new(0),
        });
        if let Some(b) = &before {
            b.shared.stop.store(true, Ordering::Relaxed);
        }
        let mine = shared.clone();
        let gpu = gpu.clone();
        let thread = std::thread::spawn(move || {
            if let Some(t) = before.as_mut().and_then(|b| b.thread.take()) {
                let _ = t.join();
            }
            sound.reset();
            run(&gpu, &kind, format, &sound, &mine);
        });
        Input { shared, thread: Some(thread) }
    }

    /// One with nothing.
    pub fn idle() -> Input {
        Input {
            shared: Arc::new(Shared {
                frame: Mutex::new(None),
                status: Mutex::new(Status { signal: Signal::Empty, info: String::new(), last: Instant::now() }),
                stop: AtomicBool::new(false),
                seen: AtomicBool::new(false),
                page: AtomicUsize::new(0),
                pages: AtomicUsize::new(0),
            }),
            thread: None,
        }
    }

    pub fn take_frame(&self) -> Option<Frame> {
        lock(&self.shared.frame).take()
    }

    /// How many a PDF has; 0: it is not one, or it is not open yet.
    pub fn pages(&self) -> usize {
        self.shared.pages.load(Ordering::Relaxed)
    }

    /// To that page of its PDF, from 1.
    pub fn turn(&self, page: usize) {
        self.shared.page.store(page, Ordering::Relaxed);
        if let Some(t) = &self.thread {
            t.thread().unpark();
        }
    }

    pub fn status(&self) -> (Signal, String) {
        let s = lock(&self.shared.status);
        (s.signal, s.info.clone())
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

fn run(gpu: &Arc<Gpu>, kind: &Kind, format: Format, sound: &Arc<Feed>, shared: &Arc<Shared>) {
    let mut wait = Duration::from_secs(1);
    let loader = || Loader { gpu: gpu.clone(), uploads: Uploads::default() };
    // How to ask for a camera's tracks (see `whole_paths`).
    let mut whole = false;
    while !shared.stopped() {
        let begun = Instant::now();
        let end = match kind {
            Kind::None => return,
            Kind::Color { rgb: [r, g, b] } => {
                *lock(&shared.frame) = loader().still(1, 1, &[*b, *g, *r, 255]);
                shared.set(Signal::Ok, "color");
                return;
            }
            Kind::Image { path } => match load_image(path) {
                Ok((width, height, data, info)) => {
                    *lock(&shared.frame) = loader().still(width, height, &data);
                    shared.set(Signal::Ok, info);
                    return;
                }
                Err(e) => e,
            },
            Kind::Pdf { path, .. } => match read(&loader, path, format, shared) {
                Ok(()) => return,
                Err(e) => e,
            },
            _ => match play(loader(), kind, format, whole, sound, shared) {
                Ok(()) => return,
                Err(e) => {
                    let camera = matches!(kind, Kind::Stream { uri } if uri.starts_with("rtsp"));
                    if camera && !shared.seen.swap(false, Ordering::Relaxed) {
                        whole = !whole;
                        // At once the first time: it is how many cameras work.
                        if whole && wait == Duration::from_secs(1) {
                            continue;
                        }
                    }
                    e
                }
            },
        };
        // Not the address of a stream: it may have a password.
        let what = match kind {
            Kind::Capture { device } => device,
            Kind::Video { path } | Kind::Image { path } | Kind::Pdf { path, .. } => path,
            Kind::Ndi { source } => source,
            _ => "señal de red o patrón",
        };
        warn!("{what}: {end:#}");
        shared.set(Signal::Lost, format!("{end:#}"));
        // It had been working: a new failure, not one more of the same.
        if begun.elapsed() > Duration::from_secs(20) {
            wait = Duration::from_secs(1);
        }
        if !shared.sleep(wait) {
            return;
        }
        wait = (wait * 2).min(PATIENCE);
    }
}

/// Shows the pages of a PDF as they are asked for, until it fails or the input closes (Ok).
/// The ones beside it are drawn beforehand: on air, turning the page is immediate.
fn read(loader: &dyn Fn() -> Loader, path: &str, format: Format, shared: &Shared) -> anyhow::Result<()> {
    let closing = || shared.stopped();
    let Some(mut pdf) = Pdf::open(path, &closing)? else { return Ok(()) };
    let room = (format.width, format.height);
    let mut ready: Vec<(usize, Page)> = Vec::new();
    let mut shown = 0;
    // One beside that cannot be drawn: it is said when it is asked for.
    let mut bad = 0;
    while !shared.stopped() {
        let page = shared.page.load(Ordering::Relaxed).clamp(1, pdf.pages);
        let pages = pdf.pages;
        let moved = || shared.stopped() || shared.page.load(Ordering::Relaxed).clamp(1, pages) != page;
        if page == shown {
            let next = [page + 1, page - 1].into_iter().find(|n| (1..=pdf.pages).contains(n) && *n != bad && !ready.iter().any(|r| r.0 == *n));
            match next.map(|n| (n, pdf.draw(n, room, &moved))) {
                None => std::thread::park_timeout(Duration::from_millis(100)),
                Some((n, Ok(Some(p)))) => ready.push((n, p)),
                Some((_, Ok(None))) => {}
                Some((n, Err(_))) => bad = n,
            }
            continue;
        }
        // Not while a page is being seen: only when it is turned.
        if pdf.stale() {
            let Some(new) = Pdf::open(path, &closing)? else { return Ok(()) };
            pdf = new;
            ready.clear();
            bad = 0;
            continue;
        }
        if !ready.iter().any(|r| r.0 == page) {
            let Some(p) = pdf.draw(page, room, &moved)? else { continue };
            ready.push((page, p));
        }
        ready.retain(|r| r.0.abs_diff(page) <= 1);
        let Some((_, p)) = ready.iter().find(|r| r.0 == page) else { continue };
        *lock(&shared.frame) = loader().still(p.width, p.height, &p.data);
        shared.pages.store(pdf.pages, Ordering::Relaxed);
        shared.set(Signal::Ok, format!("{}×{}, {} {}", p.width, p.height, pdf.pages, if pdf.pages == 1 { tr("página", "page") } else { tr("páginas", "pages") }));
        (shown, bad) = (page, 0);
    }
    Ok(())
}

fn load_image(path: &str) -> anyhow::Result<(u32, u32, Vec<u8>, String)> {
    let mut picture = image::ImageReader::open(path)?.with_guessed_format()?.decode()?;
    let info = format!("{}×{}", picture.width(), picture.height());
    if picture.width().max(picture.height()) > IMAGE_MAX {
        picture = picture.resize(IMAGE_MAX, IMAGE_MAX, image::imageops::FilterType::Triangle);
    }
    let mut data = picture.to_rgba8();
    let (width, height) = data.dimensions();
    for p in data.pixels_mut() {
        // Transparent parts are seen over black, like everything else for now.
        let a = p.0[3] as u16;
        let [r, g, b] = [0, 1, 2].map(|i| (p.0[i] as u16 * a / 255) as u8);
        p.0 = [b, g, r, 255];
    }
    Ok((width, height, data.into_raw(), info))
}

fn make(name: &str) -> anyhow::Result<gst::Element> {
    gst::ElementFactory::make(name).build().with_context(|| t!("falta el elemento «{name}» de GStreamer", "the GStreamer element “{name}” is missing"))
}

/// What to ask of a capture card, best first: the mixer's own size, uncompressed if it
/// can. A card that only gives what it is receiving matches none and is left to choose.
fn capture_choices(format: Format) -> Vec<gst::Caps> {
    let fps = |from: i32| gst::FractionRange::new(gst::Fraction::new(from, 1), gst::Fraction::new(121, 1));
    // Without the half-rate modes if there is anything better.
    let good = if format.rate() > 31.0 { 49 } else { 23 };
    let mut choices = Vec::new();
    for from in [good, 23] {
        for (w, h) in [(format.width as i32, format.height as i32), (1920, 1080), (1280, 720)] {
            for name in ["video/x-raw", "image/jpeg"] {
                choices.push(gst::Caps::builder(name).field("width", w).field("height", h).field("framerate", fps(from)).build());
            }
        }
    }
    choices
}

fn choose_capture(available: &gst::Caps, format: Format) -> Option<gst::Caps> {
    capture_choices(format).into_iter().find(|c| available.can_intersect(c))
}

/// Builds the pipeline up to the sink; true if its frames come at their own pace (live).
fn build(kind: &Kind, format: Format, whole: bool, pipeline: &gst::Pipeline, sink: &gst::Element, sound: &Arc<Feed>) -> anyhow::Result<bool> {
    match kind {
        Kind::Pattern { pattern } => {
            let src = make("videotestsrc")?;
            src.set_property_from_str("pattern", match pattern { Pattern::Bars => "smpte100", Pattern::Ball => "ball" });
            src.set_property("is-live", true);
            let filter = make("capsfilter")?;
            filter.set_property(
                "caps",
                gst::Caps::builder("video/x-raw")
                    .field("format", "NV12")
                    .field("width", format.width as i32)
                    .field("height", format.height as i32)
                    .field("framerate", gst::Fraction::new(format.fps.0 as i32, format.fps.1 as i32))
                    .build(),
            );
            pipeline.add_many([&src, &filter, sink])?;
            gst::Element::link_many([&src, &filter, sink])?;
            Ok(true)
        }
        Kind::Capture { device } if decklink::is_card(device) => {
            // Ten bits, or RGB, are more than the deinterlacer takes.
            let before = make("videoconvert")?;
            let deinterlace = make("deinterlace")?;
            let convert = make("videoconvert")?;
            for c in [&before, &convert] {
                c.set_property("n-threads", 4u32);
            }
            pipeline.add_many([&before, &deinterlace, &convert, sink])?;
            gst::Element::link_many([&before, &deinterlace, &convert, sink])?;
            decklink::source(device, format, pipeline, &before, sound)?;
            Ok(true)
        }
        Kind::Capture { device } => {
            let src = make("v4l2src")?;
            src.set_property("device", device);
            pipeline.add(&src)?;
            // Opened already, so that it says what it can give.
            src.set_state(gst::State::Ready).with_context(|| t!("no se puede abrir {device}", "cannot open {device}"))?;
            let available = src.static_pad("src").context("v4l2src sin salida")?.query_caps(None);
            let caps = choose_capture(&available, format);
            let filter = make("capsfilter")?;
            if let Some(caps) = &caps {
                info!("{device}: se pide {caps}");
                filter.set_property("caps", caps);
            }
            let decode = make("decodebin")?;
            let convert = make("videoconvert")?;
            // Does nothing with progressive pictures.
            let deinterlace = make("deinterlace")?;
            pipeline.add_many([&filter, &decode, &convert, &deinterlace, sink])?;
            gst::Element::link_many([&src, &filter, &decode])?;
            gst::Element::link_many([&deinterlace, &convert, sink])?;
            link(&decode, &deinterlace, None);
            Ok(true)
        }
        Kind::Video { path } => {
            let uri = gst::glib::filename_to_uri(path, None).context(tr("ruta no válida (tiene que ser completa)", "invalid path (it has to be a full one)"))?;
            decode_uri(&uri, false, pipeline, sink, sound)?;
            Ok(false)
        }
        Kind::Stream { uri } => {
            decode_uri(uri, whole, pipeline, sink, sound)?;
            Ok(true)
        }
        Kind::Ndi { source } => {
            let src = make("ndisrc")?;
            src.set_property("ndi-name", source);
            // Its own library knows best what its colours mean at each size.
            src.set_property_from_str("color-format", "bgrx-bgra");
            let demux = make("ndisrcdemux")?;
            let convert = make("videoconvert")?;
            let deinterlace = make("deinterlace")?;
            pipeline.add_many([&src, &demux, &deinterlace, &convert, sink])?;
            src.link(&demux)?;
            // Where it looks for its library.
            src.set_state(gst::State::Ready).context(tr("este equipo no tiene la librería de NDI", "this computer does not have the NDI library"))?;
            gst::Element::link_many([&deinterlace, &convert, sink])?;
            link(&demux, &deinterlace, Some((sound.clone(), Pace::Arrival)));
            Ok(true)
        }
        Kind::None | Kind::Color { .. } | Kind::Image { .. } | Kind::Pdf { .. } => anyhow::bail!("no es vídeo"),
    }
}

fn decode_uri(uri: &str, whole: bool, pipeline: &gst::Pipeline, sink: &gst::Element, sound: &Arc<Feed>) -> anyhow::Result<()> {
    let src = make("uridecodebin")?;
    src.set_property("uri", uri);
    let address = uri.to_string();
    src.connect("source-setup", false, move |args| {
        let source = args[1].get::<gst::Element>().ok()?;
        if source.factory().is_some_and(|f| f.name() == "rtspsrc") {
            source.set_property("latency", NETWORK_MS);
            // Over UDP, which is what it would try first, a lost packet breaks the picture
            // until the next whole one: seconds, with these cameras.
            source.set_property_from_str("protocols", "tcp");
            if whole {
                whole_paths(&source, &address);
            }
        }
        None
    });
    let convert = make("videoconvert")?;
    let deinterlace = make("deinterlace")?;
    pipeline.add_many([&src, &deinterlace, &convert, sink])?;
    gst::Element::link_many([&deinterlace, &convert, sink])?;
    link(&src, &deinterlace, Some((sound.clone(), if uri.starts_with("file:") { Pace::File } else { Pace::Stream })));
    Ok(())
}

/// Some cameras (those with «happytime rtsp server», sold under many names) give their
/// tracks as `realvideo` and close the connection if asked for `rtsp://camera/realvideo`,
/// which is what the standard says: they want it after the whole address, as VLC and
/// ffmpeg do.
fn whole_paths(rtspsrc: &gst::Element, address: &str) {
    let base = track_base(address);
    rtspsrc.connect("on-sdp", false, move |args| {
        // SAFETY: rtspsrc lends its own message during the call, on purpose, to be changed;
        // `get` would give a copy.
        let sdp = unsafe {
            let p = gst::glib::gobject_ffi::g_value_get_boxed(args[1].to_glib_none().0) as *mut gst_sdp::ffi::GstSDPMessage;
            if p.is_null() {
                return None;
            }
            &mut *(p as *mut gst_sdp::SDPMessageRef)
        };
        for media in sdp.medias_mut() {
            let track = media.attribute_val("control").filter(|c| *c != "*" && !c.contains("://")).map(|c| format!("{base}/{c}"));
            let place = media.attributes().position(|a| a.key() == "control");
            if let (Some(track), Some(place)) = (track, place) {
                let _ = media.remove_attribute(place as u32);
                media.add_attribute("control", Some(&track));
            }
        }
        None
    });
}

/// The address without user, password and final bar.
fn track_base(address: &str) -> String {
    let (scheme, rest) = address.split_once("://").unwrap_or(("rtsp", address));
    let host_end = rest.find('/').unwrap_or(rest.len());
    let from = rest[..host_end].rfind('@').map_or(0, |i| i + 1);
    format!("{scheme}://{}", rest[from..].trim_end_matches('/'))
}

/// Joins the first video a decoder finds to `next`, and the first sound to its feed (which
/// says too when it is given). The rest goes to sinks that
/// throw it away: left loose, it would stop the pipeline.
fn link(decoder: &gst::Element, next: &gst::Element, sound: Option<(Arc<Feed>, Pace)>) {
    let sound = Mutex::new(sound);
    let next = next.downgrade();
    decoder.connect_pad_added(move |decoder, pad| {
        let Some(next) = next.upgrade() else { return };
        let caps = pad.current_caps().unwrap_or_else(|| pad.query_caps(None));
        let is = |what: &str| caps.structure(0).is_some_and(|s| s.name().starts_with(what));
        let video = is("video/");
        let Some(entry) = next.static_pad("sink") else { return };
        if video && !entry.is_linked() {
            if let Err(e) = pad.link(&entry) {
                warn!("no se puede unir el vídeo: {e}");
            }
            return;
        }
        let Some(pipeline) = decoder.parent().and_then(|p| p.downcast::<gst::Bin>().ok()) else { return };
        if is("audio/") && let Some((feed, pace)) = lock(&sound).take() {
            match sound::receiver(&pipeline, &feed, pace) {
                Ok(first) => {
                    if let Some(Err(e)) = first.static_pad("sink").map(|entry| pad.link(&entry)) {
                        warn!("no se puede unir el sonido: {e}");
                    }
                    return;
                }
                Err(e) => warn!("sin sonido: {e:#}"),
            }
        }
        let Ok(waste) = gst::ElementFactory::make("fakesink").property("sync", false).property("async", false).build() else { return };
        if pipeline.add(&waste).is_ok() && waste.sync_state_with_parent().is_ok() && let Some(entry) = waste.static_pad("sink") {
            let _ = pad.link(&entry);
        }
    });
}

/// Stops the pipeline however the function that made it ends.
pub struct Running(pub gst::Pipeline);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}

fn describe(info: &gst_video::VideoInfo) -> String {
    let fps = info.fps();
    let rate = if fps.numer() > 0 { format!(" {:.4} fps", fps.numer() as f64 / fps.denom() as f64) } else { String::new() };
    let rate = rate.replace(".0000", "");
    format!("{}×{}{rate}", info.width(), info.height())
}

/// Plays until it fails (error) or the input closes (Ok).
fn play(mut loader: Loader, kind: &Kind, format: Format, whole: bool, sound: &Arc<Feed>, shared: &Arc<Shared>) -> anyhow::Result<()> {
    let pipeline = Running(gst::Pipeline::new());
    let mut caps = gst_video::VideoCapsBuilder::new().format(gst_video::VideoFormat::Nv12).build();
    caps.merge(gst_video::VideoCapsBuilder::new().format(gst_video::VideoFormat::Bgrx).build());
    let theirs = shared.clone();
    let mut known: Option<gst::Caps> = None;
    let sink = gst_app::AppSink::builder()
        .caps(&caps)
        .max_buffers(1)
        .drop(true)
        // Those of a capture card or NDI are shown as they come; files and streams have a pace.
        .sync(!matches!(kind, Kind::Capture { .. } | Kind::Ndi { .. }))
        .callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let caps = sample.caps_owned();
                    let changed = caps != known;
                    {
                        let mut s = lock(&theirs.status);
                        s.last = Instant::now();
                        if changed || s.signal != Signal::Ok {
                            s.signal = Signal::Ok;
                            s.info = caps.as_ref().and_then(|c| gst_video::VideoInfo::from_caps(c).ok()).map(|i| describe(&i)).unwrap_or_default();
                        }
                    }
                    known = caps;
                    theirs.seen.store(true, Ordering::Relaxed);
                    match loader.video(&sample) {
                        Ok(Some(f)) => {
                            // The one it takes the place of is dropped out of the lock.
                            let _before = lock(&theirs.frame).replace(f);
                        }
                        Ok(None) => {}
                        Err(e) => warn!("imagen que no se puede leer: {e:#}"),
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        )
        .build();
    let live = build(kind, format, whole, &pipeline.0, sink.upcast_ref(), sound)?;
    lock(&shared.status).last = Instant::now();
    if !live {
        // Not until picture and sound are ready: otherwise one starts ahead of the other.
        pipeline.0.set_state(gst::State::Paused).context(tr("no arranca", "it does not start"))?;
        while !shared.stopped() && lock(&shared.status).last.elapsed() < RESTART && pipeline.0.state(gst::ClockTime::from_mseconds(100)).0 == Ok(gst::StateChangeSuccess::Async) {}
    }
    // If something has failed, the bus says it better.
    let started = pipeline.0.set_state(gst::State::Playing);
    let bus = pipeline.0.bus().context("sin bus")?;
    if started.is_err() && !bus.have_pending() {
        anyhow::bail!(tr("no arranca", "it does not start"));
    }
    // It keeps saying that there is no signal, and finds it by itself when it comes.
    let waits = matches!(kind, Kind::Capture { device } if decklink::is_card(device));
    while !shared.stopped() {
        if let Some(m) = bus.timed_pop_filtered(gst::ClockTime::from_mseconds(100), &[gst::MessageType::Error, gst::MessageType::Eos]) {
            match m.view() {
                gst::MessageView::Error(e) => anyhow::bail!("{}", e.error()),
                _ if matches!(kind, Kind::Video { .. }) => {
                    // The last frame stays while it goes back to the beginning.
                    pipeline.0.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, gst::ClockTime::ZERO).context(tr("el vídeo no se puede repetir", "the video cannot be looped"))?;
                    lock(&shared.status).last = Instant::now();
                }
                _ => anyhow::bail!(tr("la señal ha terminado", "the signal has ended")),
            }
        }
        let quiet = lock(&shared.status).last.elapsed();
        if quiet > SILENCE && live {
            let mut s = lock(&shared.status);
            if s.signal == Signal::Ok || (waits && s.signal == Signal::Connecting) {
                s.signal = Signal::Lost;
                s.info = tr("sin señal", "no signal").into();
            }
        }
        // Opening a network stream takes its time.
        anyhow::ensure!(waits || quiet < RESTART * if matches!(kind, Kind::Stream { .. } | Kind::Ndi { .. }) { 3 } else { 1 }, tr("sin imagen", "no picture"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_tracks() {
        assert_eq!(track_base("rtsp://admin:@10.0.0.2:554/ch0_0.264"), "rtsp://10.0.0.2:554/ch0_0.264");
        assert_eq!(track_base("rtsp://u:p@cam/a@b/"), "rtsp://cam/a@b");
        assert_eq!(track_base("rtsp://cam"), "rtsp://cam");
    }

    #[test]
    fn capture_modes() {
        gst::init().unwrap();
        let caps = |s: &str| s.parse::<gst::Caps>().unwrap();
        let ask = |s: &str| choose_capture(&caps(s), Format::default()).map(|c| c.to_string());
        // A USB 2 card: 1080p only fast enough compressed.
        let usb = ask("video/x-raw,format=YUY2,width=1920,height=1080,framerate=5/1; image/jpeg,width=1920,height=1080,framerate={60/1,30/1}").unwrap();
        assert!(usb.starts_with("image/jpeg"), "{usb}");
        // 1080p50 uncompressed before anything else.
        let good = ask("image/jpeg,width=1920,height=1080,framerate=50/1; video/x-raw,format=YUY2,width=1920,height=1080,framerate=50/1").unwrap();
        assert!(good.starts_with("video/x-raw"), "{good}");
        // One that only gives the signal it receives.
        assert_eq!(ask("video/x-raw,format=UYVY,width=1024,height=768,framerate=60/1"), None);
    }
}
