//! The sound: ten channels, one for each input and two of their own (microphones, a sound
//! desk), mixed in a thread apart in blocks of 10 ms. What comes out goes to whoever has
//! a tap: sound cards and NDI.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::{Audio, AudioMode, CHANNELS, INPUTS, SILENCE_DB, SoundDevice};
use tracing::{info, warn};

use crate::feed::{BLOCK, Feed, RATE, Reader, Sample};
use crate::input::{Running, lock};

/// The highest that comes out: above it there is only distortion.
const CEILING: f32 = 0.97;

/// What the sound of a source waits in its feed, more or less, while its picture does not.
const WAITED: Duration = Duration::from_millis(50);

/// 10 ms of sound, and the moment of the picture that goes with it.
pub type Block = (Instant, Arc<[Sample; BLOCK]>);

struct Desk {
    audio: Audio,
    /// How much of each input is on air.
    air: [f32; INPUTS],
}

struct Shared {
    desk: Mutex<Desk>,
    /// Each channel's: the source's own sound, or that of a device.
    own: Vec<Arc<Feed>>,
    device: Vec<Arc<Feed>>,
    taps: Mutex<Vec<SyncSender<Block>>>,
    /// Highest since the last look: channels, and the mix.
    levels: Mutex<Vec<Sample>>,
    /// Devices that do not work, and why.
    trouble: Mutex<BTreeMap<String, String>>,
    stop: AtomicBool,
}

/// A device in use, until it is dropped.
struct Line {
    device: String,
    stop: Arc<AtomicBool>,
}

impl Drop for Line {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct Sound {
    shared: Arc<Shared>,
    sources: HashMap<usize, Line>,
    speakers: Vec<Line>,
}

/// To listen to the mix.
#[derive(Clone)]
pub struct Tap(Arc<Shared>);

impl Tap {
    pub fn open(&self) -> Receiver<Block> {
        let (tx, rx) = sync_channel(20);
        lock(&self.0.taps).push(tx);
        rx
    }
}

impl Sound {
    pub fn start(audio: &Audio) -> Sound {
        let feeds = || (0..CHANNELS).map(|_| Arc::default()).collect();
        let shared = Arc::new(Shared {
            desk: Mutex::new(Desk { audio: audio.clone(), air: [0.0; INPUTS] }),
            own: feeds(),
            device: feeds(),
            taps: Mutex::default(),
            levels: Mutex::new(vec![[0.0; 2]; CHANNELS + 1]),
            trouble: Mutex::default(),
            stop: AtomicBool::new(false),
        });
        let s = shared.clone();
        std::thread::spawn(move || run(&s));
        let mut sound = Sound { shared, sources: HashMap::new(), speakers: Vec::new() };
        sound.set(audio);
        sound
    }

    /// Where input `i` (from 0) leaves its own sound.
    pub fn feed(&self, i: usize) -> Arc<Feed> {
        self.shared.own[i].clone()
    }

    pub fn tap(&self) -> Tap {
        Tap(self.shared.clone())
    }

    pub fn set(&mut self, audio: &Audio) {
        lock(&self.shared.desk).audio = audio.clone();
        for (i, c) in audio.channels.iter().enumerate() {
            if self.sources.get(&i).map(|l| &l.device) == c.device.as_ref() {
                continue;
            }
            self.sources.remove(&i);
            if let Some(device) = &c.device {
                let feed = self.shared.device[i].clone();
                self.sources.insert(i, line(&self.shared, device, move |d, stop| capture(d, &feed, stop)));
            }
        }
        self.speakers.retain(|l| audio.outputs.contains(&l.device));
        for device in &audio.outputs {
            if !self.speakers.iter().any(|l| &l.device == device) {
                let tap = self.tap();
                self.speakers.push(line(&self.shared, device, move |d, stop| play(d, &tap, stop)));
            }
        }
    }

    pub fn air(&self, air: [f32; INPUTS]) {
        lock(&self.shared.desk).air = air;
    }

    /// In dB, highest since the last time: the channels, and the mix at the end.
    pub fn levels(&self) -> Vec<[f32; 2]> {
        lock(&self.shared.levels).iter_mut().map(|l| std::mem::take(l).map(|v| (v.max(1e-6).log10() * 200.0).round() / 10.0)).collect()
    }

    pub fn trouble(&self) -> BTreeMap<String, String> {
        lock(&self.shared.trouble).clone()
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

fn gain(db: f32) -> f32 {
    if db <= SILENCE_DB { 0.0 } else { 10f32.powf(db / 20.0) }
}

/// How much of each input is on air. In the middle of a transition, so that together they
/// sound as loud as one. `pips`: the input of each picture in picture, and how much of it.
pub fn on_air(program: usize, preview: usize, position: f32, pips: &[(usize, f32)], black: f32) -> [f32; INPUTS] {
    let mut air = [0.0; INPUTS];
    let angle = position.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    air[preview - 1] = angle.sin();
    air[program - 1] = if program == preview { 1.0 } else { angle.cos() };
    for (source, level) in pips {
        air[source - 1] = air[source - 1].max(*level);
    }
    air.map(|a| a * (1.0 - black.clamp(0.0, 1.0)))
}

fn run(shared: &Shared) {
    let mut readers: Vec<[Reader; 2]> = (0..CHANNELS).map(|_| Default::default()).collect();
    let mut gains = [0.0f32; CHANNELS];
    let (mut master, mut limit) = (0.0f32, 1.0f32);
    let mut begun = Instant::now();
    let mut blocks = 0u64;
    let recover = 1.0 - (-1.0 / (0.2 * RATE as f32)).exp();
    while !shared.stop.load(Ordering::Relaxed) {
        let (audio, air) = {
            let d = lock(&shared.desk);
            (d.audio.clone(), d.air)
        };
        let mut mix = [[0.0f32; 2]; BLOCK];
        let mut peaks = [[0.0f32; 2]; CHANNELS + 1];
        for (i, c) in audio.channels.iter().enumerate().take(CHANNELS) {
            let mut block = [[0.0; 2]; BLOCK];
            let from = c.device.is_some() as usize;
            let feed = if from == 1 { &shared.device[i] } else { &shared.own[i] };
            readers[i][from].read(feed, c.delay_ms, &mut block);
            let open = match c.mode {
                AudioMode::Off => 0.0,
                AudioMode::On => 1.0,
                AudioMode::Follow => air.get(i).copied().unwrap_or(1.0),
            };
            let level = gain(c.gain_db);
            let to = level * open;
            for (n, (m, s)) in mix.iter_mut().zip(&block).enumerate() {
                // From one block to the next, little by little: a jump is a click.
                let g = gains[i] + (to - gains[i]) * n as f32 / BLOCK as f32;
                for side in 0..2 {
                    m[side] += s[side] * g;
                    // Also what is not on air: to see it before it is.
                    peaks[i][side] = peaks[i][side].max((s[side] * level).abs());
                }
            }
            gains[i] = to;
        }
        let to = if audio.mute { 0.0 } else { gain(audio.master_db) };
        for (n, m) in mix.iter_mut().enumerate() {
            let g = master + (to - master) * n as f32 / BLOCK as f32;
            *m = m.map(|v| v * g);
            let peak = m[0].abs().max(m[1].abs());
            limit += (1.0 - limit) * recover;
            if peak * limit > CEILING {
                limit = CEILING / peak;
            }
            *m = m.map(|v| v * limit);
            for side in 0..2 {
                peaks[CHANNELS][side] = peaks[CHANNELS][side].max(m[side].abs());
            }
        }
        master = to;
        for (l, p) in lock(&shared.levels).iter_mut().zip(peaks) {
            *l = [l[0].max(p[0]), l[1].max(p[1])];
        }
        let block: Block = (begun + Duration::from_millis(blocks * 10) - WAITED, Arc::new(mix));
        // One that is full loses this block, but does not hold up the others.
        lock(&shared.taps).retain(|t| !matches!(t.try_send(block.clone()), Err(std::sync::mpsc::TrySendError::Disconnected(_))));

        blocks += 1;
        let due = begun + Duration::from_millis(blocks * 10);
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        } else if now - due > Duration::from_millis(200) {
            // The computer was asleep, or nearly: not everything at once now.
            (begun, blocks) = (now, 0);
        }
    }
}

/// Keeps a device going in a thread of its own.
fn line(shared: &Arc<Shared>, device: &str, work: impl Fn(&str, &AtomicBool) -> anyhow::Result<()> + Send + 'static) -> Line {
    let stop = Arc::new(AtomicBool::new(false));
    let (shared, name, ended) = (shared.clone(), device.to_string(), stop.clone());
    std::thread::spawn(move || {
        let over = || ended.load(Ordering::Relaxed) || shared.stop.load(Ordering::Relaxed);
        while !over() {
            lock(&shared.trouble).remove(&name);
            if let Err(e) = work(&name, &ended) {
                warn!("sonido {name}: {e:#}");
                lock(&shared.trouble).insert(name.clone(), format!("{e:#}"));
            }
            for _ in 0..20 {
                if !over() {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        lock(&shared.trouble).remove(&name);
    });
    Line { device: device.into(), stop }
}

pub fn caps() -> gst::Caps {
    gst::Caps::builder("audio/x-raw").field("format", "F32LE").field("rate", RATE as i32).field("channels", 2i32).field("layout", "interleaved").build()
}

/// When the sound of a source is given.
#[derive(Clone, Copy, PartialEq)]
pub enum Pace {
    /// As it comes.
    Arrival,
    /// At its time, which is that of its picture.
    Stream,
    File,
}

/// A sink that leaves the sound in `feed`, and what turns any sound into the mixer's.
/// Returns its entrance.
pub fn receiver(pipeline: &gst::Bin, feed: &Arc<Feed>, pace: Pace) -> anyhow::Result<gst::Element> {
    let feed = feed.clone();
    let sink = gst_app::AppSink::builder()
        .caps(&caps())
        .sync(pace != Pace::Arrival)
        // A file, on going back to the beginning, waits for both. What is live does not: the
        // picture may come and the sound not.
        .async_(pace == Pace::File)
        .callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(map) = sample.buffer().and_then(|b| b.map_readable().ok()) {
                        feed.push(map.as_chunks::<8>().0.iter().map(|s| [f32::from_le_bytes([s[0], s[1], s[2], s[3]]), f32::from_le_bytes([s[4], s[5], s[6], s[7]])]));
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        )
        .build();
    let queue = gst::ElementFactory::make("queue").build()?;
    let convert = gst::ElementFactory::make("audioconvert").build()?;
    let resample = gst::ElementFactory::make("audioresample").build()?;
    let all = [&queue, &convert, &resample, sink.upcast_ref()];
    pipeline.add_many(all)?;
    gst::Element::link_many(all)?;
    for e in all {
        e.sync_state_with_parent()?;
    }
    Ok(queue)
}

/// The mix as a source for a pipeline.
pub fn sender() -> gst_app::AppSrc {
    gst_app::AppSrc::builder()
        .caps(&caps())
        .format(gst::Format::Time)
        .is_live(true)
        .do_timestamp(true)
        .min_latency(10_000_000)
        .max_buffers(20)
        .leaky_type(gst_app::AppLeakyType::Downstream)
        .build()
}

pub fn buffer(block: &[Sample; BLOCK]) -> gst::Buffer {
    let bytes: Vec<u8> = block.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let mut b = gst::Buffer::from_mut_slice(bytes);
    if let Some(b) = b.get_mut() {
        b.set_duration(gst::ClockTime::from_mseconds(10));
    }
    b
}

/// If the device goes away, so does the sound: left to itself, the system would go on with
/// another one, which may well be this same mix.
fn stay() -> gst::Structure {
    gst::Structure::builder("props").field("node.dont-reconnect", "true").field("node.dont-fallback", "true").field("node.dont-move", "true").build()
}

/// A channel that listens to where the mix comes out: it would howl.
pub fn howls(audio: &Audio) -> bool {
    audio.channels.iter().filter_map(|c| c.device.as_deref()?.strip_suffix(".monitor")).any(|d| audio.outputs.iter().any(|o| o == d))
}

fn check(messages: &gst::Bus) -> anyhow::Result<()> {
    match messages.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos]) {
        None => Ok(()),
        Some(m) => match m.view() {
            gst::MessageView::Error(e) => anyhow::bail!("{}", e.error()),
            _ => anyhow::bail!(tr("ha terminado", "it has ended")),
        },
    }
}

fn capture(device: &str, feed: &Arc<Feed>, stop: &AtomicBool) -> anyhow::Result<()> {
    feed.reset();
    let pipeline = Running(gst::Pipeline::new());
    let src = gst::ElementFactory::make("pulsesrc").property("device", device).property("client-name", "PixelSwitch 4K").property("stream-properties", stay()).property("latency-time", 10_000i64).property("buffer-time", 100_000i64).build()?;
    pipeline.0.add(&src)?;
    src.link(&receiver(pipeline.0.upcast_ref(), feed, Pace::Arrival)?)?;
    pipeline.0.set_state(gst::State::Playing).context(tr("no se puede abrir", "cannot be opened"))?;
    info!("sonido: entra {device}");
    let messages = pipeline.0.bus().context("sin bus")?;
    while !stop.load(Ordering::Relaxed) {
        check(&messages)?;
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// What `feed` receives as a source for a pipeline that asks for it at its own pace.
pub fn steady(feed: &Arc<Feed>) -> gst_app::AppSrc {
    let (from, mut reader, mut made) = (feed.clone(), Reader::new(15), 0u64);
    gst_app::AppSrc::builder()
        .caps(&caps())
        .format(gst::Format::Time)
        .max_buffers(1)
        .callbacks(
            gst_app::AppSrcCallbacks::builder()
                .need_data(move |src, _| {
                    let mut block = [[0.0; 2]; BLOCK];
                    reader.read(&from, 0, &mut block);
                    let mut b = buffer(&block);
                    if let Some(b) = b.get_mut() {
                        b.set_pts(gst::ClockTime::from_mseconds(made * 10));
                    }
                    made += 1;
                    let _ = src.push_buffer(b);
                })
                .build(),
        )
        .build()
}

/// The card asks for the sound at its own pace, and a reader adapts the mix to it.
fn play(device: &str, tap: &Tap, stop: &AtomicBool) -> anyhow::Result<()> {
    let feed = Arc::new(Feed::default());
    let pipeline = Running(gst::Pipeline::new());
    let src = steady(&feed);
    let convert = gst::ElementFactory::make("audioconvert").build()?;
    let resample = gst::ElementFactory::make("audioresample").build()?;
    let sink = gst::ElementFactory::make("pulsesink")
        .property("device", device)
        .property("client-name", "PixelSwitch 4K").property("stream-properties", stay())
        .property("latency-time", 10_000i64)
        .property("buffer-time", 40_000i64)
        .build()?;
    let all = [src.upcast_ref(), &convert, &resample, &sink];
    pipeline.0.add_many(all)?;
    gst::Element::link_many(all)?;
    pipeline.0.set_state(gst::State::Playing).context(tr("no se puede abrir", "cannot be opened"))?;
    info!("sonido: sale por {device}");
    let messages = pipeline.0.bus().context("sin bus")?;
    let blocks = tap.open();
    while !stop.load(Ordering::Relaxed) {
        check(&messages)?;
        match blocks.recv_timeout(Duration::from_millis(500)) {
            Ok((_, b)) => feed.push(b.iter().copied()),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Ok(()),
        }
    }
    Ok(())
}

/// The computer's sound devices: where it comes in, and where it goes out.
pub fn devices() -> (Vec<SoundDevice>, Vec<SoundDevice>) {
    let (mut into, mut out) = (Vec::new(), Vec::new());
    let Some(provider) = gst::DeviceProviderFactory::by_name("pulsedeviceprovider") else { return (into, out) };
    for d in provider.devices() {
        let Some(id) = d.create_element(None).ok().and_then(|e| e.property::<Option<String>>("device")) else { continue };
        let device = SoundDevice { id, name: d.display_name().into() };
        if d.has_classes("Audio/Source") { into.push(device) } else { out.push(device) }
    }
    (into, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_howling() {
        let mut a = Audio { outputs: vec!["hdmi".into()], ..Default::default() };
        a.channels[8].device = Some("mic".into());
        assert!(!howls(&a));
        a.channels[8].device = Some("hdmi.monitor".into());
        assert!(howls(&a));
    }

    #[test]
    fn follows_the_picture() {
        assert_eq!(on_air(1, 2, 0.0, &[], 0.0)[..3], [1.0, 0.0, 0.0]);
        let half = on_air(1, 2, 0.5, &[], 0.0);
        assert!((half[0].powi(2) + half[1].powi(2) - 1.0).abs() < 1e-5);
        assert_eq!(on_air(3, 3, 0.7, &[], 0.0)[2], 1.0);
        assert_eq!(on_air(1, 2, 0.3, &[(3, 1.0)], 1.0), [0.0; INPUTS]);
        assert_eq!(on_air(1, 2, 0.0, &[(1, 0.5), (3, 0.5)], 0.0)[..3], [1.0, 0.0, 0.5]);
        assert_eq!(gain(SILENCE_DB), 0.0);
        assert_eq!(gain(0.0), 1.0);
    }
}
