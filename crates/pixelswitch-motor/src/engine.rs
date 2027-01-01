//! The engine's loop: at the mixer's own steady pace it takes what the inputs have,
//! mixes it and leaves it for the outputs. Nothing here waits for anybody.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::Engine as _;
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Audio, Bus, Command, Device, Effect, Event, Format, INPUTS, InputConfig, InputState, Kind, MAX_MS, MEMORIES, MemoryInfo, NAME_CHARS, OutputState, RecordConfig, RemoteState, Signal, State, Stats, Title, multiview};
use pixelswitch_proto::lock::Lock;
use tracing::{error, warn};

use crate::caption::{self, Drawer, Want};
use crate::control::{self, Client, Control, Msg, line};
use crate::files::{self, Thumbs};
use crate::film::Film;
use crate::gpu::{FORMAT, Gpu, Mix, Picture, Quad, Target, WHOLE};
use crate::input::{Input, lock};
use crate::decklink::{self, Sending};
use crate::ndi::{Outgoing, Finder};
use crate::output::Stage;
use crate::show::{self, Memory, Remote, Show};
use crate::mixer::Layer;
use crate::sound::{Sound, howls, on_air};
use crate::take::{self, Take, Where};

/// Size and pace of the live picture for the interfaces.
const VIEW: (u32, u32) = (960, 540);
const VIEW_FPS: f64 = 15.0;
const METER_FPS: f64 = 20.0;
/// Frames the GPU may have pending: with more, it cannot keep up.
const PENDING: usize = 3;
/// A frame that takes this long is worth an explanation in the log.
const SLOW: Duration = Duration::from_millis(100);
/// What each input is called in the log.
const ENTRIES: [&str; INPUTS] = ["entrada 1", "entrada 2", "entrada 3", "entrada 4", "entrada 5", "entrada 6", "entrada 7", "entrada 8"];
/// How often lost frames are written down, while there are any.
const TOLD: Duration = Duration::from_secs(10);
const SAVE_AFTER: Duration = Duration::from_millis(500);

const RED: [f32; 4] = [0.9, 0.1, 0.1, 1.0];
const GREEN: [f32; 4] = [0.1, 0.75, 0.25, 1.0];
const GREY: [f32; 4] = [0.22, 0.25, 0.3, 1.0];

struct Slot {
    input: Input,
    picture: Picture,
    lit: bool,
}

/// A live picture on its way back from the GPU.
struct Shot {
    target: Target,
    buffer: wgpu::Buffer,
    /// None: still on the GPU.
    ready: Arc<Mutex<Option<bool>>>,
    busy: bool,
}

/// A name or the logo, as last asked for and as last drawn.
#[derive(Default)]
struct Art {
    asked: Option<Want>,
    drawn: Option<(Want, wgpu::BindGroup, u32, u32)>,
    trouble: Option<String>,
}

impl Art {
    fn ready(&self) -> bool {
        self.asked.is_some() && self.drawn.as_ref().map(|d| &d.0) == self.asked.as_ref()
    }
}

/// What each part of a frame has taken.
struct Laps(Instant, Vec<(&'static str, Duration)>);

impl Laps {
    fn start() -> Laps {
        Laps(Instant::now(), Vec::with_capacity(16))
    }

    fn lap(&mut self, what: &'static str) {
        let now = Instant::now();
        self.1.push((what, now - self.0));
        self.0 = now;
    }
}

type Label = (wgpu::BindGroup, u32, u32);

/// Frames not made on time, to say when it was and what took so long.
#[derive(Default)]
struct Losses {
    /// By seconds, those of the last minute, with how many there were in all.
    minute: VecDeque<(Instant, u64)>,
    /// How many were already written down, and when.
    told: u64,
    when: Option<Instant>,
    /// The slowest frame since then.
    worst: (Duration, Vec<(&'static str, Duration)>),
}

impl Losses {
    fn frame(&mut self, took: Duration, laps: &[(&'static str, Duration)]) {
        if took > self.worst.0 {
            self.worst = (took, laps.to_vec());
        }
    }

    /// Every second. Those of the last minute, and what has to be written down.
    fn second(&mut self, all: u64, now: Instant) -> (u64, Option<String>) {
        while self.minute.len() > 1 && self.minute.front().is_some_and(|m| now.duration_since(m.0) > Duration::from_secs(60)) {
            self.minute.pop_front();
        }
        let recent = all - self.minute.front().map_or(0, |m| m.1);
        self.minute.push_back((now, all));
        let mut text = None;
        if self.when.is_none_or(|w| now.duration_since(w) >= TOLD) {
            let new = all - self.told;
            if new > 0 || self.worst.0 > SLOW {
                let laps: Vec<String> = self.worst.1.iter().filter(|l| l.1 >= Duration::from_millis(1)).map(|(what, took)| format!("{what} {took:.0?}")).collect();
                text = Some(format!("{new} fotogramas perdidos ({all} en total); el más lento, {:.0?} ({})", self.worst.0, laps.join(", ")));
                (self.told, self.when) = (all, Some(now));
            }
            self.worst = Default::default();
        }
        (recent, text)
    }
}

pub struct Engine {
    gpu: Arc<Gpu>,
    stage: Arc<Stage>,
    show: Show,
    saver: Sender<Show>,
    /// Ends when there is no more to save.
    saving: JoinHandle<()>,
    /// Changed, and not saved yet.
    dirty: Option<Instant>,
    slots: Vec<Slot>,
    program: Target,
    /// The preview with its pictures in picture, while there are any.
    ahead: Target,
    multiview: Target,
    black: Target,
    mix: Mix,
    labels: HashMap<String, Label>,
    drawer: Drawer,
    art: HashMap<caption::Slot, Art>,
    thumbs: Thumbs,
    monitors: Vec<OutputState>,
    clients: BTreeMap<u64, Client>,
    control: Control,
    address: Option<String>,
    /// To the thread that owns the windows.
    outputs: Box<dyn Fn(BTreeMap<String, Bus>) + Send>,
    shots: HashMap<Bus, Shot>,
    /// None: there is no NDI on this computer.
    finder: Option<Finder>,
    sources: Vec<String>,
    casts: Vec<Outgoing>,
    /// To DeckLink cards.
    cards: Vec<Sending>,
    sound: Sound,
    /// Only while someone wants it: a recording or a broadcast.
    film: Option<Film>,
    record: Option<Take>,
    stream: Option<Take>,
    /// Megabytes free for recordings.
    room: u64,
    /// Compressed pictures come back through here.
    pictures: Receiver<(Bus, Arc<str>)>,
    /// To the thread that compresses them: only one, so that they stay in order.
    packer: SyncSender<(Bus, Vec<u8>)>,
    /// Whom to tell what has been found.
    devices: (Sender<(u64, Event)>, Receiver<(u64, Event)>),
    pending: Arc<AtomicUsize>,
    stats: Stats,
    times: Vec<Duration>,
    made: u32,
    second: Instant,
    last_state: Option<State>,
    /// Nothing more to do.
    over: bool,
    laps: Laps,
    losses: Losses,
}

impl Engine {
    pub fn new(gpu: Arc<Gpu>, stage: Arc<Stage>, show: Show, path: PathBuf, control: Control, outputs: Box<dyn Fn(BTreeMap<String, Bus>) + Send>) -> Engine {
        let (saver, to_save) = channel::<Show>();
        let file = path;
        let saving = std::thread::spawn(move || {
            while let Ok(show) = to_save.recv() {
                if let Err(e) = show.save(&file) {
                    error!("no se puede guardar {}: {e:#}", file.display());
                }
            }
        });
        let (packer, to_pack) = sync_channel::<(Bus, Vec<u8>)>(4);
        let (packed, pictures) = channel();
        std::thread::spawn(move || {
            while let Ok((bus, data)) = to_pack.recv() {
                let rgb: Vec<u8> = data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
                let mut jpeg = Vec::new();
                if image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 75).encode(&rgb, VIEW.0, VIEW.1, image::ExtendedColorType::Rgb8).is_ok() {
                    let _ = packed.send((bus, line(&Event::Picture { bus, jpeg: base64::engine::general_purpose::STANDARD.encode(jpeg) })));
                }
            }
        });
        let Format { width, height, .. } = show.format;
        // Before the inputs, which may need it.
        let finder = Finder::start();
        decklink::cards();
        let sound = Sound::start(&show.audio);
        let slots = show.inputs.iter().enumerate().map(|(n, i)| Slot { input: Input::start(&gpu, i.source.clone(), show.format, sound.feed(n), None), picture: Picture::new(&gpu, width, height), lit: false }).collect();
        let stats = Stats { gpu: gpu.name.clone(), ..Default::default() };
        let devices = channel();
        let mut engine = Engine {
            drawer: Drawer::start(),
            art: HashMap::new(),
            thumbs: Thumbs::start(devices.0.clone()),
            program: gpu.target(width, height),
            ahead: gpu.target(width, height),
            multiview: gpu.target(width, height),
            black: gpu.target(2, 2),
            mix: Mix::new(&gpu),
            gpu,
            stage,
            show,
            saver,
            saving,
            dirty: None,
            slots,
            labels: HashMap::new(),
            monitors: Vec::new(),
            clients: BTreeMap::new(),
            control,
            address: control::address(),
            outputs,
            shots: HashMap::new(),
            finder,
            sources: Vec::new(),
            casts: Vec::new(),
            cards: Vec::new(),
            sound,
            film: None,
            record: None,
            stream: None,
            room: 0,
            pictures,
            packer,
            devices,
            pending: Arc::default(),
            stats,
            times: Vec::new(),
            made: 0,
            second: Instant::now(),
            last_state: None,
            over: false,
            laps: Laps::start(),
            losses: Losses::default(),
        };
        engine.cast();
        engine
    }

    /// Starts sending what has to be sent by NDI and by DeckLink, and stops the rest.
    fn cast(&mut self) {
        let wanted: &[Bus] = if self.finder.is_some() { &self.show.ndi } else { &[] };
        self.casts.retain(|c| wanted.contains(&c.bus));
        for bus in wanted {
            if !self.casts.iter().any(|c| c.bus == *bus) {
                self.casts.push(Outgoing::start(&self.gpu, *bus, self.show.format, self.sound.tap()));
            }
        }
        self.cards.retain(|c| self.show.outputs.contains_key(&c.path));
        for (path, bus) in self.show.outputs.iter().filter(|o| decklink::is_card(o.0)) {
            // To another bus without closing the card: there is no cut.
            if let Some(c) = self.cards.iter_mut().find(|c| &c.path == path) {
                c.bus = *bus;
            } else {
                self.cards.extend(Sending::start(&self.gpu, path, *bus, self.show.format, self.sound.tap()));
            }
        }
    }

    pub fn run(mut self, rx: &Receiver<Msg>) {
        (self.outputs)(self.show.outputs.clone());
        let mut begun = Instant::now();
        let mut frame = 0u64;
        let mut format = self.show.format;
        loop {
            while let Ok(msg) = rx.try_recv() {
                let quit = match &msg {
                    Msg::Quit => true,
                    Msg::Order(id, Command::Quit) => self.clients.get(id).is_some_and(Client::local),
                    _ => false,
                };
                if !quit {
                    self.message(msg);
                }
                if quit || self.over {
                    if self.dirty.is_some() {
                        let _ = self.saver.send(self.show.clone());
                    }
                    for take in [self.record.take(), self.stream.take()].into_iter().flatten() {
                        take.finish();
                    }
                    let Engine { saver, saving, .. } = self;
                    drop(saver);
                    let _ = saving.join();
                    return;
                }
            }
            if format != self.show.format {
                format = self.show.format;
                (begun, frame) = (Instant::now(), 0);
            }
            let started = Instant::now();
            self.laps = Laps::start();
            let _ = self.gpu.device.poll(wgpu::PollType::Poll);
            self.laps.lap("gpu");
            self.write();
            self.show.mixer.step((format.fps.1 as f64 / format.fps.0 as f64) as f32);
            if self.pending.load(Ordering::Acquire) >= PENDING {
                self.stats.lost += 1;
            } else {
                self.draw(frame, begun + period(format, frame));
            }
            self.times.push(started.elapsed());
            self.report(frame);
            self.laps.lap("avisos");
            self.losses.frame(started.elapsed(), &self.laps.1);

            // From the beginning and not from the last frame: errors do not add up.
            frame += 1;
            let due = begun + period(format, frame);
            let now = Instant::now();
            if due > now {
                std::thread::sleep(due - now);
            } else {
                let late = ((now - due).as_secs_f64() * format.rate()) as u64;
                frame += late;
                self.stats.lost += late;
            }
        }
    }

    fn target(&self, bus: Bus) -> &Target {
        match self.show.mixer.resolve(bus) {
            Bus::Program => &self.program,
            Bus::Multiview => &self.multiview,
            Bus::Preview if self.dressed() => &self.ahead,
            Bus::Preview => &self.slots[self.show.mixer.preview - 1].picture.target,
            Bus::Input(n) => self.slots.get(n.wrapping_sub(1)).map_or(&self.black, |s| &s.picture.target),
            Bus::Black | Bus::Aux(_) | Bus::Sent => &self.black,
        }
    }

    /// `at`: when this frame is due.
    fn draw(&mut self, frame: u64, at: Instant) {
        let gpu = self.gpu.clone();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        // The largest pictures to draw, and often nobody is looking.
        let multiview = self.wanted(Bus::Multiview, frame);
        let whole: Vec<bool> = (1..=self.slots.len()).map(|n| self.whole(n)).collect();
        for (i, s) in self.slots.iter_mut().enumerate() {
            let gone = !matches!(s.input.status().0, Signal::Ok);
            if gone {
                if std::mem::take(&mut s.lit) {
                    s.picture.clear(&mut enc);
                }
            } else if let Some(f) = s.input.take_frame() {
                s.picture.put(&gpu, &mut enc, f);
                s.lit = true;
            }
            if s.lit {
                s.picture.refresh(&gpu, &mut enc, whole[i], multiview);
            }
            self.laps.lap(ENTRIES[i]);
        }
        let m = &self.show.mixer;
        let pips: Vec<_> = m.pips.iter().filter(|p| p.level > 0.0).map(|p| (p.config.source, p.level)).collect();
        self.sound.air(on_air(m.program, m.preview, m.position, &pips, m.ftb_level));
        let to = m.preview - 1;
        let (old, new, effect, position) = match &m.swapping {
            Some(s) => (s.program - 1, m.program - 1, Effect::Mix, s.seen()),
            None => (m.program - 1, to, m.effect, m.position),
        };
        self.mix.draw(&gpu, &mut enc, &self.program, (old, &self.slots[old].picture.target), (new, &self.slots[new].picture.target), effect, position, m.ftb_level);
        let mut over = self.pips(false);
        over.extend(self.captions(false));
        if !over.is_empty() {
            gpu.paint_over(&mut enc, &self.program, &over);
        }
        if self.dressed() && (multiview || self.wanted(Bus::Preview, frame)) {
            let over = self.pips(true).into_iter().chain(self.captions(true));
            let mut quads = vec![Quad { rect: WHOLE, color: [1.0; 4], picture: Some(&self.slots[to].picture.target.bind), part: WHOLE, key: None }];
            quads.extend(over);
            gpu.paint(&mut enc, &self.ahead.view, FORMAT, None, &quads);
        }
        if multiview {
            self.draw_multiview(&mut enc);
        }
        self.start_shots(&mut enc, frame);
        self.laps.lap("mezcla");
        let mut casts = std::mem::take(&mut self.casts);
        for c in &mut casts {
            c.copy(&mut enc, self.target(c.bus));
        }
        let mut cards = std::mem::take(&mut self.cards);
        for c in &mut cards {
            c.copy(&gpu, &mut enc, self.target(c.bus));
        }
        if let Some(f) = &mut self.film {
            f.copy(&gpu, &mut enc, at);
        }
        gpu.submit(enc);
        if let Some(f) = &mut self.film {
            f.submitted();
        }
        for c in &mut casts {
            c.submitted();
        }
        self.casts = casts;
        for c in &mut cards {
            c.submitted();
        }
        self.cards = cards;
        self.laps.lap("envio");
        self.read_shots();
        self.pending.fetch_add(1, Ordering::AcqRel);
        let pending = self.pending.clone();
        gpu.queue.on_submitted_work_done(move || {
            pending.fetch_sub(1, Ordering::AcqRel);
        });
        let shown = self.show.outputs.iter().map(|(monitor, bus)| (monitor.clone(), self.target(*bus).bind.clone())).collect();
        self.stage.show(self.show.format.width as f64 / self.show.format.height as f64, shown);
        self.made += 1;
    }

    /// Asks for the names and the logo as they have to be, and takes the ones already drawn.
    fn write(&mut self) {
        let size @ (_, height) = (self.show.format.width, self.show.format.height);
        let m = &mut self.show.mixer;
        let t = &m.titles;
        let title = |title: &Title| Want::Title(title.clone(), t.style.clone(), size);
        let logo = m.logo.config.path.as_ref().filter(|_| m.logo.on || m.logo.preview || m.logo.level > 0.0);
        let wants = [
            (caption::Slot::Air, t.shown.as_ref().map(title)),
            (caption::Slot::Ahead, t.ahead().filter(|a| Some(*a) != t.shown.as_ref()).map(title)),
            (caption::Slot::Logo, logo.map(|p| Want::Logo(p.clone(), ((height as f32 * m.logo.config.size).round() as u32).max(1)))),
        ];
        for (slot, want) in wants {
            let art = self.art.entry(slot).or_default();
            if art.asked != want {
                if let Some(w) = &want {
                    self.drawer.ask(slot, w.clone());
                } else {
                    *art = Art::default();
                }
                art.asked = want;
            }
        }
        while let Ok((slot, want, drawn)) = self.drawer.done.try_recv() {
            let art = self.art.entry(slot).or_default();
            // By now something else may have been asked for.
            if art.asked.as_ref() != Some(&want) {
                continue;
            }
            (art.drawn, art.trouble) = match drawn {
                Ok(d) => (Some((want, self.gpu.still(d.width, d.height, &d.data), d.width, d.height)), None),
                Err(e) => (None, Some(e)),
            };
        }
        let ready = |slot| self.art.get(&slot).is_some_and(Art::ready);
        (m.titles.ready, m.logo.ready) = (ready(caption::Slot::Air), ready(caption::Slot::Logo));
    }

    /// Whether the preview has something over its input.
    fn dressed(&self) -> bool {
        let m = &self.show.mixer;
        m.pips.iter().any(|p| p.seen(true) > 0.0) || m.titles.ahead().is_some() || m.logo.seen(true) > 0.0
    }

    /// The logo, and the name over everything.
    fn captions(&self, ahead: bool) -> Vec<Quad<'_>> {
        let (w, h) = (self.show.format.width as f32, self.show.format.height as f32);
        let m = &self.show.mixer;
        let light = if ahead { 1.0 } else { 1.0 - m.ftb_level };
        // Whole pixels, one for one with how it was drawn.
        let place = |(pw, ph): (f32, f32), across: f32, down: f32, (mx, my): (f32, f32)| {
            let to = |all: f32, length: f32, margin: f32, at: f32| (margin * all + at * (all - 2.0 * margin * all - length)).round() / all;
            [to(w, pw, mx, across), to(h, ph, my, down), pw / w, ph / h]
        };
        let mut quads = Vec::new();
        let drawn = |slot| self.art.get(&slot).and_then(|a| a.drawn.as_ref());
        let seen = m.logo.seen(ahead) * m.logo.config.opacity;
        if seen > 0.0 && let Some((_, picture, pw, ph)) = drawn(caption::Slot::Logo) {
            // While a new size is drawn, the one there was is stretched.
            let c = &m.logo.config;
            let tall = (h * c.size).round().max(1.0);
            let wide = (*pw as f32 * tall / *ph as f32).round();
            quads.push(Quad { rect: place((wide, tall), c.across, c.down, (0.03, 0.053)), color: [light, light, light, seen], picture: Some(picture), part: WHOLE, key: None });
        }
        let t = &m.titles;
        let (slot, seen) = match ahead {
            false => (caption::Slot::Air, if t.shown.is_some() { t.level } else { 0.0 }),
            true if t.ahead().is_none() => (caption::Slot::Air, 0.0),
            true if t.ahead() == t.shown.as_ref() => (caption::Slot::Air, 1.0),
            true => (caption::Slot::Ahead, 1.0),
        };
        if seen > 0.0 && let Some((_, picture, pw, ph)) = drawn(slot) {
            let down = if t.style.top { 0.0 } else { 1.0 };
            quads.push(Quad { rect: place((*pw as f32, *ph as f32), t.style.across, down, (0.05, 0.08)), color: [light, light, light, seen], picture: Some(picture), part: WHOLE, key: None });
        }
        quads
    }

    /// Whether this frame of the interface's live pictures is one of those sent.
    fn shot_due(&self, frame: u64) -> bool {
        frame.is_multiple_of((self.show.format.rate() / VIEW_FPS).round().max(1.0) as u64)
    }

    /// Whether input `n` is used at its whole size, and not only in the multiview.
    fn whole(&self, n: usize) -> bool {
        let m = &self.show.mixer;
        let is = |b: Bus| m.resolve(b) == Bus::Input(n);
        n == m.program
            || n == m.preview
            || m.swapping.as_ref().is_some_and(|s| s.program == n || s.source == n)
            || m.pips.iter().any(|p| p.config.source == n && (p.seen(false) > 0.0 || p.seen(true) > 0.0))
            || self.show.outputs.values().any(|b| is(*b))
            || self.casts.iter().any(|c| is(c.bus))
            || self.cards.iter().any(|c| is(c.bus))
            || self.clients.values().any(|c| c.view.is_some_and(is))
    }

    /// Whether someone will see that bus in this frame.
    fn wanted(&self, bus: Bus, frame: u64) -> bool {
        let is = |b: Bus| self.show.mixer.resolve(b) == bus;
        self.show.outputs.values().any(|b| is(*b)) || self.casts.iter().any(|c| is(c.bus)) || (self.shot_due(frame) && self.clients.values().any(|c| c.view.is_some_and(is)))
    }

    /// The pictures in picture as they are now in the program, or in the preview (`ahead`).
    fn pips(&self, ahead: bool) -> Vec<Quad<'_>> {
        let (w, h) = (self.show.format.width as f32, self.show.format.height as f32);
        let m = &self.show.mixer;
        // They go to black with the rest.
        let light = if ahead { 1.0 } else { 1.0 - m.ftb_level };
        let mut quads = Vec::new();
        for (i, p) in m.pips.iter().enumerate() {
            let (seen, c) = (p.seen(ahead), &p.config);
            if seen <= 0.0 {
                continue;
            }
            // In whole pixels, for the edges to be sharp.
            let [x, y, pw, ph] = c.rect();
            let (x0, y0) = ((x * w).round() / w, (y * h).round() / h);
            let (x1, y1) = (((x + pw) * w).round() / w, ((y + ph) * h).round() / h);
            let [l, t, r, b] = c.crop;
            let picture = |source: usize, seen: f32| Quad {
                rect: [x0, y0, x1 - x0, y1 - y0],
                color: [light, light, light, seen],
                picture: Some(&self.slots[source - 1].picture.target.bind),
                part: [l, t, 1.0 - l - r, 1.0 - t - b],
                key: Some(&c.key).filter(|k| k.on),
            };
            match m.swapping.as_ref().filter(|s| s.pip == i && !ahead) {
                // One over the other, and between them as much is covered as with one.
                Some(s) => {
                    let new = seen * s.seen();
                    quads.push(picture(s.source, (seen - new) / (1.0 - new).max(1e-4)));
                    quads.push(picture(c.source, new));
                }
                None => quads.push(picture(c.source, seen)),
            }
            let line = (c.border * h).round();
            // Around someone cut out it would be a frame in the air.
            if line > 0.0 && !c.key.on {
                // Four sides, and not a box behind: it would show through in the fades.
                let (bx, by) = (line / w, line / h);
                let [r, g, b] = c.color.map(|v| v as f32 / 255.0 * light);
                for rect in [[x0 - bx, y0 - by, x1 - x0 + 2.0 * bx, by], [x0 - bx, y1, x1 - x0 + 2.0 * bx, by], [x0 - bx, y0, bx, y1 - y0], [x1, y0, bx, y1 - y0]] {
                    quads.push(Quad { rect, color: [r, g, b, seen], picture: None, part: WHOLE, key: None });
                }
            }
        }
        quads
    }

    fn draw_multiview(&mut self, enc: &mut wgpu::CommandEncoder) {
        let (w, h) = (self.show.format.width as f32, self.show.format.height as f32);
        let m = &self.show.mixer;
        let in_air = |n: usize| n == m.program || (n == m.preview && m.position > 0.0) || m.pips.iter().any(|p| p.level > 0.0 && p.config.source == n);
        let mut texts = Vec::new();
        for (bus, _) in multiview() {
            texts.push(match bus {
                Bus::Program => t!("PROGRAMA{}", "PROGRAM{}", if m.ftb { tr(" · A NEGRO", " · BLACK") } else { "" }),
                Bus::Preview => tr("PREVIO", "PREVIEW").into(),
                Bus::Input(n) => {
                    let signal = match self.slots[n - 1].input.status().0 {
                        Signal::Lost => tr(" · SIN SEÑAL", " · NO SIGNAL"),
                        Signal::Connecting => tr(" · CONECTANDO", " · CONNECTING"),
                        Signal::Ok | Signal::Empty => "",
                    };
                    format!("{n}  {}{signal}", self.show.inputs[n - 1].name)
                }
                _ => String::new(),
            });
        }
        // Names being typed leave old ones behind.
        if self.labels.len() > 100 {
            self.labels.clear();
        }
        let size = (h * 0.026).max(10.0);
        for t in &texts {
            if !self.labels.contains_key(t) {
                let label = self.gpu.text(t, size);
                self.labels.insert(t.clone(), label);
            }
        }
        let mut quads = Vec::new();
        let edge = (h / 270.0).max(2.0);
        for ((bus, [x, y, tw, th]), text) in multiview().into_iter().zip(&texts) {
            let color = match bus {
                Bus::Program => RED,
                Bus::Preview => GREEN,
                Bus::Input(n) if in_air(n) => RED,
                Bus::Input(n) if n == m.preview => GREEN,
                _ => GREY,
            };
            let (ex, ey) = (edge / w, edge / h);
            // Only the edges: what is under the picture costs as much as the picture.
            let (bx, by, bw, bh) = (x + ex / 2.0, y + ey / 2.0, tw - ex, th - ey);
            for rect in [[bx, by, bw, ey], [bx, by + bh - ey, bw, ey], [bx, by + ey, ex, bh - ey * 2.0], [bx + bw - ex, by + ey, ex, bh - ey * 2.0]] {
                quads.push(Quad { rect, color, picture: None, part: WHOLE, key: None });
            }
            let inner = [x + ex * 1.5, y + ey * 1.5, tw - ex * 3.0, th - ey * 3.0];
            // An empty one is already black.
            let picture = match bus {
                Bus::Input(n) => Some(&self.slots[n - 1]).filter(|s| s.lit).map(|s| s.picture.thumb()),
                _ => Some(&self.target(bus).bind),
            };
            if picture.is_some() {
                quads.push(Quad { rect: inner, color: [1.0; 4], picture, part: WHOLE, key: None });
            }
            let (label, lw, lh) = &self.labels[text];
            let (lw, lh) = ((*lw as f32 / w).min(inner[2] * 0.94), *lh as f32 / h);
            let pad = size * 0.4 / w;
            let (lx, ly) = (inner[0] + (inner[2] - lw) / 2.0, inner[1] + inner[3] - lh * 1.3);
            quads.push(Quad { rect: [lx - pad, ly, lw + pad * 2.0, lh], color: [0.0, 0.0, 0.0, 0.65], picture: None, part: WHOLE, key: None });
            quads.push(Quad { rect: [lx, ly, lw, lh], color: [1.0; 4], picture: Some(label), part: WHOLE, key: None });
        }
        self.gpu.paint(enc, &self.multiview.view, FORMAT, None, &quads);
    }

    fn start_shots(&mut self, enc: &mut wgpu::CommandEncoder, frame: u64) {
        if !self.shot_due(frame) {
            return;
        }
        let mut wanted: Vec<Bus> = self.clients.values().filter(|c| c.free()).filter_map(|c| c.view).collect();
        wanted.sort_by_key(Bus::to_string);
        wanted.dedup();
        for bus in wanted {
            let gpu = &self.gpu;
            let shot = self.shots.entry(bus).or_insert_with(|| Shot {
                target: gpu.target(VIEW.0, VIEW.1),
                buffer: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: (VIEW.0 * 4 * VIEW.1) as u64,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                ready: Arc::default(),
                busy: false,
            });
            if shot.busy {
                continue;
            }
            shot.busy = true;
            let (view, texture, buffer) = (shot.target.view.clone(), shot.target.texture.clone(), shot.buffer.clone());
            let quad = Quad { rect: [0.0, 0.0, 1.0, 1.0], color: [1.0; 4], picture: Some(&self.target(bus).bind), part: WHOLE, key: None };
            self.gpu.paint(enc, &view, FORMAT, None, &[quad]);
            // 960 × 4 bytes is already a multiple of 256, as the copy asks for.
            enc.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(VIEW.0 * 4), rows_per_image: None } },
                texture.size(),
            );
        }
    }

    /// Asks for the pictures just copied, and compresses the ones that have arrived.
    fn read_shots(&mut self) {
        let clients = &self.clients;
        self.shots.retain(|bus, s| s.busy || clients.values().any(|c| c.view == Some(*bus)));
        for (bus, shot) in &mut self.shots {
            if !shot.busy {
                continue;
            }
            if Arc::strong_count(&shot.ready) == 1 && lock(&shot.ready).is_none() {
                let ready = shot.ready.clone();
                shot.buffer.map_async(wgpu::MapMode::Read, .., move |r| *lock(&ready) = Some(r.is_ok()));
                continue;
            }
            let Some(ok) = lock(&shot.ready).take() else { continue };
            shot.busy = false;
            if !ok {
                continue;
            }
            let data = shot.buffer.get_mapped_range(..).map(|d| d.to_vec());
            shot.buffer.unmap();
            let Ok(data) = data else { continue };
            // Full: it cannot keep up, and this one is not missed.
            let _ = self.packer.try_send((*bus, data));
        }
    }

    /// Tells the clients what changed, and saves it.
    fn report(&mut self, frame: u64) {
        let passed = self.second.elapsed();
        if passed >= Duration::from_secs(1) {
            let ms = |d: Duration| (d.as_secs_f64() * 10_000.0).round() / 10.0;
            self.stats.fps = (self.made as f64 / passed.as_secs_f64() * 10.0).round() / 10.0;
            self.stats.frame_ms = ms(self.times.iter().sum::<Duration>() / self.times.len().max(1) as u32);
            self.stats.worst_ms = ms(self.times.iter().max().copied().unwrap_or_default());
            self.times.clear();
            let (recent, text) = self.losses.second(self.stats.lost, Instant::now());
            self.stats.lost_now = recent;
            if let Some(text) = text {
                let going = |t: &Option<Take>| t.as_ref().is_some_and(|t| !t.over());
                let doing: Vec<&str> = [(self.show.outputs.values().next().is_some(), "con salidas"), (going(&self.record), "grabando"), (going(&self.stream), "emitiendo"), (!self.casts.is_empty(), "enviando NDI")].into_iter().filter(|d| d.0).map(|d| d.1).collect();
                warn!("{text}{}{}", if doing.is_empty() { "" } else { "; " }, doing.join(", "));
            }
            self.made = 0;
            self.second = Instant::now();
            self.room = take::room(&self.record_dir()).unwrap_or_default();
            self.address = control::address();
            self.sources = self.finder.as_ref().map(Finder::sources).unwrap_or_default();
        }
        // What is over leaves its last state to be seen, but no longer needs the picture.
        if self.film.is_some() && [&self.record, &self.stream].into_iter().all(|t| t.as_ref().is_none_or(Take::over)) {
            self.film = None;
        }
        while let Ok((bus, text)) = self.pictures.try_recv() {
            self.clients.retain(|_, c| c.view != Some(bus) || !c.free() || c.send(text.clone()));
        }
        while let Ok((id, found)) = self.devices.1.try_recv() {
            self.tell(id, &found);
        }
        let every = (self.show.format.rate() / METER_FPS).round().max(1.0) as u64;
        if frame.is_multiple_of(every) && self.clients.values().any(|c| c.meters) {
            let mut channels = self.sound.levels();
            let master = channels.pop().unwrap_or_default();
            let text = line(&Event::Levels { channels, master });
            self.clients.retain(|_, c| !c.meters || !c.free() || c.send(text.clone()));
        }
        if !self.clients.is_empty() && frame.is_multiple_of(2) {
            let state = self.state();
            if self.last_state.as_ref() != Some(&state) {
                let text = line(&Event::State(Box::new(state.clone())));
                self.clients.retain(|_, c| c.send(text.clone()));
                self.last_state = Some(state);
            }
        }
        if self.dirty.is_some_and(|d| d.elapsed() > SAVE_AFTER) {
            self.dirty = None;
            let _ = self.saver.send(self.show.clone());
        }
    }

    fn state(&self) -> State {
        let m = &self.show.mixer;
        let mut outputs: Vec<OutputState> = self.monitors.iter().map(|o| OutputState { bus: self.show.outputs.get(&o.monitor).copied(), ..o.clone() }).collect();
        outputs.extend(decklink::cards().iter().filter(|c| c.output).map(|c| {
            let (monitor, Format { width, height, .. }) = (c.path(), self.show.format);
            let trouble = self.cards.iter().find(|s| s.path == monitor).and_then(Sending::trouble);
            OutputState { bus: self.show.outputs.get(&monitor).copied(), name: Some(c.name.clone()), monitor, width, height, hz: self.show.format.rate(), connected: true, trouble }
        }));
        // Assigned ones that are not connected now.
        for (monitor, bus) in &self.show.outputs {
            if !outputs.iter().any(|o| &o.monitor == monitor) {
                outputs.push(OutputState { monitor: monitor.clone(), width: 0, height: 0, hz: 0.0, connected: false, bus: Some(*bus), name: None, trouble: None });
            }
        }
        State {
            version: env!("CARGO_PKG_VERSION").into(),
            format: self.show.format,
            inputs: self
                .slots
                .iter()
                .zip(&self.show.inputs)
                .map(|(s, c)| {
                    let (signal, info) = s.input.status();
                    InputState { config: c.clone(), signal, info, pages: s.input.pages() }
                })
                .collect(),
            program: m.program,
            preview: m.preview,
            effect: m.effect,
            ms: m.ms,
            position: m.position,
            running: m.running,
            ftb: m.ftb,
            ftb_level: m.ftb_level,
            aux: m.aux.clone(),
            sent: m.sent,
            pips: m.pips.iter().map(Layer::state).collect(),
            titles: m.titles.state(),
            logo: m.logo.state(self.art.get(&caption::Slot::Logo).and_then(|a| a.trouble.clone())),
            memories: self
                .show
                .memories
                .iter()
                .map(|k| MemoryInfo {
                    name: k.name.clone(),
                    inputs: k.inputs.iter().filter(|i| i.source != Default::default()).count(),
                    titles: k.mixer.titles.list.len(),
                    program: k.inputs.get(k.mixer.program - 1).map(|i| i.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| t!("Entrada {}", "Input {}", k.mixer.program)),
                })
                .collect(),
            remote: RemoteState {
                open: self.control.open(),
                fixed: self.control.fixed(),
                password: self.show.remote.lock.is_some(),
                address: self.address.clone(),
                clients: self.clients.values().filter(|c| !c.local()).count(),
            },
            outputs,
            ndi: self.finder.is_some().then(|| self.sources.clone()),
            ndi_outputs: self.show.ndi.clone(),
            record: self.record.as_ref().map(Take::state).unwrap_or_default(),
            record_config: self.show.record.clone(),
            record_dir: self.record_dir().display().to_string(),
            record_room: self.room,
            stream: self.stream.as_ref().map(Take::state).unwrap_or_default(),
            stream_server: self.show.stream.server.clone(),
            stream_key: !self.show.stream.key.is_empty(),
            stream_kbps: self.show.stream.kbps,
            audio: self.show.audio.clone(),
            audio_trouble: self.sound.trouble(),
            stats: self.stats.clone(),
        }
    }

    fn tell(&mut self, id: u64, event: &Event) {
        if self.clients.get(&id).is_some_and(|c| !c.tell(event)) {
            self.clients.remove(&id);
        }
    }

    fn message(&mut self, msg: Msg) {
        match msg {
            // Changed while it was coming in.
            Msg::Join(_, client) if !client.local() && client.pass != self.show.remote.lock => {}
            Msg::Join(id, client) => {
                self.clients.insert(id, client);
                let state = self.state();
                self.tell(id, &Event::State(Box::new(state)));
            }
            Msg::Leave(id) => {
                self.clients.remove(&id);
            }
            Msg::Monitors(m) => self.monitors = m,
            Msg::Closed(monitor) => {
                if self.show.outputs.remove(&monitor).is_some() {
                    self.dirty.get_or_insert_with(Instant::now);
                    (self.outputs)(self.show.outputs.clone());
                }
                // Nothing left to see and nobody at the controls: it would go on unnoticed.
                self.over = self.clients.is_empty() && self.show.outputs.is_empty() && self.show.ndi.is_empty() && self.film.is_none();
            }
            Msg::Remote(id, open, lock) => {
                if let Err(message) = self.set_remote(id, open, lock) {
                    self.tell(id, &Event::Error { message });
                }
            }
            Msg::Bad(id, message) => self.tell(id, &Event::Error { message }),
            Msg::Order(id, order) => {
                let before = self.show.clone();
                if let Err(message) = self.order(id, order) {
                    self.tell(id, &Event::Error { message });
                }
                // The position of the lever is not saved.
                let kept = |s: &Show| Show { mixer: s.mixer.kept(), ..s.clone() };
                if kept(&before) != kept(&self.show) {
                    self.dirty.get_or_insert_with(Instant::now);
                }
            }
            Msg::Quit => {}
        }
    }

    fn order(&mut self, id: u64, order: Command) -> Result<(), String> {
        let m = &mut self.show.mixer;
        match order {
            Command::Cut => m.cut(),
            Command::Auto => m.auto(),
            Command::Program { input } => m.set_program(input)?,
            Command::Preview { input } => m.set_preview(input)?,
            Command::Transition { effect, ms } => {
                m.effect = effect;
                m.ms = ms.min(MAX_MS);
            }
            Command::Tbar { position } => m.tbar(position)?,
            Command::Ftb => m.ftb = !m.ftb,
            Command::Aux { aux, source } => m.set_aux(aux, source)?,
            Command::SendAux { aux } => m.send_aux(aux)?,
            Command::Pip { pip, on } => m.pip(pip)?.put(on)?,
            Command::PipPreview { pip, on } => m.pip(pip)?.look(on)?,
            Command::SwapPip { pip } => m.swap_pip(pip)?,
            Command::RemovePip { pip } => m.remove_pip(pip)?,
            Command::SetPip { pip, config } => m.pip(pip)?.set(config),
            Command::Title { title } => m.titles.put(title)?,
            Command::TitlePreview { title } => m.titles.look(title)?,
            Command::SetTitles { list } => m.titles.set(list)?,
            Command::SetTitleStyle { mut style } => {
                style.repair();
                m.titles.style = style;
            }
            Command::Logo { on } => {
                if on && m.logo.config.path.is_none() {
                    return Err(tr("falta elegir la imagen del logotipo", "the logo image has not been chosen").into());
                }
                (m.logo.on, m.logo.preview) = (on, false);
            }
            Command::LogoPreview { on } => m.logo.preview = on,
            Command::SetLogo { mut config } => {
                config.repair();
                m.logo.config = config;
            }
            Command::SetInput { input, name, source } => {
                if !(1..=INPUTS).contains(&input) {
                    return Err(t!("no existe la entrada {input}", "there is no input {input}"));
                }
                self.set_input(input - 1, InputConfig { name: name.chars().take(NAME_CHARS).collect(), source });
            }
            Command::SetPage { input, page } => self.turn(input, |_| page as i64)?,
            Command::TurnPage { input, by } => self.turn(input, |now| now as i64 + by as i64)?,
            Command::SaveMemory { memory, name } => {
                let i = memory.map(|n| self.memory(n)).transpose()?;
                if i.is_none() && self.show.memories.len() >= MEMORIES {
                    return Err(t!("caben {MEMORIES} presets como mucho", "there is room for {MEMORIES} presets at most"));
                }
                let name = match (tidy(&name), i) {
                    (n, _) if !n.is_empty() => n,
                    (_, Some(i)) => self.show.memories[i].name.clone(),
                    _ => format!("Preset {}", self.show.memories.len() + 1),
                };
                let new = Arc::new(Memory { name, inputs: self.show.inputs.clone(), audio: self.show.audio.clone(), mixer: self.show.mixer.kept() });
                match i {
                    Some(i) => self.show.memories[i] = new,
                    None => self.show.memories.push(new),
                }
            }
            Command::LoadMemory { memory, scene } => {
                let kept = self.show.memories[self.memory(memory)?].clone();
                // Before touching anything: all of it or nothing.
                self.show.mixer.idle()?;
                if !scene {
                    // Where the sound goes belongs to the place, not to the event.
                    self.set_sound(Audio { outputs: self.show.audio.outputs.clone(), ..kept.audio.clone() })?;
                    for (i, config) in kept.inputs.iter().enumerate() {
                        self.set_input(i, config.clone());
                    }
                }
                self.show.mixer.load(&kept.mixer, scene)?;
            }
            Command::RenameMemory { memory, name } => {
                let i = self.memory(memory)?;
                let name = tidy(&name);
                if name.is_empty() {
                    return Err(tr("el preset necesita un nombre", "the preset needs a name").into());
                }
                Arc::make_mut(&mut self.show.memories[i]).name = name;
            }
            Command::DeleteMemory { memory } => {
                let i = self.memory(memory)?;
                self.show.memories.remove(i);
            }
            Command::SetOutput { monitor, bus } => {
                match bus {
                    Some(b) => self.show.outputs.insert(monitor, b),
                    None => self.show.outputs.remove(&monitor),
                };
                self.cast();
                (self.outputs)(self.show.outputs.clone());
            }
            Command::SetNdi { bus, on } => {
                if on && self.finder.is_none() {
                    return Err(tr("este equipo no tiene la librería de NDI", "this computer does not have the NDI library").into());
                }
                self.show.ndi.retain(|b| *b != bus);
                if on {
                    self.show.ndi.push(bus);
                }
                self.cast();
            }
            Command::SetAudio { channel, audio } => {
                let mut new = self.show.audio.clone();
                *channel.checked_sub(1).and_then(|i| new.channels.get_mut(i)).ok_or_else(|| t!("no existe el canal de sonido {channel}", "there is no sound channel {channel}"))? = audio;
                self.set_sound(new)?;
            }
            Command::Master { gain_db, mute } => {
                self.set_sound(Audio { master_db: gain_db, mute, ..self.show.audio.clone() })?;
            }
            Command::SetSoundOutput { device, on } => {
                let mut new = self.show.audio.clone();
                new.outputs.retain(|d| *d != device);
                if on {
                    new.outputs.push(device);
                }
                self.set_sound(new)?;
            }
            Command::Meters { on } => {
                if let Some(c) = self.clients.get_mut(&id) {
                    c.meters = on;
                }
            }
            Command::Record { on } => {
                let to = Where::File(self.record_dir(), self.show.record.mbps);
                let mut take = self.record.take();
                let done = self.roll(&mut take, on, to);
                self.record = take;
                done?;
            }
            Command::Stream { on } => {
                let s = &self.show.stream;
                if on && s.server.is_empty() {
                    return Err(tr("falta la dirección del servidor de emisión", "the streaming server's address is missing").into());
                }
                let to = Where::Net(s.url(), s.key.clone(), s.kbps);
                let mut take = self.stream.take();
                let done = self.roll(&mut take, on, to);
                self.stream = take;
                done?;
            }
            Command::SetRecording { config } => {
                let dir = config.dir.map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
                if dir.as_ref().is_some_and(|d| !d.starts_with('/')) {
                    return Err(tr("la carpeta tiene que ir con la ruta completa", "the folder has to be a full path").into());
                }
                // Only when it changes: with the folder gone, the quality can still be set.
                if let Some(d) = dir.as_ref().filter(|d| Some(*d) != self.show.record.dir.as_ref()) {
                    take::writable(d.as_ref())?;
                }
                self.show.record = RecordConfig { dir, mbps: config.mbps.min(200) };
                self.room = take::room(&self.record_dir()).unwrap_or_default();
            }
            Command::SetStream { server, key, kbps } => {
                let s = &mut self.show.stream;
                (s.server, s.kbps) = (server.trim().into(), kbps.clamp(500, 50_000));
                if let Some(key) = key {
                    s.key = key.trim().into();
                }
            }
            Command::SetFormat { format } => {
                if format != self.show.format && self.film.is_some() {
                    return Err(tr("no se puede cambiar el formato mientras se graba o se emite", "the format cannot be changed while recording or streaming").into());
                }
                if !format.valid() {
                    return Err(tr("formato no válido", "invalid format").into());
                }
                if format != self.show.format {
                    self.show.format = format;
                    self.rebuild();
                }
            }
            Command::Scan => {
                let tx = self.devices.0.clone();
                std::thread::spawn(move || {
                    // First, the cards: they are what the mixer is for, and not a webcam.
                    let cards = decklink::cards().iter().filter(|c| c.input).map(|c| {
                        let how = if c.detects { tr("Detecta sola la señal que recibe", "Detects the incoming signal by itself") } else { tr("Solo recibe el formato de la mesa", "Only receives the mixer's format") };
                        Device { name: c.name.clone(), path: c.path(), formats: vec![how.into()] }
                    });
                    let found = cards.chain(pixelswitch_hw::probe_capture().into_iter().filter_map(|d| Some(Device { name: d.name, path: d.path?, formats: d.formats }))).collect();
                    let (sound_inputs, sound_outputs) = crate::sound::devices();
                    let _ = tx.send((id, Event::Devices { devices: found, sound_inputs, sound_outputs }));
                });
            }
            Command::Browse { dir } => {
                self.thumbs.forget();
                let tx = self.devices.0.clone();
                std::thread::spawn(move || {
                    let _ = tx.send((id, files::browse(dir)));
                });
            }
            Command::Thumb { path } => self.thumbs.ask(id, path),
            // It is only heard from those who have not come in.
            Command::Login { .. } | Command::SetRemote { .. } => {}
            Command::Language { english } => {
                if self.clients.get(&id).is_some_and(Client::local) {
                    pixelswitch_proto::idioma::set_english(english);
                }
            }
            Command::Quit => return Err(tr("el motor solo se apaga desde su propio equipo", "the engine can only be turned off from its own computer").into()),
            Command::View { bus } => {
                if let Some(c) = self.clients.get_mut(&id) {
                    c.view = bus;
                }
            }
        }
        Ok(())
    }

    fn set_remote(&mut self, id: u64, open: bool, lock: Option<Lock>) -> Result<(), String> {
        if !self.clients.get(&id).is_some_and(Client::local) {
            return Err(tr("el control por red solo se cambia desde el propio equipo de la mesa", "network control can only be changed from the mixer's own computer").into());
        }
        let new = Remote { open, lock: lock.or_else(|| self.show.remote.lock.clone()) };
        if open && new.lock.is_none() {
            return Err(tr("para abrir el control a la red hace falta una contraseña", "a password is needed to open the control to the network").into());
        }
        self.control.set(&new)?;
        // With the password before this one, or with the door closed, nobody stays.
        let stay = self.control.open().then(|| new.lock.clone()).flatten();
        self.clients.retain(|_, c| c.local() || c.pass == stay);
        if new != self.show.remote {
            self.show.remote = new;
            self.dirty.get_or_insert_with(Instant::now);
        }
        Ok(())
    }

    /// Its place, from its number.
    fn memory(&self, n: usize) -> Result<usize, String> {
        n.checked_sub(1).filter(|i| *i < self.show.memories.len()).ok_or_else(|| t!("no existe el preset {n}", "there is no preset {n}"))
    }

    /// To another page of a PDF: `to` says which, from the one it is at.
    fn turn(&mut self, input: Option<usize>, to: impl Fn(usize) -> i64) -> Result<(), String> {
        let n = input.or_else(|| self.state().document()).ok_or(tr("ninguna entrada es un PDF", "no input is a PDF"))?;
        let i = n.checked_sub(1).filter(|i| *i < self.slots.len()).ok_or_else(|| t!("no existe la entrada {n}", "there is no input {n}"))?;
        let mut config = self.show.inputs[i].clone();
        let Kind::Pdf { page, .. } = &mut config.source else { return Err(t!("la entrada {n} no es un PDF", "input {n} is not a PDF")) };
        let pages = self.slots[i].input.pages();
        if pages == 0 {
            return Err(tr("el PDF todavía no está abierto", "the PDF is not open yet").into());
        }
        // The one there was may have had more.
        *page = to((*page).clamp(1, pages)).clamp(1, pages as i64) as usize;
        self.set_input(i, config);
        Ok(())
    }

    fn set_input(&mut self, i: usize, new: InputConfig) {
        let (config, slot) = (&mut self.show.inputs[i], &mut self.slots[i]);
        // Only the name or the page changes: the picture is not interrupted.
        if config.source.same(&new.source) {
            if let Kind::Pdf { page, .. } = new.source {
                slot.input.turn(page);
            }
        } else {
            let before = std::mem::replace(&mut slot.input, Input::idle());
            slot.input = Input::start(&self.gpu, new.source.clone(), self.show.format, self.sound.feed(i), Some(before));
        }
        *config = new;
    }

    fn record_dir(&self) -> PathBuf {
        self.show.record.dir.as_ref().map_or_else(take::default_dir, PathBuf::from)
    }

    fn roll(&mut self, take: &mut Option<Take>, on: bool, to: Where) -> Result<(), String> {
        match (take.as_ref().filter(|t| !t.over()), on) {
            (Some(t), false) => t.stop(),
            (Some(t), true) if t.state().finishing => return Err(tr("la anterior todavía se está cerrando", "the previous one is still closing").into()),
            (None, true) => {
                let film = self.film.get_or_insert_with(|| Film::start(&self.gpu, &self.program, self.show.format));
                *take = Some(Take::start(to, self.show.format, film.reel(), self.sound.tap()));
            }
            _ => {}
        }
        Ok(())
    }

    fn set_sound(&mut self, mut new: Audio) -> Result<(), String> {
        show::repair(&mut new);
        if howls(&new) {
            return Err(tr("ese canal escucha la propia salida de la mesa: se acoplaría", "that channel listens to the mixer's own output: it would feed back").into());
        }
        self.sound.set(&new);
        self.show.audio = new;
        Ok(())
    }

    /// Everything again for a new format.
    fn rebuild(&mut self) {
        let Format { width, height, .. } = self.show.format;
        self.program = self.gpu.target(width, height);
        self.ahead = self.gpu.target(width, height);
        self.multiview = self.gpu.target(width, height);
        self.casts.clear();
        self.cards.clear();
        self.cast();
        self.mix = Mix::new(&self.gpu);
        self.labels.clear();
        let before = std::mem::take(&mut self.slots);
        self.slots = before
            .into_iter()
            .zip(&self.show.inputs)
            .enumerate()
            .map(|(n, (s, c))| Slot { input: Input::start(&self.gpu, c.source.clone(), self.show.format, self.sound.feed(n), Some(s.input)), picture: Picture::new(&self.gpu, width, height), lit: false })
            .collect();
    }
}

/// A name in one line.
fn tidy(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(NAME_CHARS).collect()
}

/// When frame number `n` is due.
fn period(format: Format, n: u64) -> Duration {
    Duration::from_nanos((n as u128 * 1_000_000_000 * format.fps.1 as u128 / format.fps.0 as u128) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn losses_are_told() {
        let (mut l, t) = (Losses::default(), Instant::now());
        let at = |s: u64| t + Duration::from_secs(s);
        let ms = Duration::from_millis;
        assert_eq!(l.second(0, at(0)), (0, None));
        l.frame(ms(56), &[("gpu", ms(0)), ("entradas", ms(50))]);
        let (recent, text) = l.second(3, at(1));
        assert_eq!((recent, text.as_deref()), (3, Some("3 fotogramas perdidos (3 en total); el más lento, 56ms (entradas 50ms)")));
        // Not every second, but none is forgotten.
        assert_eq!(l.second(5, at(2)), (5, None));
        assert!(l.second(5, at(12)).1.is_some_and(|t| t.starts_with("2 fotogramas perdidos (5 en total)")));
        assert_eq!(l.second(5, at(30)), (5, None));
        assert_eq!(l.second(5, at(100)).0, 0);
    }

    #[test]
    fn exact_pace() {
        let ntsc = Format { fps: (60_000, 1001), ..Default::default() };
        assert_eq!(period(ntsc, 60_000), Duration::from_secs(1001));
        assert_eq!(period(Format::default(), 50 * 3600 * 24 * 365), Duration::from_secs(3600 * 24 * 365));
    }
}
