//! What the engine (`pixelswitch motor`) and whoever controls it say to each other: one JSON object
//! per line over TCP, both ways. Inputs and auxiliaries are numbered from 1, as on the
//! buttons, so that a room controller can be programmed by reading the panel.

pub mod idioma;
pub mod lock;

use crate::idioma::tr;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

pub const INPUTS: usize = 8;
pub const AUXES: usize = 8;
/// Sound channels: one for each input, and two of their own.
pub const CHANNELS: usize = INPUTS + 2;
/// A fader down here is closed.
pub const SILENCE_DB: f32 = -60.0;
pub const GAIN_MAX_DB: f32 = 12.0;
pub const DELAY_MAX_MS: u32 = 1000;
pub const PORT: u16 = 7410;
pub const MAX_MS: u32 = 10_000;
/// Pictures in picture.
pub const PIPS: usize = 2;
/// Names ready to be shown, and how long they may be.
pub const TITLES: usize = 200;
pub const TITLE_CHARS: usize = 90;
/// Tables kept to be brought back, and how long their names may be.
pub const MEMORIES: usize = 50;
pub const NAME_CHARS: usize = 40;
/// Widest border, as a fraction of the height.
pub const PIP_BORDER_MAX: f32 = 0.05;

/// A picture that can be sent somewhere. In JSON: `"program"`, `"input3"`, `"aux1"`, `"aux"`…
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Bus {
    Black,
    Program,
    Preview,
    Multiview,
    Input(usize),
    Aux(usize),
    /// The auxiliary chosen with the buttons.
    Sent,
}

impl fmt::Display for Bus {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Bus::Black => f.write_str("black"),
            Bus::Program => f.write_str("program"),
            Bus::Preview => f.write_str("preview"),
            Bus::Multiview => f.write_str("multiview"),
            Bus::Input(n) => write!(f, "input{n}"),
            Bus::Aux(n) => write!(f, "aux{n}"),
            Bus::Sent => f.write_str("aux"),
        }
    }
}

impl FromStr for Bus {
    type Err = String;

    fn from_str(s: &str) -> Result<Bus, String> {
        let number = |text: &str, max: usize| text.parse().ok().filter(|n| (1..=max).contains(n));
        let bus = match s {
            "black" => Some(Bus::Black),
            "program" => Some(Bus::Program),
            "preview" => Some(Bus::Preview),
            "multiview" => Some(Bus::Multiview),
            "aux" => Some(Bus::Sent),
            _ => match (s.strip_prefix("input"), s.strip_prefix("aux")) {
                (Some(n), _) => number(n, INPUTS).map(Bus::Input),
                (_, Some(n)) => number(n, AUXES).map(Bus::Aux),
                _ => None,
            },
        };
        bus.ok_or_else(|| t!("no existe la señal «{s}»", "there is no signal “{s}”"))
    }
}

impl TryFrom<String> for Bus {
    type Error = String;
    fn try_from(s: String) -> Result<Bus, String> {
        s.parse()
    }
}

impl From<Bus> for String {
    fn from(b: Bus) -> String {
        b.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Format {
    pub width: u32,
    pub height: u32,
    /// Frames per second, as a fraction (60000/1001 for 59.94).
    pub fps: (u32, u32),
}

impl Default for Format {
    fn default() -> Format {
        Format { width: 1920, height: 1080, fps: (50, 1) }
    }
}

impl Format {
    pub fn rate(&self) -> f64 {
        self.fps.0 as f64 / self.fps.1 as f64
    }

    pub fn valid(&self) -> bool {
        (320..=4096).contains(&self.width)
            && (180..=2304).contains(&self.height)
            && self.width.is_multiple_of(2)
            && self.height.is_multiple_of(2)
            && self.fps.0 > 0
            && self.fps.1 > 0
            && (10.0..=120.0).contains(&self.rate())
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let rate = (self.rate() * 100.0).round() / 100.0;
        write!(f, "{}×{} {} {rate} fps", self.width, self.height, tr("a", "at"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    Bars,
    /// Moving, to see delays and lost frames.
    Ball,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    #[default]
    None,
    Pattern { pattern: Pattern },
    Color { rgb: [u8; 3] },
    /// A capture card or webcam: `/dev/videoN`, or `decklink:NUMBER`.
    Capture { device: String },
    /// A video file, played in a loop.
    Video { path: String },
    Image { path: String },
    /// A document, one page at a time, from 1.
    Pdf { path: String, #[serde(default = "first")] page: usize },
    /// A network stream: `rtsp://`, `srt://`, `http://`…
    Stream { uri: String },
    /// An NDI source, by its whole name: `COMPUTER (source)`.
    Ndi { source: String },
}

fn first() -> usize {
    1
}

impl Kind {
    /// The same, whatever page it is at.
    pub fn same(&self, other: &Kind) -> bool {
        match (self, other) {
            (Kind::Pdf { path: a, .. }, Kind::Pdf { path: b, .. }) => a == b,
            _ => self == other,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InputConfig {
    pub name: String,
    #[serde(default)]
    pub source: Kind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    #[default]
    Mix,
    WipeRight,
    WipeDown,
    Circle,
    /// Through black.
    Dip,
}

impl Effect {
    pub const ALL: [Effect; 5] = [Effect::Mix, Effect::WipeRight, Effect::WipeDown, Effect::Circle, Effect::Dip];

    pub fn label(self) -> &'static str {
        match self {
            Effect::Mix => tr("Mezcla", "Mix"),
            Effect::WipeRight => tr("Cortinilla horiz.", "Horiz. wipe"),
            Effect::WipeDown => tr("Cortinilla vert.", "Vert. wipe"),
            Effect::Circle => tr("Círculo", "Circle"),
            Effect::Dip => tr("Por negro", "Dip to black"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioMode {
    Off,
    On,
    /// Heard when its input is on air. In a channel without a picture, the same as `On`.
    #[default]
    Follow,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioChannel {
    pub mode: AudioMode,
    pub gain_db: f32,
    pub delay_ms: u32,
    /// A sound device; None: the sound that comes with the input's picture.
    pub device: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// The inputs', and then the two of their own.
    pub channels: Vec<AudioChannel>,
    pub master_db: f32,
    pub mute: bool,
    /// Sound devices the mix goes to.
    pub outputs: Vec<String>,
}

impl Default for Audio {
    fn default() -> Audio {
        Audio { channels: vec![AudioChannel::default(); CHANNELS], master_db: 0.0, mute: false, outputs: Vec::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundDevice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    /// Nothing assigned to the input.
    Empty,
    Connecting,
    Ok,
    Lost,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputState {
    #[serde(flatten)]
    pub config: InputConfig,
    pub signal: Signal,
    /// The picture's format, or why there is none.
    pub info: String,
    /// How many a PDF has; 0: it is not one, or it is not open yet.
    #[serde(default)]
    pub pages: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputState {
    /// Connector name: `HDMI-A-1`, `DP-5`… or that of a card.
    pub monitor: String,
    pub width: u32,
    pub height: u32,
    pub hz: f64,
    pub connected: bool,
    /// None: the mixer leaves that monitor alone.
    pub bus: Option<Bus>,
    /// That of a DeckLink card, whose `monitor` is `decklink:NUMBER`.
    #[serde(default)]
    pub name: Option<String>,
    /// Why it does not work.
    #[serde(default)]
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub fps: f64,
    /// CPU time to make a frame, in milliseconds: average and worst of the last second.
    pub frame_ms: f64,
    pub worst_ms: f64,
    /// Frames not made on time since the engine started.
    pub lost: u64,
    /// Those of the last minute.
    #[serde(default)]
    pub lost_now: u64,
    pub gpu: String,
}

/// How a recording or a broadcast is going.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TakeState {
    /// Asked for; it may be failing and trying again.
    pub on: bool,
    /// Really recording, or received at the other end.
    pub live: bool,
    /// Being closed.
    pub finishing: bool,
    pub seconds: u64,
    pub bytes: u64,
    /// Frames left out because the encoder, the disk or the network did not keep up.
    pub dropped: u64,
    pub file: Option<String>,
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordConfig {
    /// Folder; None: the user's videos.
    pub dir: Option<String>,
    /// Mb/s; 0: what suits the format.
    pub mbps: u32,
}

/// Who is speaking. Without a role, only one line.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Title {
    pub name: String,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleStyle {
    /// 0: at the left; 0.5: centred; 1: at the right.
    pub across: f32,
    pub top: bool,
    /// 1: the usual one.
    pub size: f32,
    pub bar: [u8; 3],
    pub opacity: f32,
    pub ink: [u8; 3],
    /// The strip at the left.
    pub accent: [u8; 3],
    pub ms: u32,
}

impl Default for TitleStyle {
    fn default() -> TitleStyle {
        TitleStyle { across: 0.0, top: false, size: 1.0, bar: [14, 22, 36], opacity: 0.85, ink: [255; 3], accent: [76, 171, 223], ms: 400 }
    }
}

impl TitleStyle {
    pub fn repair(&mut self) {
        self.across = within(self.across, 0.0, 1.0);
        self.size = within(self.size, 0.4, 3.0);
        self.opacity = within(self.opacity, 0.0, 1.0);
        self.ms = self.ms.min(MAX_MS);
    }
}

/// An image always in the same place, with its transparency.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Logo {
    pub path: Option<String>,
    /// 0, 0: in the left top corner; 1, 1: in the right bottom one.
    pub across: f32,
    pub down: f32,
    /// Its height, as a fraction of the whole.
    pub size: f32,
    pub opacity: f32,
    pub ms: u32,
}

impl Default for Logo {
    fn default() -> Logo {
        Logo { path: None, across: 1.0, down: 0.0, size: 0.12, opacity: 1.0, ms: 500 }
    }
}

impl Logo {
    pub fn repair(&mut self) {
        self.path = self.path.take().filter(|p| !p.is_empty());
        (self.across, self.down) = (within(self.across, 0.0, 1.0), within(self.down, 0.0, 1.0));
        self.size = within(self.size, 0.02, 1.0);
        self.opacity = within(self.opacity, 0.0, 1.0);
        self.ms = self.ms.min(MAX_MS);
    }
}

fn within(v: f32, low: f32, high: f32) -> f32 {
    if v.is_finite() { v.clamp(low, high) } else { low }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitlesState {
    pub list: Vec<Title>,
    pub style: TitleStyle,
    /// What was put on air, as it was then: changing the list does not touch it.
    pub air: Option<Title>,
    /// How much is seen of it.
    pub level: f32,
    pub preview: Option<Title>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogoState {
    #[serde(flatten)]
    pub config: Logo,
    pub on: bool,
    pub level: f32,
    pub preview: bool,
    /// Why it cannot be seen.
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Folder,
    Image,
    Video,
    Pdf,
}

impl FileKind {
    /// By how its name ends; None: neither a picture nor a video.
    pub fn of(name: &str) -> Option<FileKind> {
        let end = name.rsplit_once('.')?.1.to_lowercase();
        match end.as_str() {
            "pdf" => Some(FileKind::Pdf),
            "png" | "jpg" | "jpeg" | "webp" | "bmp" => Some(FileKind::Image),
            "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "mpg" | "mpeg" | "ts" | "mts" | "m2ts" | "wmv" | "flv" | "mxf" | "ogv" | "3gp" => Some(FileKind::Video),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub kind: FileKind,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub name: String,
    pub path: String,
}

/// Taking a colour off an input, to see what is behind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Key {
    pub on: bool,
    pub color: [u8; 3],
    /// How much is taken: 0, only that very colour; 1, all that resembles it.
    pub reach: f32,
    /// How gradual the edge is.
    pub soft: f32,
    /// How much of its glow is taken off what stays.
    pub spill: f32,
}

impl Default for Key {
    fn default() -> Key {
        Key { on: false, color: [0, 177, 64], reach: 0.6, soft: 0.5, spill: 1.0 }
    }
}

impl Key {
    pub fn repair(&mut self) {
        for v in [&mut self.reach, &mut self.soft, &mut self.spill] {
            *v = within(*v, 0.0, 1.0);
        }
    }

    /// Its colour without the light, as blue and red differences (BT.709); None: it is
    /// almost grey, and there is nothing to tell it by.
    pub fn hue(&self) -> Option<[f32; 2]> {
        let [r, g, b] = self.color.map(|v| v as f32 / 255.0);
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let hue = [(b - y) / 1.8556, (r - y) / 1.5748];
        (hue[0].hypot(hue[1]) > 0.04).then_some(hue)
    }
}

/// An input in a box over the program. Everything in fractions of the whole picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pip {
    /// Number of the input; 0: none, it is empty.
    pub source: usize,
    /// Where the left top corner of the input would be, and its width, if it were not cropped.
    pub x: f32,
    pub y: f32,
    pub size: f32,
    /// What is taken off the input: left, top, right and bottom.
    pub crop: [f32; 4],
    /// Of the height; 0: none.
    pub border: f32,
    pub color: [u8; 3],
    /// How long it takes to come and go.
    pub ms: u32,
    /// With it on there is no border.
    pub key: Key,
}

impl Default for Pip {
    fn default() -> Pip {
        let mut p = Pip { source: 2, x: 0.0, y: 0.0, size: 0.28, crop: [0.0; 4], border: 0.0, color: [255; 3], ms: 500, key: Key::default() };
        p.place(1.0, 1.0);
        p
    }
}

impl Pip {
    /// What is seen of it: x, y, width and height.
    pub fn rect(&self) -> [f32; 4] {
        let [l, t, r, b] = self.crop;
        [self.x + self.size * l, self.y + self.size * t, self.size * (1.0 - l - r), self.size * (1.0 - t - b)]
    }

    /// 0, 0: in the left top corner; 1, 1: in the right bottom one. With a margin.
    pub fn place(&mut self, across: f32, down: f32) {
        let [x, y, w, h] = self.rect();
        let to = |at: f32, length: f32, margin: f32| {
            let margin = margin.min(((1.0 - length) / 2.0).max(0.0));
            margin + at * (1.0 - 2.0 * margin - length)
        };
        self.x += to(across, w, 0.035) - x;
        self.y += to(down, h, 0.062) - y;
    }

    /// Without moving that point of what is seen: 0, 0 is its left top corner.
    pub fn resize(&mut self, size: f32, across: f32, down: f32) {
        let [x, y, w, h] = self.rect();
        self.size = size.clamp(0.05, 1.0);
        let [x2, y2, w2, h2] = self.rect();
        self.x += x + w * across - x2 - w2 * across;
        self.y += y + h * down - y2 - h2 * down;
    }

    /// Within what makes sense, whatever is asked for.
    pub fn repair(&mut self) {
        if self.source > INPUTS {
            self.source = 1;
        }
        self.size = within(self.size, 0.05, 1.0);
        self.crop = self.crop.map(|c| within(c, 0.0, 0.9));
        // Something has to be left.
        self.crop[2] = self.crop[2].min(0.95 - self.crop[0]);
        self.crop[3] = self.crop[3].min(0.95 - self.crop[1]);
        (self.x, self.y) = (within(self.x, -1.0, 1.0), within(self.y, -1.0, 1.0));
        // Not lost out of the picture: a bit is always seen.
        let [x, y, w, h] = self.rect();
        self.x += x.clamp(0.02 - w, 0.98) - x;
        self.y += y.clamp(0.02 - h, 0.98) - y;
        self.border = within(self.border, 0.0, PIP_BORDER_MAX);
        self.key.repair();
        self.ms = self.ms.min(MAX_MS);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PipState {
    #[serde(flatten)]
    pub config: Pip,
    /// On air: asked for, and how much of it is seen.
    pub on: bool,
    pub level: f32,
    /// Seen in the preview though it is not on air.
    pub preview: bool,
}

/// Being controlled from other computers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteState {
    pub open: bool,
    /// Where it listens was said when starting the engine: it is not changed from here.
    pub fixed: bool,
    /// There is a password. Without one, nobody comes in from outside.
    pub password: bool,
    /// This computer's address on the network.
    pub address: Option<String>,
    /// How many are connected from outside.
    pub clients: usize,
}

/// What can be known of a memory without loading it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryInfo {
    pub name: String,
    /// How many inputs have something, and how many names there are.
    pub inputs: usize,
    pub titles: usize,
    /// What its program was.
    pub program: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub version: String,
    pub format: Format,
    pub inputs: Vec<InputState>,
    pub program: usize,
    pub preview: usize,
    pub effect: Effect,
    pub ms: u32,
    /// How far the transition is: 0 to 1.
    pub position: f32,
    pub running: bool,
    /// Fade to black: asked for, and how far it is.
    pub ftb: bool,
    pub ftb_level: f32,
    pub aux: Vec<Bus>,
    /// The auxiliary that comes out by `Bus::Sent`.
    #[serde(default)]
    pub sent: usize,
    #[serde(default)]
    pub pips: Vec<PipState>,
    #[serde(default)]
    pub titles: TitlesState,
    #[serde(default)]
    pub logo: LogoState,
    #[serde(default)]
    pub memories: Vec<MemoryInfo>,
    #[serde(default)]
    pub remote: RemoteState,
    pub outputs: Vec<OutputState>,
    /// The NDI sources on the network; None: the engine's computer has no NDI.
    #[serde(default)]
    pub ndi: Option<Vec<String>>,
    /// The buses sent by NDI.
    #[serde(default)]
    pub ndi_outputs: Vec<Bus>,
    #[serde(default)]
    pub record: TakeState,
    #[serde(default)]
    pub record_config: RecordConfig,
    /// Where recordings go, and the megabytes free there.
    #[serde(default)]
    pub record_dir: String,
    #[serde(default)]
    pub record_room: u64,
    #[serde(default)]
    pub stream: TakeState,
    #[serde(default)]
    pub stream_server: String,
    /// There is a key kept.
    #[serde(default)]
    pub stream_key: bool,
    #[serde(default)]
    pub stream_kbps: u32,
    #[serde(default)]
    pub audio: Audio,
    /// Sound devices that do not work, and why.
    #[serde(default)]
    pub audio_trouble: BTreeMap<String, String>,
    pub stats: Stats,
}

impl State {
    /// The input whose pages are turned if it is not said which: the PDF that is seen most, or
    /// else the first there is.
    pub fn document(&self) -> Option<usize> {
        let is = |n: &usize| n.checked_sub(1).and_then(|i| self.inputs.get(i)).is_some_and(|i| matches!(i.config.source, Kind::Pdf { .. }));
        let pips = self.pips.iter().filter(|p| p.on).map(|p| p.config.source);
        [self.program].into_iter().chain(pips).chain([self.preview]).chain(1..=self.inputs.len()).find(is)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    Cut,
    Auto,
    Program { input: usize },
    Preview { input: usize },
    Transition { effect: Effect, ms: u32 },
    /// 0 to 1; on reaching 1 program and preview swap.
    Tbar { position: f32 },
    /// Fade to black, or back.
    Ftb,
    Aux { aux: usize, source: Bus },
    /// Which of them comes out by `Bus::Sent`.
    SendAux { aux: usize },
    /// Puts a picture in picture on air, or takes it off. 1 or 2.
    Pip { pip: usize, on: bool },
    /// Shows it in the preview, to get it ready.
    PipPreview { pip: usize, on: bool },
    /// What is in it goes to the program, and what was in the program, into it. It
    /// lasts what a transition does.
    SwapPip { pip: usize },
    /// Empties it: if it is on air, it goes first as it usually does.
    RemovePip { pip: usize },
    /// Everything about it: what is not said goes back to what it was at first.
    SetPip { pip: usize, #[serde(flatten)] config: Pip },
    /// Shows that name of the list, or none.
    Title { #[serde(default)] title: Option<usize> },
    TitlePreview { #[serde(default)] title: Option<usize> },
    /// The whole list.
    SetTitles { list: Vec<Title> },
    SetTitleStyle { #[serde(flatten)] style: TitleStyle },
    Logo { on: bool },
    LogoPreview { on: bool },
    SetLogo { #[serde(flatten)] config: Logo },
    /// Keeps the table as it is now: inputs, sound, names, logo and what is on air. In that
    /// memory, or in a new one.
    SaveMemory { #[serde(default)] memory: Option<usize>, #[serde(default)] name: String },
    /// Brings it back. `scene`: only what is seen (program, with the transition, pictures in
    /// picture, logo and auxiliaries), without touching the inputs, the sound or the names.
    LoadMemory { memory: usize, #[serde(default)] scene: bool },
    RenameMemory { memory: usize, name: String },
    DeleteMemory { memory: usize },
    SetInput { input: usize, name: String, source: Kind },
    /// Goes to that page of a PDF, from 1. Without `input`, that of `State::document`.
    SetPage { #[serde(default)] input: Option<usize>, page: usize },
    /// Some pages on, or back if it is negative.
    TurnPage { #[serde(default)] input: Option<usize>, by: i32 },
    SetOutput { monitor: String, bus: Option<Bus> },
    /// Sends a bus by NDI, or stops sending it.
    SetNdi { bus: Bus, on: bool },
    /// Everything about a sound channel: 1 to 8, the inputs'; 9 and 10, the others.
    SetAudio { channel: usize, #[serde(flatten)] audio: AudioChannel },
    Master { gain_db: f32, mute: bool },
    /// Sends the sound to a device, or stops sending it.
    SetSoundOutput { device: String, on: bool },
    /// Sound levels for this connection, in `levels`.
    Meters { on: bool },
    /// Starts or ends recording the program.
    Record { on: bool },
    SetRecording { #[serde(flatten)] config: RecordConfig },
    /// Starts or ends broadcasting the program.
    Stream { on: bool },
    /// `key` is not given back in the state; None: the one there was.
    SetStream { server: String, #[serde(default)] key: Option<String>, kbps: u32 },
    SetFormat { format: Format },
    /// Looks for capture cards and sound devices; answered with `devices`.
    Scan,
    /// Pictures and videos of a folder of the engine's computer; answered with `files`.
    Browse { #[serde(default)] dir: Option<String> },
    /// A small picture of one of them; answered with `thumb`.
    Thumb { path: String },
    /// Live picture of a bus for this connection (None: no more).
    View { bus: Option<Bus> },
    /// The first thing from another computer: the password, or the proof of knowing it (see
    /// `lock`), which does not let it be seen on the network.
    Login { #[serde(default)] password: Option<String>, #[serde(default)] proof: Option<String> },
    /// Opens the control to the network, or closes it. Only from the engine's own computer.
    /// `password`: a new one; None: the one there was.
    SetRemote { open: bool, #[serde(default)] password: Option<String> },
    /// Of its messages and of the multiview. Only from its own computer.
    Language { english: bool },
    /// Turns the engine off. Only from its own computer.
    Quit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub path: String,
    pub formats: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    State(Box<State>),
    Devices {
        devices: Vec<Device>,
        #[serde(default)]
        sound_inputs: Vec<SoundDevice>,
        #[serde(default)]
        sound_outputs: Vec<SoundDevice>,
    },
    Files { dir: String, up: Option<String>, places: Vec<Folder>, entries: Vec<FileEntry>, trouble: Option<String> },
    /// JPEG in base64; None: it cannot be made.
    Thumb { path: String, jpeg: Option<String> },
    /// Highest since the last ones, in dB, left and right: the channels, and the mix.
    Levels { channels: Vec<[f32; 2]>, master: [f32; 2] },
    /// JPEG in base64.
    Picture { bus: Bus, jpeg: String },
    Error { message: String },
    /// The first thing to another computer: it has to say `login`.
    Locked { salt: String, rounds: u32, nonce: String },
    /// Not let in. `wrong`: that was not the password.
    Denied { message: String, #[serde(default)] wrong: bool },
}

/// Where each picture goes in the multiview, as fractions of it: x, y, width, height.
/// The interface uses it too, to know what was clicked.
pub fn multiview() -> Vec<(Bus, [f32; 4])> {
    let mut tiles = vec![(Bus::Preview, [0.0, 0.0, 0.5, 0.5]), (Bus::Program, [0.5, 0.0, 0.5, 0.5])];
    for i in 0..INPUTS {
        tiles.push((Bus::Input(i + 1), [(i % 4) as f32 * 0.25, 0.5 + (i / 4) as f32 * 0.25, 0.25, 0.25]));
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buses_as_text() {
        for b in [Bus::Black, Bus::Program, Bus::Preview, Bus::Multiview, Bus::Input(8), Bus::Aux(8), Bus::Sent] {
            assert_eq!(b.to_string().parse(), Ok(b));
        }
        for bad in ["input0", "input9", "aux9", "input", "pgm", ""] {
            assert!(bad.parse::<Bus>().is_err(), "{bad}");
        }
    }

    #[test]
    fn pip_places() {
        let near = |a: [f32; 4], b: [f32; 4]| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4), "{a:?} {b:?}");
        let mut p = Pip { size: 0.4, crop: [0.25, 0.0, 0.25, 0.5], ..Default::default() };
        p.place(1.0, 0.0);
        near(p.rect(), [0.765, 0.062, 0.2, 0.2]);
        p.resize(0.2, 1.0, 0.0);
        near(p.rect(), [0.865, 0.062, 0.1, 0.1]);
        // Larger than what is left by the margins: centred.
        let mut whole = Pip { size: 1.0, ..Default::default() };
        whole.place(1.0, 1.0);
        near(whole.rect(), [0.0, 0.0, 1.0, 1.0]);
        let mut bad = Pip { source: 40, x: f32::NAN, y: 9.0, size: -3.0, crop: [0.9; 4], border: 7.0, ms: 99_999, ..Default::default() };
        bad.repair();
        let [x, y, w, h] = bad.rect();
        assert!(bad.source == 1 && w > 0.0 && h > 0.0 && x + w > 0.0 && y < 1.0 && bad.ms == MAX_MS);
        let again = bad.clone();
        bad.repair();
        near(bad.rect(), again.rect());
    }

    #[test]
    fn commands_as_documented() {
        let parse = |s: &str| serde_json::from_str::<Command>(s).unwrap();
        assert_eq!(parse(r#"{"cmd":"cut"}"#), Command::Cut);
        assert_eq!(parse(r#"{"cmd":"preview","input":3}"#), Command::Preview { input: 3 });
        assert_eq!(parse(r#"{"cmd":"set_output","monitor":"HDMI-A-1","bus":"aux2"}"#), Command::SetOutput { monitor: "HDMI-A-1".into(), bus: Some(Bus::Aux(2)) });
        assert_eq!(
            parse(r#"{"cmd":"set_audio","channel":9,"mode":"on","gain_db":-6}"#),
            Command::SetAudio { channel: 9, audio: AudioChannel { mode: AudioMode::On, gain_db: -6.0, ..Default::default() } }
        );
        assert_eq!(parse(r#"{"cmd":"pip","pip":1,"on":true}"#), Command::Pip { pip: 1, on: true });
        assert_eq!(parse(r#"{"cmd":"set_pip","pip":2,"source":3,"size":0.5}"#), Command::SetPip { pip: 2, config: Pip { source: 3, size: 0.5, ..Default::default() } });
        assert_eq!(parse(r#"{"cmd":"swap_pip","pip":1}"#), Command::SwapPip { pip: 1 });
        assert_eq!(parse(r#"{"cmd":"remove_pip","pip":1}"#), Command::RemovePip { pip: 1 });
        let keyed = Pip { key: Key { on: true, color: [0, 0, 255], ..Default::default() }, ..Default::default() };
        assert_eq!(parse(r#"{"cmd":"set_pip","pip":1,"key":{"on":true,"color":[0,0,255]}}"#), Command::SetPip { pip: 1, config: keyed });
        assert_eq!(parse(r#"{"cmd":"load_memory","memory":2}"#), Command::LoadMemory { memory: 2, scene: false });
        assert_eq!(parse(r#"{"cmd":"save_memory","name":"Gala"}"#), Command::SaveMemory { memory: None, name: "Gala".into() });
        assert_eq!(parse(r#"{"cmd":"title","title":3}"#), Command::Title { title: Some(3) });
        assert_eq!(parse(r#"{"cmd":"title"}"#), Command::Title { title: None });
        assert_eq!((FileKind::of("a.b.JPG"), FileKind::of("x.MOV"), FileKind::of("mp4")), (Some(FileKind::Image), Some(FileKind::Video), None));
        assert_eq!(parse(r#"{"cmd":"turn_page","by":-1}"#), Command::TurnPage { input: None, by: -1 });
        assert_eq!(parse(r#"{"cmd":"set_page","input":2,"page":7}"#), Command::SetPage { input: Some(2), page: 7 });
        let pdf = |page| Kind::Pdf { path: "/a.pdf".into(), page };
        assert_eq!(parse(r#"{"cmd":"set_input","input":1,"name":"","source":{"type":"pdf","path":"/a.pdf"}}"#), Command::SetInput { input: 1, name: String::new(), source: pdf(1) });
        assert!(pdf(1).same(&pdf(9)) && pdf(1) != pdf(9) && !pdf(1).same(&Kind::None));
        assert_eq!(parse(r#"{"cmd":"set_ndi","bus":"program","on":true}"#), Command::SetNdi { bus: Bus::Program, on: true });
        assert_eq!(parse(r#"{"cmd":"set_input","input":1,"name":"A","source":{"type":"capture","device":"/dev/video0"}}"#), Command::SetInput { input: 1, name: "A".into(), source: Kind::Capture { device: "/dev/video0".into() } });
    }
}
