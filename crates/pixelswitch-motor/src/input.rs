//! An input: a thread that keeps its source going, whatever happens to it, and leaves
//! the latest frame where the engine picks it up. The engine never waits for one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use pixelswitch_proto::{Format, Kind, Pattern, Signal};
use tracing::{info, warn};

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

pub enum Frame {
    /// NV12 or BGRx, still in GStreamer's memory: copied once, straight to the GPU.
    Video(gst::Sample),
    /// BGRA, tightly packed.
    Still { width: u32, height: u32, data: Vec<u8> },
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
    pub fn start(kind: Kind, format: Format, mut before: Option<Input>) -> Input {
        let shared = Arc::new(Shared {
            frame: Mutex::new(None),
            status: Mutex::new(Status { signal: if kind == Kind::None { Signal::Empty } else { Signal::Connecting }, info: String::new(), last: Instant::now() }),
            stop: AtomicBool::new(false),
        });
        if let Some(b) = &before {
            b.shared.stop.store(true, Ordering::Relaxed);
        }
        let mine = shared.clone();
        let thread = std::thread::spawn(move || {
            if let Some(t) = before.as_mut().and_then(|b| b.thread.take()) {
                let _ = t.join();
            }
            run(&kind, format, &mine);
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
            }),
            thread: None,
        }
    }

    pub fn take_frame(&self) -> Option<Frame> {
        lock(&self.shared.frame).take()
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

fn run(kind: &Kind, format: Format, shared: &Arc<Shared>) {
    let mut wait = Duration::from_secs(1);
    while !shared.stopped() {
        let begun = Instant::now();
        let end = match kind {
            Kind::None => return,
            Kind::Color { rgb: [r, g, b] } => {
                *lock(&shared.frame) = Some(Frame::Still { width: 1, height: 1, data: vec![*b, *g, *r, 255] });
                shared.set(Signal::Ok, "color");
                return;
            }
            Kind::Image { path } => match load_image(path) {
                Ok((frame, info)) => {
                    *lock(&shared.frame) = Some(frame);
                    shared.set(Signal::Ok, info);
                    return;
                }
                Err(e) => e,
            },
            _ => match play(kind, format, shared) {
                Ok(()) => return,
                Err(e) => e,
            },
        };
        // Not the address of a stream: it may have a password.
        let what = match kind {
            Kind::Capture { device } => device,
            Kind::Video { path } | Kind::Image { path } => path,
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

fn load_image(path: &str) -> anyhow::Result<(Frame, String)> {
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
    Ok((Frame::Still { width, height, data: data.into_raw() }, info))
}

fn make(name: &str) -> anyhow::Result<gst::Element> {
    gst::ElementFactory::make(name).build().with_context(|| format!("falta el elemento «{name}» de GStreamer"))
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
fn build(kind: &Kind, format: Format, pipeline: &gst::Pipeline, sink: &gst::Element) -> anyhow::Result<bool> {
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
        Kind::Capture { device } => {
            let src = make("v4l2src")?;
            src.set_property("device", device);
            pipeline.add(&src)?;
            // Opened already, so that it says what it can give.
            src.set_state(gst::State::Ready).with_context(|| format!("no se puede abrir {device}"))?;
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
            link_video(&decode, &deinterlace);
            Ok(true)
        }
        Kind::Video { path } => {
            let uri = gst::glib::filename_to_uri(path, None).context("ruta no válida (tiene que ser completa)")?;
            decode_uri(&uri, pipeline, sink)?;
            Ok(false)
        }
        Kind::Stream { uri } => {
            decode_uri(uri, pipeline, sink)?;
            Ok(true)
        }
        Kind::None | Kind::Color { .. } | Kind::Image { .. } => anyhow::bail!("no es vídeo"),
    }
}

fn decode_uri(uri: &str, pipeline: &gst::Pipeline, sink: &gst::Element) -> anyhow::Result<()> {
    let src = make("uridecodebin")?;
    src.set_property("uri", uri);
    src.connect("source-setup", false, |args| {
        let source = args[1].get::<gst::Element>().ok()?;
        if source.factory().is_some_and(|f| f.name() == "rtspsrc") {
            source.set_property("latency", NETWORK_MS);
        }
        None
    });
    let convert = make("videoconvert")?;
    let deinterlace = make("deinterlace")?;
    pipeline.add_many([&src, &deinterlace, &convert, sink])?;
    gst::Element::link_many([&deinterlace, &convert, sink])?;
    link_video(&src, &deinterlace);
    Ok(())
}

/// Joins the first video a decoder finds to `next`. The rest (sound, for now) goes to
/// sinks that throw it away: left loose, it would stop the pipeline.
fn link_video(decoder: &gst::Element, next: &gst::Element) {
    let next = next.downgrade();
    decoder.connect_pad_added(move |decoder, pad| {
        let Some(next) = next.upgrade() else { return };
        let video = pad.current_caps().unwrap_or_else(|| pad.query_caps(None)).structure(0).is_some_and(|s| s.name().starts_with("video/"));
        let Some(entry) = next.static_pad("sink") else { return };
        if video && !entry.is_linked() {
            if let Err(e) = pad.link(&entry) {
                warn!("no se puede unir el vídeo: {e}");
            }
            return;
        }
        let Some(pipeline) = decoder.parent().and_then(|p| p.downcast::<gst::Bin>().ok()) else { return };
        let Ok(waste) = gst::ElementFactory::make("fakesink").property("sync", false).property("async", false).build() else { return };
        if pipeline.add(&waste).is_ok() && waste.sync_state_with_parent().is_ok() && let Some(entry) = waste.static_pad("sink") {
            let _ = pad.link(&entry);
        }
    });
}

/// Stops the pipeline however the function that made it ends.
struct Running(gst::Pipeline);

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
fn play(kind: &Kind, format: Format, shared: &Arc<Shared>) -> anyhow::Result<()> {
    let pipeline = Running(gst::Pipeline::new());
    let mut caps = gst_video::VideoCapsBuilder::new().format(gst_video::VideoFormat::Nv12).build();
    caps.merge(gst_video::VideoCapsBuilder::new().format(gst_video::VideoFormat::Bgrx).build());
    let theirs = shared.clone();
    let mut known: Option<gst::Caps> = None;
    let sink = gst_app::AppSink::builder()
        .caps(&caps)
        .max_buffers(1)
        .drop(true)
        // A capture card's frames are shown as they come; files and streams have a pace.
        .sync(!matches!(kind, Kind::Capture { .. }))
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
                    *lock(&theirs.frame) = Some(Frame::Video(sample));
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        )
        .build();
    let live = build(kind, format, &pipeline.0, sink.upcast_ref())?;
    lock(&shared.status).last = Instant::now();
    pipeline.0.set_state(gst::State::Playing).context("no arranca")?;
    let bus = pipeline.0.bus().context("sin bus")?;
    while !shared.stopped() {
        if let Some(m) = bus.timed_pop_filtered(gst::ClockTime::from_mseconds(100), &[gst::MessageType::Error, gst::MessageType::Eos]) {
            match m.view() {
                gst::MessageView::Error(e) => anyhow::bail!("{}", e.error()),
                _ if matches!(kind, Kind::Video { .. }) => {
                    // The last frame stays while it goes back to the beginning.
                    pipeline.0.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, gst::ClockTime::ZERO).context("el vídeo no se puede repetir")?;
                    lock(&shared.status).last = Instant::now();
                }
                _ => anyhow::bail!("la señal ha terminado"),
            }
        }
        let quiet = lock(&shared.status).last.elapsed();
        if quiet > SILENCE && live {
            let mut s = lock(&shared.status);
            if s.signal == Signal::Ok {
                s.signal = Signal::Lost;
                s.info = "sin señal".into();
            }
        }
        // Opening a network stream takes its time.
        anyhow::ensure!(quiet < RESTART * if matches!(kind, Kind::Stream { .. }) { 3 } else { 1 }, "sin imagen");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
