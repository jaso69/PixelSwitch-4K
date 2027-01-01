//! A recording or a broadcast: the program and its sound, compressed, to a file or to a
//! server. Each one in its own thread and with its own encoder: if the network is slow or
//! the disk fails, neither the mix nor the other one notices.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, LazyLock, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Format, TakeState};
use tracing::{info, warn};

use crate::film::Reel;
use crate::input::{Running, lock};
use crate::sound::{self, Tap};

/// With less than this on the disk, the recording ends well instead of badly.
const ROOM_MB: u64 = 500;
/// Room for the index. It is reckoned generously: it lasts about twice as long.
const RESERVED_S: u64 = 6 * 3600;
/// Memory for frames waiting to be compressed.
const WAITING_BYTES: usize = 300 << 20;
/// Best first: the ones of the graphics card leave the processor free.
const ENCODERS: [&str; 6] = ["nvh264enc", "vah264enc", "vah264lpenc", "qsvh264enc", "x264enc", "openh264enc"];

#[derive(Clone)]
pub enum Where {
    /// A folder, and Mb/s (0: what suits the format).
    File(PathBuf, u32),
    /// An address, what of it must not be seen, and kb/s.
    Net(String, String, u32),
}

pub struct Take {
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<TakeState>>,
    thread: Option<JoinHandle<()>>,
}

impl Take {
    pub fn start(to: Where, format: Format, reel: Reel, tap: Tap) -> Take {
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(TakeState { on: true, ..Default::default() }));
        let (s, st) = (stop.clone(), state.clone());
        let thread = std::thread::spawn(move || {
            let mut wait = 1;
            while !s.load(Ordering::Relaxed) {
                let begun = Instant::now();
                // Whatever goes wrong is told: a recording must not stop in silence.
                let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| shoot(&to, format, &reel, &tap, &s, &st)));
                let end = end.unwrap_or_else(|_| Err(anyhow::anyhow!(tr("fallo interno (está en el registro)", "internal failure (it is in the log)"))));
                let mut state = lock(&st);
                state.live = false;
                let Err(e) = end else { break };
                let mut text = format!("{e:#}");
                if let Where::Net(_, secret, _) = &to && !secret.is_empty() {
                    text = text.replace(secret.as_str(), "•••");
                }
                warn!("{}: {text}", if matches!(to, Where::File(..)) { "grabación" } else { "emisión" });
                state.trouble = Some(text);
                if e.is::<Full>() {
                    break;
                }
                drop(state);
                if begun.elapsed() > Duration::from_secs(30) {
                    wait = 1;
                }
                for _ in 0..wait * 10 {
                    if !s.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                wait = (wait * 2).min(10);
            }
            let mut state = lock(&st);
            (state.on, state.live, state.finishing) = (false, false, false);
        });
        Take { stop, state, thread: Some(thread) }
    }

    /// Asks for the end; the file still has to be closed.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        lock(&self.state).finishing = true;
    }

    pub fn state(&self) -> TakeState {
        lock(&self.state).clone()
    }

    pub fn over(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Ends it, and waits for it.
    pub fn finish(mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Take {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug)]
struct Full;

impl std::fmt::Display for Full {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(tr("el disco está lleno: la grabación se ha cerrado", "the disk is full: the recording has been closed"))
    }
}

impl std::error::Error for Full {}

/// Free megabytes where `dir` is or will be.
pub fn room(dir: &Path) -> Option<u64> {
    let there = dir.ancestors().find(|d| d.exists())?;
    let s = rustix::fs::statvfs(there).ok()?;
    Some(s.f_bavail * s.f_frsize / 1_000_000)
}

/// Whether something can be recorded in `dir`, which may not be there yet: better known
/// when choosing it than in the middle of the event.
pub fn writable(dir: &Path) -> Result<(), String> {
    let there = dir.ancestors().find(|d| d.exists()).unwrap_or(dir);
    if !there.is_dir() {
        return Err(t!("{} no es una carpeta", "{} is not a folder", there.display()));
    }
    rustix::fs::access(there, rustix::fs::Access::WRITE_OK | rustix::fs::Access::EXEC_OK).map_err(|_| t!("no se puede escribir en {}: elige otra carpeta", "cannot write to {}: choose another folder", there.display()))
}

/// Where recordings go if nothing else is said.
pub fn default_dir() -> PathBuf {
    let videos = gst::glib::user_special_dir(gst::glib::UserDirectory::Videos);
    videos.or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_else(|| "/tmp".into()).join("PixelSwitch")
}

/// Good quality for the format, in kb/s.
fn enough(format: Format) -> u32 {
    (format.width as f64 * format.height as f64 * format.rate() * 0.00020).clamp(4_000.0, 120_000.0) as u32
}

fn video_caps(format: Format) -> anyhow::Result<gst::Caps> {
    Ok(gst_video::VideoInfo::builder(gst_video::VideoFormat::Nv12, format.width, format.height)
        .fps(gst::Fraction::new(format.fps.0 as i32, format.fps.1 as i32))
        .colorimetry(&"bt709".parse()?)
        .build()?
        .to_caps()?)
}

/// False: it has no such property, or not that value (it depends on the card).
fn set(e: &gst::Element, property: &str, value: &str) -> bool {
    let Some(p) = e.find_property(property) else { return false };
    let Ok(v) = gst::glib::Value::deserialize(value, p.value_type()) else { return false };
    e.set_property_from_value(property, &v);
    true
}

/// `name` ready for a steady `kbps` and a whole picture every 2 seconds.
fn encoder(name: &str, format: Format, kbps: u32) -> anyhow::Result<gst::Element> {
    let e = gst::ElementFactory::make(name).build()?;
    let steady = match name {
        "nvh264enc" => set(&e, "rc-mode", "cbr"),
        // It is what it does if nothing is said.
        "x264enc" => set(&e, "speed-preset", "veryfast"),
        "openh264enc" => set(&e, "rate-control", "bitrate"),
        _ => set(&e, "rate-control", "cbr") || set(&e, "rate-control", "vbr"),
    };
    let bitrate = if name == "openh264enc" { kbps * 1000 } else { kbps };
    anyhow::ensure!(steady && set(&e, "bitrate", &bitrate.to_string()), "no sabe mantener un caudal");
    let every = ((format.rate() * 2.0).round() as u32).to_string();
    for p in ["gop-size", "key-int-max"] {
        set(&e, p, &every);
    }
    for p in ["bframes", "b-frames"] {
        set(&e, p, "0");
    }
    set(&e, "vbv-buf-capacity", "1000");
    Ok(e)
}

/// An encoder and a profile.
type Choice = (&'static str, &'static str);

fn profile(name: &str) -> gst::Caps {
    gst::Caps::builder("video/x-h264").field("profile", name).build()
}

/// The first encoder that really works at that size: being installed is not enough. And
/// with its best profile, because left to themselves some choose the poorest.
fn choose(format: Format) -> anyhow::Result<Choice> {
    static KNOWN: LazyLock<Mutex<HashMap<(u32, u32), Choice>>> = LazyLock::new(Mutex::default);
    let mut known = lock(&KNOWN);
    if let Some(k) = known.get(&(format.width, format.height)) {
        return Ok(*k);
    }
    let works = |name: &str, level: &str| -> anyhow::Result<()> {
        let pipeline = Running(gst::Pipeline::new());
        let src = gst::ElementFactory::make("videotestsrc").property("num-buffers", 5i32).build()?;
        let filter = gst::ElementFactory::make("capsfilter").property("caps", video_caps(format)?).build()?;
        let encoder = encoder(name, format, enough(format))?;
        let asked = gst::ElementFactory::make("capsfilter").property("caps", profile(level)).build()?;
        let sink = gst::ElementFactory::make("fakesink").property("sync", false).build()?;
        let convert = gst::ElementFactory::make("videoconvert").build()?;
        let all = [&src, &filter, &convert, &encoder, &asked, &sink];
        pipeline.0.add_many(all)?;
        gst::Element::link_many(all)?;
        pipeline.0.set_state(gst::State::Playing)?;
        let bus = pipeline.0.bus().context("sin bus")?;
        match bus.timed_pop_filtered(gst::ClockTime::from_seconds(8), &[gst::MessageType::Error, gst::MessageType::Eos]).as_ref().map(|m| m.view()) {
            Some(gst::MessageView::Eos(_)) => Ok(()),
            Some(gst::MessageView::Error(e)) => anyhow::bail!("{}", e.error()),
            _ => anyhow::bail!("no contesta"),
        }
    };
    for name in ENCODERS {
        if gst::ElementFactory::find(name).is_none() {
            continue;
        }
        for level in ["high", "main", "constrained-baseline", "baseline"] {
            match works(name, level) {
                Ok(()) => {
                    info!("codificador de vídeo: {name}, {level}");
                    known.insert((format.width, format.height), (name, level));
                    return Ok((name, level));
                }
                Err(e) => warn!("{name} ({level}) no sirve: {e:#}"),
            }
        }
    }
    anyhow::bail!(tr("no hay ningún codificador H.264 que funcione (instala gstreamer1.0-plugins-ugly, o en Fedora los códecs de RPM Fusion)", "there is no working H.264 encoder (install gstreamer1.0-plugins-ugly, or the RPM Fusion codecs on Fedora)"))
}

fn make(name: &str) -> anyhow::Result<gst::Element> {
    gst::ElementFactory::make(name).build().with_context(|| t!("falta el elemento «{name}» de GStreamer", "the GStreamer element “{name}” is missing"))
}

fn file_name(dir: &Path) -> anyhow::Result<PathBuf> {
    let now = gst::glib::DateTime::now_local()?.format("%Y-%m-%d %H-%M-%S")?;
    let names = std::iter::once(format!("PixelSwitch {now}.mp4")).chain((2..).map(|n| format!("PixelSwitch {now} ({n}).mp4")));
    names.map(|n| dir.join(n)).find(|p| !p.exists()).context(tr("sin nombre libre", "no free name"))
}

/// Until it is asked to stop (Ok) or something fails.
fn shoot(to: &Where, format: Format, reel: &Reel, tap: &Tap, stop: &AtomicBool, state: &Mutex<TakeState>) -> anyhow::Result<()> {
    let pipeline = Running(gst::Pipeline::new());
    let (mux, sink, kbps, file) = match to {
        Where::File(dir, mbps) => {
            std::fs::create_dir_all(dir).with_context(|| t!("no se puede crear {}", "cannot create {}", dir.display()))?;
            if room(dir).is_some_and(|r| r < ROOM_MB) {
                return Err(Full.into());
            }
            let path = file_name(dir)?;
            // The index goes at the beginning, in room kept for it, and is brought up to date
            // as it goes: what there is can be seen even if the power goes off. Not in
            // fragments: this muxer leaves them unreadable when there are silences.
            let mux = make("mp4mux")?;
            mux.set_property("reserved-max-duration", gst::ClockTime::from_seconds(RESERVED_S));
            mux.set_property("reserved-moov-update-period", gst::ClockTime::from_seconds(5));
            let sink = make("filesink")?;
            sink.set_property("location", path.to_str().context(tr("carpeta no válida", "invalid folder"))?);
            // To the file as it comes: kept in memory, it would go with the power.
            sink.set_property_from_str("buffer-mode", "unbuffered");
            (mux, sink, if *mbps == 0 { enough(format) } else { mbps * 1000 }, Some(path))
        }
        Where::Net(url, _, kbps) if url.starts_with("srt://") => {
            let mux = make("mpegtsmux")?;
            mux.set_property("alignment", 7i32);
            let sink = make("srtsink")?;
            sink.set_property("uri", url);
            (mux, sink, *kbps, None)
        }
        Where::Net(url, _, kbps) => {
            anyhow::ensure!(url.starts_with("rtmp://") || url.starts_with("rtmps://"), tr("la dirección tiene que empezar por rtmp://, rtmps:// o srt://", "the address has to start with rtmp://, rtmps:// or srt://"));
            let mux = make("flvmux")?;
            mux.set_property("streamable", true);
            let sink = make("rtmp2sink")?;
            sink.set_property("location", url);
            (mux, sink, *kbps, None)
        }
    };
    sink.set_property("sync", false);
    sink.set_property("async", false);

    let frame_bytes = format.width as usize * format.height as usize * 3 / 2;
    let waiting = ((format.rate() * 2.0) as usize).min(WAITING_BYTES / frame_bytes).max(8) as u64;
    let video = gst_app::AppSrc::builder().caps(&video_caps(format)?).format(gst::Format::Time).max_buffers(waiting * 2).build();
    let (name, level) = choose(format)?;
    let compress = encoder(name, format, kbps)?;
    // Some do not take NV12; with the rest it does nothing.
    let suit = make("videoconvert")?;
    let parse = make("h264parse")?;
    parse.set_property("config-interval", if file.is_some() { 0i32 } else { -1 });
    let asked = make("capsfilter")?;
    asked.set_property("caps", profile(level));
    let video_queue = make("queue")?;
    let audio = gst_app::AppSrc::builder().caps(&sound::caps()).format(gst::Format::Time).max_buffers(2000).build();
    let convert = make("audioconvert")?;
    let aac = ["avenc_aac", "fdkaacenc", "voaacenc"].iter().find_map(|n| gst::ElementFactory::make(n).build().ok()).context(tr("no hay codificador de sonido AAC", "there is no AAC audio encoder"))?;
    set(&aac, "bitrate", "192000");
    let aac_parse = make("aacparse")?;
    let audio_queue = make("queue")?;
    let picture = [video.upcast_ref(), &suit, &compress, &asked, &parse, &video_queue];
    let heard = [audio.upcast_ref(), &convert, &aac, &aac_parse, &audio_queue];
    pipeline.0.add_many(picture)?;
    pipeline.0.add_many(heard)?;
    pipeline.0.add_many([&mux, &sink])?;
    gst::Element::link_many(picture)?;
    gst::Element::link_many(heard)?;
    video_queue.link(&mux)?;
    audio_queue.link(&mux)?;
    mux.link(&sink)?;
    let sent = Arc::new(Mutex::new((0u64, 0u64)));
    let count = sent.clone();
    sink.static_pad("sink").context("sin entrada")?.add_probe(gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST, move |_, info| {
        let size = match &info.data {
            Some(gst::PadProbeData::Buffer(b)) => b.size(),
            Some(gst::PadProbeData::BufferList(l)) => l.iter().map(|b| b.size()).sum(),
            _ => 0,
        };
        let mut c = lock(&count);
        *c = (c.0 + 1, c.1 + size as u64);
        gst::PadProbeReturn::Ok
    });
    pipeline.0.set_state(gst::State::Playing).context(tr("no arranca", "it does not start"))?;
    let bus = pipeline.0.bus().context("sin bus")?;
    let failed = || -> anyhow::Result<()> {
        if let Some(m) = bus.pop_filtered(&[gst::MessageType::Error])
            && let gst::MessageView::Error(e) = m.view()
        {
            if let Where::File(dir, _) = to && room(dir).is_some_and(|r| r < 10) {
                return Err(Full.into());
            }
            anyhow::bail!("{}", e.error());
        }
        Ok(())
    };
    if let Some(f) = &file {
        info!("se graba en {}", f.display());
        lock(state).file = Some(f.display().to_string());
    }

    let ((frames, missed), blocks) = (reel.open(), tap.open());
    let mut begun: Option<Instant> = None;
    let mut looked = Instant::now();
    let mut synced = Instant::now();
    let mut dropped = 0;
    let stamp = |at: Instant, begun: Instant| gst::ClockTime::from_nseconds((at - begun).as_nanos() as u64);
    let end = loop {
        if stop.load(Ordering::Relaxed) {
            break Ok(());
        }
        if let Err(e) = failed() {
            break Err(e);
        }
        match frames.recv_timeout(Duration::from_millis(100)) {
            Ok((at, mut frame)) => {
                let begun = *begun.get_or_insert_with(|| {
                    missed.store(0, Ordering::Relaxed);
                    at
                });
                // Before compressing: a frame less is a jerk, half a one ruins the picture.
                if video.current_level_buffers() >= waiting {
                    dropped += 1;
                } else {
                    let f = frame.make_mut();
                    f.set_pts(stamp(at, begun));
                    f.set_duration(gst::ClockTime::from_nseconds((1e9 / format.rate()) as u64));
                    let _ = video.push_buffer(frame);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break Ok(()),
        }
        for (at, block) in blocks.try_iter() {
            let Some(begun) = begun.filter(|b| at >= *b) else { continue };
            let mut b = sound::buffer(&block);
            if let Some(b) = b.get_mut() {
                b.set_pts(stamp(at, begun));
            }
            if audio.current_level_buffers() < 1000 {
                let _ = audio.push_buffer(b);
            }
        }
        if looked.elapsed() >= Duration::from_millis(500) {
            looked = Instant::now();
            let (pieces, bytes) = *lock(&sent);
            let mut s = lock(state);
            s.seconds = begun.map_or(0, |b| b.elapsed().as_secs());
            (s.bytes, s.dropped) = (bytes, dropped + missed.load(Ordering::Relaxed));
            // Several taken means that there is someone at the other end.
            s.live = pieces > 4;
            if s.live {
                s.trouble = None;
            }
            drop(s);
            if let Where::File(dir, _) = to && room(dir).is_some_and(|r| r < ROOM_MB) {
                break Err(Full.into());
            }
        }
        if let Some(f) = &file && synced.elapsed() > Duration::from_secs(5) {
            synced = Instant::now();
            let f = f.clone();
            // To the disk itself, not just to memory; apart, because it may take long.
            std::thread::spawn(move || std::fs::File::open(f).and_then(|f| f.sync_data()));
        }
    };
    let _ = video.end_of_stream();
    let _ = audio.end_of_stream();
    let patience = gst::ClockTime::from_seconds(if file.is_some() { 15 } else { 2 });
    let closed = bus.timed_pop_filtered(patience, &[gst::MessageType::Error, gst::MessageType::Eos]);
    if let Some(f) = &file {
        info!("grabación terminada: {}", f.display());
        if end.is_ok() && !closed.is_some_and(|m| m.type_() == gst::MessageType::Eos) {
            anyhow::bail!(tr("la grabación no se ha cerrado bien, aunque se puede ver", "the recording was not closed properly, although it can be played"));
        }
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_it_can_be_recorded() {
        let tmp = std::env::temp_dir();
        assert!(writable(&tmp.join("no/existe todavía")).is_ok());
        assert!(writable(Path::new("/proc/nada")).is_err() && writable(Path::new("/etc/passwd")).is_err());
    }

    #[test]
    fn rates() {
        assert_eq!(enough(Format::default()), 20_736);
        assert_eq!(enough(Format { width: 320, height: 180, fps: (25, 1) }), 4_000);
    }
}
