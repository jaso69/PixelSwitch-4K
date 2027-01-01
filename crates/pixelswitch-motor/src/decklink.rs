//! Blackmagic's cards (DeckLink, UltraStudio), if their driver, Desktop Video, is on the
//! computer: it is proprietary and does not come with the mixer. They are one more capture
//! card and one more output, whose name is `decklink:` and the card's number.

use std::collections::VecDeque;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Bus, Format};
use tracing::{info, warn};

use crate::feed::Feed;
use crate::gpu::{Gpu, Packed, Target};
use crate::input::{Running, lock};
use crate::ring::{Far, Ring, ring};
use crate::sound::{self, Pace, Tap};

const PREFIX: &str = "decklink:";
/// Frames that wait for the card at most. It and the mixer have each their own clock: now
/// and then one is repeated or left out.
const WAITING: usize = 2;
fn busy() -> &'static str {
    tr("no se puede abrir: puede que la esté usando otra entrada, otra salida u otro programa", "cannot be opened: another input, another output or another program may be using it")
}

pub struct Card {
    id: i64,
    pub name: String,
    pub input: bool,
    pub output: bool,
    /// It finds out by itself what signal it is given.
    pub detects: bool,
    /// What it can give.
    modes: gst::Caps,
}

impl Card {
    pub fn path(&self) -> String {
        format!("{PREFIX}{}", self.id)
    }
}

pub fn is_card(path: &str) -> bool {
    path.starts_with(PREFIX)
}

/// The driver is asked only once: one plugged in later is seen when starting again.
pub fn cards() -> &'static [Card] {
    static CARDS: OnceLock<Vec<Card>> = OnceLock::new();
    CARDS.get_or_init(|| {
        let mut all: Vec<Card> = Vec::new();
        let Some(provider) = gst::DeviceProviderFactory::by_name("decklinkdeviceprovider") else { return all };
        for d in provider.devices().iter().filter(|d| d.has_classes("Video")) {
            let Some(p) = d.properties() else { continue };
            // Without one of its own, it is its place, and 0 is not said.
            let id = p.get::<i64>("persistent-id").unwrap_or(0);
            let i = all.iter().position(|c| c.id == id).unwrap_or_else(|| {
                let name = p.get::<String>("display-name").unwrap_or_else(|_| "DeckLink".into());
                all.push(Card { id, name, input: false, output: false, detects: false, modes: gst::Caps::new_empty() });
                all.len() - 1
            });
            if d.has_classes("Source") {
                all[i].input = true;
                all[i].detects = p.get::<bool>("supports-format-detection").unwrap_or(false);
            } else {
                all[i].output = true;
                all[i].modes = d.caps().unwrap_or_else(gst::Caps::new_empty);
            }
        }
        for c in &all {
            info!("DeckLink: {} ({})", c.name, c.path());
        }
        all
    })
}

fn card(path: &str) -> anyhow::Result<&'static Card> {
    cards().iter().find(|c| c.path() == path).context(tr("esa tarjeta DeckLink no está en este equipo, o le falta su controlador (Desktop Video)", "that DeckLink card is not in this computer, or its driver (Desktop Video) is missing"))
}

/// What the plugin calls the mixer's format.
fn mode(format: Format) -> Option<String> {
    let rate = match format.fps {
        (24_000, 1001) => "2398",
        (24, 1) => "24",
        (25, 1) => "25",
        (30_000, 1001) => "2997",
        (30, 1) => "30",
        (50, 1) => "50",
        (60_000, 1001) => "5994",
        (60, 1) => "60",
        _ => return None,
    };
    let size = match (format.width, format.height) {
        (1280, 720) if format.rate() > 49.0 => "720p",
        (1920, 1080) => "1080p",
        (3840, 2160) => "2160p",
        _ => return None,
    };
    Some(format!("{size}{rate}"))
}

/// The part of an input's pipeline that is the card, up to `next`.
pub fn source(path: &str, format: Format, pipeline: &gst::Pipeline, next: &gst::Element, sound: &Arc<Feed>) -> anyhow::Result<()> {
    let card = card(path)?;
    anyhow::ensure!(card.input, tr("esa tarjeta no tiene entradas", "that card has no inputs"));
    let mode = if card.detects { "auto".into() } else { mode(format).context(tr("esa tarjeta no detecta la señal, y no recibe el formato de la mesa", "that card does not detect the signal, and cannot receive the mixer's format"))? };
    let src = gst::ElementFactory::make("decklinkvideosrc")
        .property("persistent-id", card.id)
        .property_from_str("mode", &mode)
        // Without a signal it gives a picture of its own: it is better to know.
        .property("drop-no-signal-frames", true)
        .build()?;
    let heard = gst::ElementFactory::make("decklinkaudiosrc").property("persistent-id", card.id).build()?;
    pipeline.add_many([&src, &heard])?;
    src.link(next)?;
    heard.link(&sound::receiver(pipeline.upcast_ref(), sound, Pace::Arrival)?)?;
    // Opened already, to say what happens if it cannot be.
    src.set_state(gst::State::Ready).map_err(|_| anyhow::anyhow!(busy()))?;
    Ok(())
}

/// A bus on its way to a card.
pub struct Sending {
    pub path: String,
    pub bus: Bus,
    packed: Packed,
    ring: Ring,
    trouble: Arc<Mutex<Option<String>>>,
}

impl Sending {
    /// None: that is not a card of this computer.
    pub fn start(gpu: &Gpu, path: &str, bus: Bus, format: Format, tap: Tap) -> Option<Sending> {
        let card = card(path).ok().filter(|c| c.output)?;
        let packed = gpu.packed(format.width, format.height);
        let (ring, far) = ring(gpu, packed.texture.width(), format.height);
        let trouble = Arc::new(Mutex::new(None));
        let said = trouble.clone();
        std::thread::spawn(move || send(card, format, &tap, &far, &said));
        Some(Sending { path: path.into(), bus, packed, ring, trouble })
    }

    pub fn trouble(&self) -> Option<String> {
        lock(&self.trouble).clone()
    }

    pub fn copy(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, target: &Target) {
        self.packed.draw(gpu, enc, target);
        self.ring.copy(enc, &self.packed.texture);
    }

    pub fn submitted(&mut self) {
        self.ring.submitted();
    }
}

fn send(card: &Card, format: Format, tap: &Tap, far: &Far, trouble: &Mutex<Option<String>>) {
    loop {
        match transmit(card, format, tap, far, trouble) {
            Ok(()) => return,
            Err(e) => {
                let e = format!("{e:#}");
                let mut said = lock(trouble);
                if said.as_ref() != Some(&e) {
                    warn!("{}: {e}", card.name);
                }
                *said = Some(e);
            }
        }
        // What comes meanwhile is let go. Not for long: when the format changes, the card
        // is still being closed.
        let until = Instant::now() + Duration::from_millis(500);
        while Instant::now() < until {
            match far.full.recv_timeout(Duration::from_millis(100)) {
                Ok(b) => far.give_back(b),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// The frames for the card, which takes them at its own pace.
struct Line {
    waiting: VecDeque<gst::Buffer>,
    last: gst::Buffer,
}

impl Line {
    fn next(&mut self) -> gst::Buffer {
        while self.waiting.len() > WAITING {
            self.waiting.pop_front();
        }
        if let Some(b) = self.waiting.pop_front() {
            self.last = b;
        }
        self.last.clone()
    }
}

/// Ok: the output has been closed.
fn transmit(card: &Card, format: Format, tap: &Tap, far: &Far, trouble: &Mutex<Option<String>>) -> anyhow::Result<()> {
    let fps = gst::Fraction::new(format.fps.0 as i32, format.fps.1 as i32);
    let wanted = gst::Caps::builder("video/x-raw").field("width", format.width as i32).field("height", format.height as i32).field("framerate", fps).field("interlace-mode", "progressive").build();
    let mode = mode(format).filter(|_| card.modes.can_intersect(&wanted)).with_context(|| t!("no saca {}×{} a {:.2} fps, que es el formato de la mesa", "it cannot output {}×{} at {:.2} fps, which is the mixer's format", format.width, format.height, format.rate()))?;
    let info = gst_video::VideoInfo::builder(gst_video::VideoFormat::Uyvy, format.width, format.height)
        .fps(fps)
        .colorimetry(&"bt709".parse()?)
        .chroma_site(gst_video::VideoChromaSite::MPEG2)
        .build()?;
    let black = [128, 16].repeat((format.width * format.height) as usize);
    let line = Arc::new(Mutex::new(Line { waiting: VecDeque::new(), last: gst::Buffer::from_mut_slice(black) }));
    let theirs = line.clone();
    // Whole nanoseconds, as the plugin counts: otherwise it would jump a frame some day.
    let period = gst::ClockTime::from_nseconds(1_000_000_000 * format.fps.1 as u64 / format.fps.0 as u64);
    let mut made = 0u64;
    let src = gst_app::AppSrc::builder()
        .caps(&info.to_caps()?)
        .format(gst::Format::Time)
        .max_buffers(1)
        .callbacks(
            gst_app::AppSrcCallbacks::builder()
                .need_data(move |src, _| {
                    let mut b = lock(&theirs).next();
                    // The picture is shared: only what goes with it is new.
                    let own = b.make_mut();
                    own.set_pts(period * made);
                    own.set_duration(period);
                    made += 1;
                    let _ = src.push_buffer(b);
                })
                .build(),
        )
        .build();
    let sink = gst::ElementFactory::make("decklinkvideosink").property("persistent-id", card.id).property_from_str("mode", &mode).build()?;
    let feed = Arc::new(Feed::default());
    let heard = sound::steady(&feed);
    let convert = gst::ElementFactory::make("audioconvert").build()?;
    let speaker = gst::ElementFactory::make("decklinkaudiosink").property("persistent-id", card.id).build()?;
    let pipeline = Running(gst::Pipeline::new());
    pipeline.0.add_many([src.upcast_ref(), &sink, heard.upcast_ref(), &convert, &speaker])?;
    src.link(&sink)?;
    gst::Element::link_many([heard.upcast_ref(), &convert, &speaker])?;
    pipeline.0.set_state(gst::State::Playing).map_err(|_| anyhow::anyhow!(busy()))?;
    let blocks = tap.open();
    // It ends with the pipeline, which is who keeps the feed.
    let to = Arc::downgrade(&feed);
    drop(feed);
    std::thread::spawn(move || {
        while let Ok((_, b)) = blocks.recv() {
            let Some(feed) = to.upgrade() else { return };
            feed.push(b.iter().copied());
        }
    });
    let messages = pipeline.0.bus().context("sin bus")?;
    let mut told = false;
    loop {
        if let Some(m) = messages.pop_filtered(&[gst::MessageType::Error])
            && let gst::MessageView::Error(e) = m.view()
        {
            anyhow::bail!("{}", e.error());
        }
        if !told && pipeline.0.current_state() == gst::State::Playing {
            told = true;
            *lock(trouble) = None;
            info!("{}: sale {mode}", card.name);
        }
        match far.full.recv_timeout(Duration::from_millis(100)) {
            Ok(b) => {
                if let Some(picture) = far.read(b, <[u8]>::to_vec) {
                    lock(&line).waiting.push_back(gst::Buffer::from_mut_slice(picture));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes() {
        gst::init().unwrap();
        let all = gst::ElementFactory::find("decklinkvideosink").map(|f| f.create().build().unwrap());
        for (width, height) in [(1280, 720), (1920, 1080), (3840, 2160)] {
            for fps in [(24_000, 1001), (24, 1), (25, 1), (30_000, 1001), (30, 1), (50, 1), (60_000, 1001), (60, 1)] {
                let format = Format { width, height, fps };
                let found = mode(format);
                assert_eq!(found.is_none(), height == 720 && format.rate() < 49.0, "{format:?}");
                // It panics if the plugin does not know it.
                if let (Some(sink), Some(m)) = (&all, found) {
                    sink.set_property_from_str("mode", &m);
                }
            }
        }
        assert_eq!(mode(Format { width: 1024, height: 768, fps: (60, 1) }), None);
    }

    #[test]
    fn two_clocks() {
        gst::init().unwrap();
        let b = |n: u8| gst::Buffer::from_slice([n]);
        let seen = |b: gst::Buffer| b.map_readable().unwrap()[0];
        let mut line = Line { waiting: VecDeque::new(), last: b(0) };
        // Nothing yet; then one, that is repeated; and too many: the oldest goes.
        assert_eq!(seen(line.next()), 0);
        line.waiting.push_back(b(1));
        assert_eq!([seen(line.next()), seen(line.next())], [1, 1]);
        line.waiting.extend([2, 3, 4].map(b));
        assert_eq!([seen(line.next()), seen(line.next()), seen(line.next())], [3, 4, 4]);
    }
}
