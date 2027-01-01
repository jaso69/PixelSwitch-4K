//! Real buttons and faders: Stream Deck and MIDI. They belong to the computer they are
//! plugged into, which may not be the engine's. In a thread of its own, because an
//! interface that is minimised does not draw, and the buttons have to go on.

mod deck;
mod midi;
pub mod page;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{AUXES, AudioChannel, AudioMode, CHANNELS, Command, Effect, INPUTS, Kind, PIPS, Signal, State};
use serde::{Deserialize, Serialize};

use crate::sound::{level_at, place};
pub use midi::MidiKey;

/// To begin or end a recording or a broadcast: not with a touch in passing.
const HOLD: Duration = Duration::from_secs(1);
/// What a control was told is still on its way back.
const FRESH: Duration = Duration::from_millis(500);
/// Levels are sent this often at most.
const PACE: Duration = Duration::from_millis(20);
/// How near a fader has to pass to catch the level.
const NEAR: f32 = 0.03;

const DARK: [u8; 3] = [26, 36, 52];
const DIM: [u8; 3] = [10, 13, 19];
const RED: [u8; 3] = [205, 35, 35];
const GREEN: [u8; 3] = [22, 145, 65];
const BLUE: [u8; 3] = [30, 92, 128];

/// What a button or a fader does. Numbers from 1, as on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Nothing,
    /// The next keys of a Stream Deck.
    Page,
    Preview(usize),
    Program(usize),
    Aux(usize),
    Cut,
    Auto,
    Tbar,
    Ftb,
    Effect(Effect),
    Pip(usize),
    PipPreview(usize),
    /// Changes places with the program.
    PipSwap(usize),
    TitleAir,
    TitlePrevious,
    TitleNext,
    /// Of the PDF that is seen (`State::document`).
    PdfPrevious,
    PdfNext,
    Logo,
    Scene(usize),
    Record,
    Stream,
    Gain(usize),
    Mute(usize),
    Master,
    MuteAll,
}

impl Action {
    /// All, in the order they are offered.
    pub fn all() -> Vec<Action> {
        use Action::*;
        let mut a = vec![Nothing, Page, Cut, Auto, Tbar, Ftb];
        a.extend((1..=INPUTS).map(Preview));
        a.extend((1..=INPUTS).map(Program));
        a.extend((1..=AUXES).map(Aux));
        a.extend(pixelswitch_proto::Effect::ALL.map(Effect));
        a.extend((1..=PIPS).flat_map(|n| [Pip(n), PipSwap(n), PipPreview(n)]));
        a.extend([TitleAir, TitlePrevious, TitleNext, PdfPrevious, PdfNext, Logo]);
        a.extend((1..=20).map(Scene));
        a.extend([Record, Stream, Master, MuteAll]);
        a.extend((1..=CHANNELS).flat_map(|n| [Gain(n), Mute(n)]));
        a
    }

    pub fn label(self) -> String {
        match self {
            Action::Nothing => tr("Nada", "Nothing").into(),
            Action::Page => tr("Más teclas", "More keys").into(),
            Action::Preview(n) => t!("Previo: entrada {n}", "Preview: input {n}"),
            Action::Program(n) => t!("Programa: entrada {n}", "Program: input {n}"),
            Action::Aux(n) => t!("Enviar AUX {n}", "Send AUX {n}"),
            Action::Cut => "CUT".into(),
            Action::Auto => "AUTO".into(),
            Action::Tbar => tr("Palanca de transición", "T-bar").into(),
            Action::Ftb => tr("Fundido a negro", "Fade to black").into(),
            Action::Effect(e) => t!("Transición: {}", "Transition: {}", e.label()),
            Action::Pip(n) => t!("PiP {n} al aire", "PiP {n} on air"),
            Action::PipPreview(n) => t!("PiP {n} en previo", "PiP {n} in preview"),
            Action::PipSwap(n) => t!("PiP {n}: invertir con programa", "PiP {n}: swap with program"),
            Action::TitleAir => tr("Rótulo al aire", "Title on air").into(),
            Action::TitlePrevious => tr("Rótulo anterior", "Previous title").into(),
            Action::TitleNext => tr("Rótulo siguiente", "Next title").into(),
            Action::PdfPrevious => tr("PDF: página anterior", "PDF: previous page").into(),
            Action::PdfNext => tr("PDF: página siguiente", "PDF: next page").into(),
            Action::Logo => tr("Logotipo", "Logo").into(),
            Action::Scene(n) => format!("Preset {n}"),
            Action::Record => tr("Grabar (mantener 1 s)", "Record (hold 1 s)").into(),
            Action::Stream => tr("Emitir (mantener 1 s)", "Stream (hold 1 s)").into(),
            Action::Gain(n) => t!("Volumen: {}", "Volume: {}", channel_name(n)),
            Action::Mute(n) => t!("Silencio: {}", "Mute: {}", channel_name(n)),
            Action::Master => tr("Volumen general", "Main volume").into(),
            Action::MuteAll => tr("Silencio general", "Main mute").into(),
        }
    }

    /// It goes from 0 to 1, instead of being pressed.
    pub fn slides(self) -> bool {
        matches!(self, Action::Tbar | Action::Gain(_) | Action::Master)
    }

    fn hold(self) -> bool {
        matches!(self, Action::Record | Action::Stream)
    }
}

fn channel_name(n: usize) -> String {
    if n <= INPUTS { t!("entrada {n}", "input {n}") } else { format!("extra {}", n - INPUTS) }
}

/// The keys of a Stream Deck as it comes, by pages.
pub fn layout(cols: usize, rows: usize) -> Vec<Vec<Action>> {
    use Action::*;
    let n = cols * rows;
    let seq = |f: fn(usize) -> Action, a: usize, b: usize| (a..=b).map(f).collect::<Vec<_>>();
    if n <= 3 {
        return vec![vec![Auto, Cut, Ftb][..n].to_vec()];
    }
    if (cols, rows) == (8, 4) {
        return vec![
            [seq(Program, 1, 8), seq(Preview, 1, 8), vec![Cut, Auto, Ftb, Pip(1), Pip(2), TitleAir, TitleNext, Logo], seq(Scene, 1, 5), vec![Record, Stream, Page]].concat(),
            [seq(Scene, 6, 20), vec![TitlePrevious], pixelswitch_proto::Effect::ALL.map(Effect).to_vec(), vec![PipPreview(1), PipPreview(2), MuteAll], seq(Mute, 1, 7), vec![Page]].concat(),
        ];
    }
    if (cols, rows) == (5, 3) {
        return vec![
            [seq(Preview, 1, 8), vec![Cut, Auto, Ftb, Pip(1), Pip(2), TitleAir, Page]].concat(),
            [seq(Program, 1, 8), vec![TitlePrevious, TitleNext, Logo, MuteAll, Record, Stream, Page]].concat(),
            [seq(Scene, 1, 10), vec![PipPreview(1), PipPreview(2), Effect(pixelswitch_proto::Effect::Mix), Effect(pixelswitch_proto::Effect::Dip), Page]].concat(),
        ];
    }
    if (cols, rows) == (4, 2) {
        return vec![
            [seq(Preview, 1, 4), vec![Cut, Auto, Ftb, Page]].concat(),
            [seq(Preview, 5, 8), vec![Pip(1), Pip(2), Logo, Page]].concat(),
            [seq(Scene, 1, 4), vec![TitlePrevious, TitleAir, TitleNext, Page]].concat(),
            [seq(Program, 1, 4), vec![MuteAll, Record, Stream, Page]].concat(),
        ];
    }
    // Any other: what is used most first, with the way on in the last key.
    let all = [seq(Preview, 1, 4), vec![Cut, Auto], seq(Preview, 5, 8), vec![Ftb, Pip(1), Pip(2), TitleAir, TitlePrevious, TitleNext, Logo], seq(Scene, 1, 8), seq(Program, 1, 8), vec![MuteAll, Record, Stream]].concat();
    all.chunks(n - 1).map(|c| [c.to_vec(), vec![Nothing; n - 1 - c.len()], vec![Page]].concat()).collect()
}

/// What the dials of a Stream Deck Plus move, and what they do when pressed.
fn dial(i: usize) -> (Action, Action) {
    if i == 0 { (Action::Master, Action::MuteAll) } else { (Action::Gain(i), Action::Mute(i)) }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bind {
    /// The device's name, without its number of today.
    pub port: String,
    pub key: MidiKey,
    pub action: Action,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// What has been changed in each Stream Deck: by its serial, and «page/key» from 1.
    pub decks: BTreeMap<String, BTreeMap<String, Action>>,
    pub midi: Vec<Bind>,
}

impl Config {
    fn key(&self, serial: &str, page: usize, key: usize) -> Option<Action> {
        self.decks.get(serial)?.get(&format!("{}/{}", page + 1, key + 1)).copied()
    }
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("pixelswitch/mandos.json"))
}

fn load() -> anyhow::Result<Config> {
    let path = config_path().context(tr("no hay carpeta personal", "there is no home folder"))?;
    match std::fs::read(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.into()),
        Ok(t) => serde_json::from_slice(&t).or_else(|e| {
            // Set aside: saving would lose it.
            std::fs::rename(&path, path.with_extension("json.roto"))?;
            Err(e).with_context(|| t!("{} no se entiende: apartado como mandos.json.roto", "{} cannot be understood: set aside as mandos.json.roto", path.display()))
        }),
    }
}

fn save(c: &Config) -> anyhow::Result<()> {
    let path = config_path().context(tr("no hay carpeta personal", "there is no home folder"))?;
    std::fs::create_dir_all(path.parent().context(tr("sin carpeta", "no folder"))?)?;
    let new = path.with_extension("json.nuevo");
    std::fs::write(&new, serde_json::to_vec_pretty(c)?)?;
    std::fs::rename(new, path)?;
    Ok(())
}

/// What a key shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Face {
    pub top: String,
    pub bottom: String,
    pub fill: [u8; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeckInfo {
    pub serial: String,
    pub name: String,
    pub cols: usize,
    pub rows: usize,
    pub dials: usize,
}

/// For the interface.
#[derive(Default)]
pub struct Status {
    pub decks: Vec<DeckView>,
    pub ports: Vec<String>,
    pub config: Config,
    pub trouble: Option<String>,
    /// Another PixelSwitch on this computer has them.
    pub busy: bool,
    /// The next thing touched is not done, but told here.
    pub learning: bool,
    pub learned: Option<(String, MidiKey)>,
}

#[derive(Clone)]
pub struct DeckView {
    pub info: DeckInfo,
    pub page: usize,
    pub actions: Vec<Vec<Action>>,
    pub faces: Vec<Face>,
}

pub enum In {
    State(Box<State>),
    Gone,
    Config(Config),
    Trouble(String),
    DeckIn(DeckInfo, Sender<deck::Show>),
    DeckOut(String),
    Deck(String, deck::Touch),
    Ports(Vec<String>),
    /// 0 to 1.
    Midi(String, MidiKey, f32),
}

/// The lever goes back and forth: which end is the start now. None: it has not been at an
/// end yet, and to believe it would be a jump on air.
#[derive(Default)]
struct Lever {
    up: Option<bool>,
    sent: f32,
}

impl Lever {
    fn to(&mut self, v: f32) -> Option<f32> {
        let Some(up) = self.up else {
            self.up = if v <= 0.02 { Some(false) } else if v >= 0.98 { Some(true) } else { None };
            return None;
        };
        let p = if up { 1.0 - v } else { v };
        let p = if p < 0.005 { 0.0 } else if p > 0.995 { 1.0 } else { p };
        if p == self.sent {
            return None;
        }
        self.sent = p;
        if p == 1.0 {
            // Program and preview swap: this end is now the start.
            (self.up, self.sent) = (Some(!up), 0.0);
        }
        Some(p)
    }

    fn place(&self, position: f32) -> f32 {
        if self.up == Some(true) { 1.0 - position } else { position }
    }
}

/// Where a fader was, and what it was last heeded for.
#[derive(Default)]
struct Pick {
    last: Option<f32>,
    sent: Option<(f32, Instant)>,
}

type Order = Box<dyn Fn(&Command) + Send>;

/// What the controls do: without any device.
struct Hub {
    order: Order,
    state: Option<Box<State>>,
    /// The title chosen with the buttons, from 0.
    title: usize,
    lever: Lever,
    picks: HashMap<String, Pick>,
    held: HashMap<String, (Action, Instant)>,
    /// Levels still to be sent.
    waiting: HashMap<Action, f32>,
    /// How each channel was before silencing it.
    before: HashMap<usize, AudioMode>,
}

impl Hub {
    fn new(order: Order) -> Hub {
        Hub { order, state: None, title: 0, lever: Lever::default(), picks: HashMap::new(), held: HashMap::new(), waiting: HashMap::new(), before: HashMap::new() }
    }

    /// `control`: which one it is, whatever it is.
    fn press(&mut self, control: &str, action: Action, down: bool) {
        if !down {
            self.held.remove(control);
        } else if action.hold() {
            self.held.entry(control.into()).or_insert((action, Instant::now()));
        } else {
            self.act(action);
        }
    }

    fn act(&mut self, action: Action) {
        let Some(s) = &self.state else { return };
        let titles = s.titles.list.len();
        let order = match action {
            Action::Nothing | Action::Page | Action::Tbar | Action::Gain(_) | Action::Master => return,
            Action::Preview(input) => Command::Preview { input },
            Action::Program(input) => Command::Program { input },
            Action::Aux(aux) => Command::SendAux { aux },
            Action::Cut => Command::Cut,
            Action::Auto => Command::Auto,
            Action::Ftb => Command::Ftb,
            Action::Effect(effect) => Command::Transition { effect, ms: s.ms },
            Action::Pip(pip) => Command::Pip { pip, on: !s.pips.get(pip.wrapping_sub(1)).is_some_and(|p| p.on) },
            Action::PipPreview(pip) => Command::PipPreview { pip, on: !s.pips.get(pip.wrapping_sub(1)).is_some_and(|p| p.preview) },
            Action::PipSwap(pip) => Command::SwapPip { pip },
            Action::TitleAir => {
                let Some(t) = s.titles.list.get(self.title) else { return };
                Command::Title { title: (s.titles.air.as_ref() != Some(t)).then_some(self.title + 1) }
            }
            Action::TitlePrevious | Action::TitleNext => {
                if titles > 0 {
                    self.title = (self.title + if action == Action::TitleNext { 1 } else { titles - 1 }) % titles;
                }
                return;
            }
            Action::PdfPrevious | Action::PdfNext => {
                if s.document().is_none() {
                    return;
                }
                Command::TurnPage { input: None, by: if action == Action::PdfNext { 1 } else { -1 } }
            }
            Action::Logo => Command::Logo { on: !s.logo.on },
            Action::Scene(memory) => {
                if memory > s.memories.len() {
                    return;
                }
                Command::LoadMemory { memory, scene: true }
            }
            Action::Record => Command::Record { on: !s.record.on },
            Action::Stream => Command::Stream { on: !s.stream.on },
            Action::Mute(n) => {
                let Some(c) = s.audio.channels.get(n.wrapping_sub(1)) else { return };
                let mode = if c.mode == AudioMode::Off {
                    self.before.remove(&n).unwrap_or_default()
                } else {
                    self.before.insert(n, c.mode);
                    AudioMode::Off
                };
                Command::SetAudio { channel: n, audio: AudioChannel { mode, ..c.clone() } }
            }
            Action::MuteAll => Command::Master { gain_db: s.audio.master_db, mute: !s.audio.mute },
        };
        (self.order)(&order);
    }

    /// Where it is now, 0 to 1; None: it has no place.
    fn value(&self, action: Action) -> Option<f32> {
        let s = self.state.as_ref()?;
        match action {
            Action::Tbar => Some(self.lever.place(s.position)),
            Action::Gain(n) => s.audio.channels.get(n.wrapping_sub(1)).map(|c| place(c.gain_db)),
            Action::Master => Some(place(s.audio.master_db)),
            _ => None,
        }
    }

    /// A fader. The sound does not jump to where it is: it is heeded once it passes by
    /// the level there is.
    fn slide(&mut self, control: &str, action: Action, v: f32) {
        let Some(now) = self.value(action) else { return };
        if action == Action::Tbar {
            if let Some(position) = self.lever.to(v) {
                if position == 1.0 {
                    self.waiting.remove(&action);
                    (self.order)(&Command::Tbar { position });
                } else {
                    self.waiting.insert(action, position);
                }
            }
            return;
        }
        let p = self.picks.entry(control.into()).or_default();
        let follows = p.sent.is_some_and(|(sent, at)| (sent - now).abs() < NEAR || at.elapsed() < FRESH);
        let passes = p.last.is_some_and(|l| (l - now) * (v - now) <= 0.0);
        let caught = follows || passes || (v - now).abs() < NEAR;
        p.last = Some(v);
        p.sent = caught.then(|| (v, Instant::now()));
        if caught {
            self.waiting.insert(action, v);
        }
    }

    /// A dial without ends.
    fn turn(&mut self, action: Action, steps: i8) {
        let from = self.waiting.get(&action).copied().or_else(|| self.value(action));
        if let Some(v) = from.filter(|_| action != Action::Tbar) {
            self.waiting.insert(action, (v + steps as f32 * 0.015).clamp(0.0, 1.0));
        }
    }

    /// What was waiting for its time.
    fn tick(&mut self) {
        let done: Vec<_> = self.held.iter().filter(|(_, h)| h.1.elapsed() >= HOLD).map(|(c, h)| (c.clone(), h.0)).collect();
        for (control, action) in done {
            // Still down: not again until it is let go.
            self.held.insert(control, (Action::Nothing, Instant::now()));
            self.act(action);
        }
        let Some(s) = &self.state else {
            self.waiting.clear();
            return;
        };
        for (action, v) in self.waiting.drain() {
            (self.order)(&match action {
                Action::Tbar => Command::Tbar { position: v },
                Action::Master => Command::Master { gain_db: level_at(v), mute: s.audio.mute },
                Action::Gain(n) => {
                    let Some(c) = s.audio.channels.get(n.wrapping_sub(1)) else { continue };
                    Command::SetAudio { channel: n, audio: AudioChannel { gain_db: level_at(v), ..c.clone() } }
                }
                _ => continue,
            });
        }
    }

    /// It is lit, on a device with just a light.
    fn lit(&self, action: Action) -> bool {
        let f = self.face(action);
        f.fill == RED || f.fill == GREEN || f.fill == BLUE
    }

    fn face(&self, action: Action) -> Face {
        let face = |top: &str, bottom: &str, fill: [u8; 3]| Face { top: top.into(), bottom: bottom.into(), fill };
        if action == Action::Nothing {
            return face("", "", [0; 3]);
        }
        let Some(s) = &self.state else { return face("", "", DIM) };
        let when = |on: bool, color| if on { color } else { DARK };
        match action {
            Action::Nothing => Face::default(),
            Action::Page => face(tr("Más", "More"), "", BLUE.map(|v| v / 2)),
            Action::Preview(n) | Action::Program(n) => {
                let Some(i) = s.inputs.get(n.wrapping_sub(1)) else { return face("", "", DIM) };
                let name = if i.signal == Signal::Lost { tr("SIN SEÑAL", "NO SIGNAL") } else { &i.config.name };
                let (on, color) = if matches!(action, Action::Program(_)) { (s.program == n, RED) } else { (s.preview == n, if s.position > 0.0 { RED } else { GREEN }) };
                let empty = i.config.source == Kind::None;
                face(&n.to_string(), if name.is_empty() && !empty { tr("Entrada", "Input") } else { name }, if on { color } else if empty { DIM } else { DARK })
            }
            Action::Aux(n) => s.aux.get(n.wrapping_sub(1)).map_or(face("", "", DIM), |b| face(&format!("AUX {n}"), &crate::setup::bus_name(*b, s), when(s.sent == n, RED))),
            Action::Cut => face("CUT", "", DARK),
            Action::Auto => face("AUTO", "", when(s.running, RED)),
            Action::Tbar => face(tr("Palanca", "T-bar"), "", when(s.position > 0.0, RED)),
            Action::Ftb => face(tr("NEGRO", "BLACK"), if s.ftb { tr("volver", "return") } else { "" }, when(s.ftb || s.ftb_level > 0.0, RED)),
            Action::Effect(e) => face("Trans.", e.label(), when(s.effect == e, BLUE)),
            Action::Pip(n) | Action::PipPreview(n) => {
                let Some(p) = s.pips.get(n.wrapping_sub(1)) else { return face("", "", DIM) };
                if p.config.source == 0 {
                    return face(&format!("PiP {n}"), tr("vacío", "empty"), DIM);
                }
                let name = s.inputs.get(p.config.source - 1).map(|i| i.config.name.as_str()).unwrap_or_default();
                if matches!(action, Action::Pip(_)) { face(&format!("PiP {n}"), name, when(p.on || p.level > 0.0, RED)) } else { face(&format!("PiP {n}"), tr("previo", "preview"), when(p.preview, GREEN)) }
            }
            Action::PipSwap(n) => {
                let ready = s.pips.get(n.wrapping_sub(1)).is_some_and(|p| p.on && !p.config.key.on);
                face(&format!("PiP {n}"), tr("invertir", "swap"), if ready { DARK } else { DIM })
            }
            Action::TitleAir => match s.titles.list.get(self.title) {
                None => face(tr("Rótulo", "Title"), "", DIM),
                Some(t) => face(tr("Rótulo", "Title"), if t.name.is_empty() { &t.role } else { &t.name }, when(s.titles.air.as_ref() == Some(t), RED)),
            },
            Action::TitlePrevious => face(tr("Rótulo", "Title"), tr("anterior", "previous"), DARK),
            Action::TitleNext => face(tr("Rótulo", "Title"), tr("siguiente", "next"), DARK),
            Action::PdfPrevious | Action::PdfNext => {
                let next = action == Action::PdfNext;
                let name = if next { tr("Pág. +", "Page +") } else { tr("Pág. -", "Page -") };
                match s.document().and_then(|n| crate::pages::at(s, n)) {
                    None => face(name, "", DIM),
                    // At the end there is nowhere to go.
                    Some((page, pages)) => face(name, &t!("{page} de {pages}", "{page} of {pages}"), if page == if next { pages } else { 1 } { DIM } else { DARK }),
                }
            }
            Action::Logo => face("Logo", "", if s.logo.config.path.is_none() { DIM } else { when(s.logo.on || s.logo.level > 0.0, RED) }),
            Action::Scene(n) => match s.memories.get(n.wrapping_sub(1)) {
                None => face("", "", DIM),
                Some(m) => face(&format!("E{n}"), &m.name, DARK),
            },
            Action::Record | Action::Stream => {
                let (name, t) = if action == Action::Record { ("REC", &s.record) } else { (tr("EMITIR", "STREAM"), &s.stream) };
                let clock = format!("{}:{:02}:{:02}", t.seconds / 3600, t.seconds / 60 % 60, t.seconds % 60);
                face(name, if t.trouble.is_some() { tr("FALLO", "FAILED") } else if t.on { &clock } else { tr("mantener", "hold") }, when(t.on, RED))
            }
            Action::Gain(n) => s.audio.channels.get(n.wrapping_sub(1)).map_or(face("", "", DIM), |c| face(&self.channel(n), &decibels(c.gain_db), DARK)),
            Action::Mute(n) => s.audio.channels.get(n.wrapping_sub(1)).map_or(face("", "", DIM), |c| face(&self.channel(n), if c.mode == AudioMode::Off { tr("SIN SONIDO", "MUTED") } else { tr("suena", "on") }, when(c.mode == AudioMode::Off, RED))),
            Action::Master => face(tr("General", "Main"), &decibels(s.audio.master_db), when(s.audio.mute, RED)),
            Action::MuteAll => face(tr("Sonido", "Sound"), if s.audio.mute { tr("SILENCIO", "MUTE") } else { tr("suena", "on") }, when(s.audio.mute, RED)),
        }
    }

    fn channel(&self, n: usize) -> String {
        let name = self.state.as_ref().and_then(|s| s.inputs.get(n.wrapping_sub(1))).map(|i| i.config.name.clone()).filter(|n| !n.is_empty());
        name.unwrap_or_else(|| channel_name(n))
    }
}

fn decibels(db: f32) -> String {
    if db <= pixelswitch_proto::SILENCE_DB { tr("cerrado", "off").into() } else { format!("{db:+.1} dB") }
}

struct Deck {
    info: DeckInfo,
    out: Sender<deck::Show>,
    page: usize,
    actions: Vec<Vec<Action>>,
    /// As sent: only what changes is sent again, which is slow.
    faces: Vec<Option<Face>>,
    /// Pressed keys do what they said when they were pressed, though the page changes.
    down: HashMap<usize, Action>,
}

impl Deck {
    fn arrange(&mut self, c: &Config) {
        self.actions = layout(self.info.cols, self.info.rows);
        for (p, page) in self.actions.iter_mut().enumerate() {
            for (k, a) in page.iter_mut().enumerate() {
                *a = c.key(&self.info.serial, p, k).unwrap_or(*a);
            }
        }
        self.page = self.page.min(self.actions.len() - 1);
    }
}

/// The buttons of this computer, and how to speak to them.
#[derive(Clone)]
pub struct Surface {
    pub tx: Sender<In>,
    pub status: Arc<Mutex<Status>>,
}

/// Only one at a time on each computer: with two, every press would count twice.
fn only_one() -> Option<std::fs::File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("pixelswitch-mandos.lock")).ok()?;
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive).ok()?;
    Some(file)
}

/// `changed`: there is something new to be seen in `status`.
pub fn start(tx: Sender<In>, rx: Receiver<In>, order: Order, changed: Box<dyn Fn() + Send>) -> Surface {
    let status = Arc::new(Mutex::new(Status::default()));
    let surface = Surface { tx: tx.clone(), status: status.clone() };
    std::thread::spawn(move || run(&tx, &rx, order, &status, &*changed));
    surface
}

fn run(tx: &Sender<In>, rx: &Receiver<In>, order: Order, status: &Mutex<Status>, changed: &dyn Fn()) {
    let mut hub = Hub::new(order);
    let mut config = load().unwrap_or_else(|e| {
        status.lock().unwrap().trouble = Some(format!("{e:#}"));
        Config::default()
    });
    status.lock().unwrap().config = config.clone();
    let mut decks: Vec<Deck> = Vec::new();
    let mut alone: Option<std::fs::File> = None;
    let mut tried: Option<Instant> = None;
    let (lights, dark) = channel();
    let mut dark = Some(dark);
    // What each light or motor was last told.
    let mut told: HashMap<(String, MidiKey), u16> = HashMap::new();
    let mut here: Vec<String> = Vec::new();
    let mut paced = Instant::now();
    loop {
        if alone.is_none() && tried.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            tried = Some(Instant::now());
            alone = only_one();
            status.lock().unwrap().busy = alone.is_none();
            if let (Some(_), Some(dark)) = (&alone, dark.take()) {
                deck::start(tx.clone());
                midi::start(tx.clone(), dark);
            }
            changed();
        }
        let first = match rx.recv_timeout(PACE) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut seen = false;
        for m in first.into_iter().chain(rx.try_iter().take(200)) {
            match m {
                In::State(s) => {
                    hub.title = hub.title.min(s.titles.list.len().saturating_sub(1));
                    hub.state = Some(s);
                }
                In::Gone => {
                    hub.state = None;
                    hub.held.clear();
                }
                In::Config(c) => {
                    for d in &mut decks {
                        d.arrange(&c);
                    }
                    if c != config {
                        config = c;
                        told.clear();
                        let mut s = status.lock().unwrap();
                        s.trouble = save(&config).err().map(|e| t!("no se pueden guardar los mandos: {e:#}", "the controllers cannot be saved: {e:#}"));
                        s.config = config.clone();
                    }
                }
                In::Trouble(t) => status.lock().unwrap().trouble = Some(t),
                In::DeckIn(info, out) => {
                    let mut d = Deck { faces: vec![None; info.cols * info.rows + info.dials], info, out, page: 0, actions: Vec::new(), down: HashMap::new() };
                    d.arrange(&config);
                    decks.retain(|o| o.info.serial != d.info.serial);
                    decks.push(d);
                    status.lock().unwrap().trouble = None;
                }
                In::DeckOut(serial) => decks.retain(|d| d.info.serial != serial),
                In::Deck(serial, touch) => {
                    if let Some(d) = decks.iter_mut().find(|d| d.info.serial == serial) {
                        touched(&mut hub, d, touch);
                    }
                }
                In::Ports(ports) => {
                    // One that comes back has its lights off.
                    told.retain(|(p, _), _| ports.contains(p));
                    here = ports.clone();
                    status.lock().unwrap().ports = ports;
                }
                In::Midi(port, key, v) => {
                    let mut s = status.lock().unwrap();
                    if s.learning {
                        if v > 0.0 {
                            s.learned = Some((port, key));
                            s.learning = false;
                        }
                        seen = true;
                        continue;
                    }
                    drop(s);
                    for b in config.midi.iter().filter(|b| b.port == port && b.key == key) {
                        let control = format!("{port} {key:?}");
                        if b.action.slides() {
                            hub.slide(&control, b.action, v);
                        } else {
                            hub.press(&control, b.action, v >= 0.5 || (v > 0.0 && matches!(key, MidiKey::Note(..))));
                        }
                    }
                }
            }
            seen = true;
        }
        if paced.elapsed() >= PACE {
            paced = Instant::now();
            hub.tick();
        }
        if !seen {
            continue;
        }
        for d in &mut decks {
            let keys = d.actions[d.page].iter().copied().chain((0..d.info.dials).map(|i| dial(i).0));
            for (i, action) in keys.enumerate() {
                let face = hub.face(action);
                if d.faces[i].as_ref() != Some(&face) && d.out.send(deck::Show(i, face.clone())).is_ok() {
                    d.faces[i] = Some(face);
                }
            }
        }
        for b in config.midi.iter().filter(|b| here.contains(&b.port)) {
            let value = if b.action.slides() {
                let hand = hub.picks.get(&format!("{} {:?}", b.port, b.key)).and_then(|p| p.sent).is_some_and(|s| s.1.elapsed() < FRESH);
                // A motor is not fought against.
                if hand || (b.action == Action::Tbar && hub.lever.sent > 0.0) { None } else { hub.value(b.action).map(|v| (v * 16383.0).round() as u16) }
            } else {
                Some(if hub.lit(b.action) { 16383 } else { 0 })
            };
            let to = (b.port.clone(), b.key);
            if let Some(v) = value && told.get(&to) != Some(&v) {
                let _ = lights.send((to.0.clone(), b.key, v));
                told.insert(to, v);
            }
        }
        let views = decks.iter().map(|d| DeckView { info: d.info.clone(), page: d.page, actions: d.actions.clone(), faces: d.faces.iter().map(|f| f.clone().unwrap_or_default()).collect() }).collect();
        status.lock().unwrap().decks = views;
        changed();
    }
}

fn touched(hub: &mut Hub, d: &mut Deck, touch: deck::Touch) {
    let pages = d.actions.len();
    match touch {
        deck::Touch::Key(k, true) => {
            let Some(action) = d.actions[d.page].get(k).copied() else { return };
            if action == Action::Page {
                d.page = (d.page + 1) % pages;
            }
            d.down.insert(k, action);
            hub.press(&format!("{} {k}", d.info.serial), action, true);
        }
        deck::Touch::Key(k, false) => {
            if let Some(action) = d.down.remove(&k) {
                hub.press(&format!("{} {k}", d.info.serial), action, false);
            }
        }
        deck::Touch::Page(true) => d.page = (d.page + 1) % pages,
        deck::Touch::Page(false) => d.page = (d.page + pages - 1) % pages,
        deck::Touch::Turn(i, steps) => hub.turn(dial(i).0, steps),
        deck::Touch::Push(i) => hub.act(dial(i).1),
    }
}

/// `pixelswitch mandos`: only the buttons, for an engine without an interface.
pub fn alone(addr: String) -> anyhow::Result<()> {
    let (tx, rx) = channel();
    let link = crate::net::Link::start(addr, None, tx.clone());
    let s = start(tx, rx, link.order(), Box::new(|| {}));
    println!("{}", tr("Mandos en marcha. Para terminar: Ctrl+C", "Controllers running. To finish: Ctrl+C"));
    let mut before = String::new();
    loop {
        std::thread::sleep(Duration::from_millis(500));
        while link.rx.try_recv().is_ok() {}
        let now = {
            let s = s.status.lock().unwrap();
            let mut all: Vec<String> = s.decks.iter().map(|d| d.info.name.clone()).chain(s.ports.iter().cloned()).collect();
            if s.busy {
                all.push(tr("los lleva otro PixelSwitch de este equipo", "another PixelSwitch on this computer is using them").into());
            }
            all.extend(s.trouble.clone());
            if all.is_empty() { tr("ninguno conectado", "none connected").into() } else { all.join(", ") }
        };
        if now != before {
            println!("{}: {now}", tr("Mandos", "Controllers"));
            before = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> (Hub, Receiver<Command>) {
        let (tx, rx) = channel();
        let input = |name: &str| serde_json::json!({"name": name, "source": {"type": "pattern", "pattern": "bars"}, "signal": "ok", "info": ""});
        let state: State = serde_json::from_value(serde_json::json!({
            "version": "", "format": {"width": 1920, "height": 1080, "fps": [50, 1]}, "inputs": [input("A"), input("B")], "program": 1, "preview": 2, "effect": "mix", "ms": 500,
            "position": 0.0, "running": false, "ftb": false, "ftb_level": 0.0, "aux": [], "outputs": [], "titles": {"list": [{"name": "Ana"}, {"name": "Luis"}]},
            "memories": [{"name": "Gala", "inputs": 1, "titles": 0, "program": "A"}], "stats": {"fps": 50.0, "frame_ms": 1.0, "worst_ms": 1.0, "lost": 0, "gpu": ""}
        }))
        .unwrap();
        let mut h = Hub::new(Box::new(move |c| drop(tx.send(c.clone()))));
        h.state = Some(Box::new(state));
        (h, rx)
    }

    #[test]
    fn every_deck_has_all_that_matters() {
        for (cols, rows) in [(8, 4), (5, 3), (3, 2), (4, 2), (9, 4), (3, 1)] {
            let pages = layout(cols, rows);
            assert!(pages.iter().all(|p| p.len() == cols * rows), "{cols}x{rows}");
            let all = pages.concat();
            assert!([Action::Cut, Action::Auto, Action::Ftb].iter().all(|a| all.contains(a)));
            if cols * rows > 3 {
                assert!((1..=INPUTS).all(|n| all.contains(&Action::Preview(n))) && all.contains(&Action::Scene(1)) && all.contains(&Action::Record), "{cols}x{rows}");
                assert!(pages.iter().all(|p| p.last() == Some(&Action::Page)));
            }
        }
        let c = Config { decks: [("x".to_string(), [("1/2".to_string(), Action::Effect(Effect::Dip))].into())].into(), midi: vec![Bind { port: "p".into(), key: MidiKey::Cc(0, 3), action: Action::Gain(2) }] };
        assert_eq!(serde_json::from_str::<Config>(&serde_json::to_string(&c).unwrap()).unwrap(), c);
        assert_eq!(c.key("x", 0, 1), Some(Action::Effect(Effect::Dip)));
    }

    #[test]
    fn buttons() {
        let (mut h, rx) = hub();
        h.press("a", Action::Preview(1), true);
        h.press("a", Action::Preview(1), false);
        h.press("a", Action::TitleNext, true);
        h.press("a", Action::TitleAir, true);
        h.press("a", Action::Scene(1), true);
        h.press("a", Action::Scene(2), true);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Command::Preview { input: 1 }, Command::Title { title: Some(2) }, Command::LoadMemory { memory: 1, scene: true }]);
        // Recording: only if it is held, and only once.
        h.press("r", Action::Record, true);
        h.tick();
        h.press("r", Action::Record, false);
        std::thread::sleep(HOLD);
        h.tick();
        assert!(rx.try_recv().is_err());
        h.press("r", Action::Record, true);
        std::thread::sleep(HOLD);
        h.tick();
        std::thread::sleep(HOLD);
        h.tick();
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Command::Record { on: true }]);
        assert!(h.lit(Action::Program(1)) && h.lit(Action::Preview(2)) && !h.lit(Action::Preview(1)) && !h.lit(Action::Cut));
    }

    #[test]
    fn pages_of_a_pdf() {
        let (mut h, rx) = hub();
        h.press("a", Action::PdfNext, true);
        assert!(rx.try_recv().is_err() && h.face(Action::PdfNext).fill == DIM);
        let s = h.state.as_mut().unwrap();
        for (i, page) in [(0, 1), (1, 9)] {
            s.inputs[i].config.source = Kind::Pdf { path: "/a.pdf".into(), page };
            s.inputs[i].pages = 3;
        }
        // That of the program, and without one there, the one in the preview.
        assert_eq!(s.document(), Some(1));
        assert_eq!((h.face(Action::PdfNext).bottom, h.face(Action::PdfPrevious).fill), ("1 de 3".to_string(), DIM));
        h.press("a", Action::PdfNext, true);
        assert_eq!(rx.try_recv(), Ok(Command::TurnPage { input: None, by: 1 }));
        h.state.as_mut().unwrap().inputs[0].config.source = Kind::None;
        assert_eq!(h.face(Action::PdfNext), Face { top: "Pág. +".into(), bottom: "3 de 3".into(), fill: DIM });
    }

    #[test]
    fn the_lever() {
        let mut l = Lever::default();
        // Nothing until it has been at an end.
        assert_eq!([l.to(0.5), l.to(0.3), l.to(0.0)], [None; 3]);
        assert_eq!([l.to(0.4), l.to(1.0), l.to(1.0), l.to(0.9)], [Some(0.4), Some(1.0), None, Some(1.0 - 0.9)]);
        assert_eq!((l.to(1.0), l.to(0.0), l.to(0.0)), (Some(0.0), Some(1.0), None));
        assert_eq!(l.to(0.25), Some(0.25));
    }

    #[test]
    fn a_fader_does_not_jump() {
        let (mut h, rx) = hub();
        let now = place(0.0);
        for v in [0.0, 0.2, 0.4] {
            h.slide("f", Action::Gain(1), v);
        }
        h.tick();
        assert!(rx.try_recv().is_err());
        // It goes past the level there is, and from there on it is obeyed.
        h.slide("f", Action::Gain(1), now + 0.1);
        h.slide("f", Action::Gain(1), 1.0);
        h.tick();
        let sent: Vec<_> = rx.try_iter().collect();
        assert!(matches!(&sent[..], [Command::SetAudio { channel: 1, audio }] if audio.gain_db == pixelswitch_proto::GAIN_MAX_DB), "{sent:?}");
        h.turn(Action::Master, -4);
        h.tick();
        assert!(matches!(rx.try_recv(), Ok(Command::Master { gain_db, .. }) if gain_db < 0.0));
    }
}
