//! What the engine (`pixelswitch motor`) and whoever controls it say to each other: one JSON object
//! per line over TCP, both ways. Inputs and auxiliaries are numbered from 1, as on the
//! buttons, so that a room controller can be programmed by reading the panel.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

pub const INPUTS: usize = 8;
pub const AUXES: usize = 4;
/// Sound channels: one for each input, and two of their own.
pub const CHANNELS: usize = INPUTS + 2;
/// A fader down here is closed.
pub const SILENCE_DB: f32 = -60.0;
pub const GAIN_MAX_DB: f32 = 12.0;
pub const DELAY_MAX_MS: u32 = 1000;
pub const PORT: u16 = 7410;
pub const MAX_MS: u32 = 10_000;

/// A picture that can be sent somewhere. In JSON: `"program"`, `"input3"`, `"aux1"`…
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Bus {
    Black,
    Program,
    Preview,
    Multiview,
    Input(usize),
    Aux(usize),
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
            _ => match (s.strip_prefix("input"), s.strip_prefix("aux")) {
                (Some(n), _) => number(n, INPUTS).map(Bus::Input),
                (_, Some(n)) => number(n, AUXES).map(Bus::Aux),
                _ => None,
            },
        };
        bus.ok_or_else(|| format!("no existe la señal «{s}»"))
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
        write!(f, "{}×{} a {rate} fps", self.width, self.height)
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
    /// A capture card or webcam: `/dev/videoN`.
    Capture { device: String },
    /// A video file, played in a loop.
    Video { path: String },
    Image { path: String },
    /// A network stream: `rtsp://`, `srt://`, `http://`…
    Stream { uri: String },
    /// An NDI source, by its whole name: `COMPUTER (source)`.
    Ndi { source: String },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InputConfig {
    pub name: String,
    #[serde(default)]
    pub source: Kind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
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
            Effect::Mix => "Mezcla",
            Effect::WipeRight => "Cortinilla horiz.",
            Effect::WipeDown => "Cortinilla vert.",
            Effect::Circle => "Círculo",
            Effect::Dip => "Por negro",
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputState {
    /// Connector name: `HDMI-A-1`, `DP-5`…
    pub monitor: String,
    pub width: u32,
    pub height: u32,
    pub hz: f64,
    pub connected: bool,
    /// None: the mixer leaves that monitor alone.
    pub bus: Option<Bus>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub fps: f64,
    /// CPU time to make a frame, in milliseconds: average and worst of the last second.
    pub frame_ms: f64,
    pub worst_ms: f64,
    /// Frames not made on time since the engine started.
    pub lost: u64,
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
    SetInput { input: usize, name: String, source: Kind },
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
    /// Live picture of a bus for this connection (None: no more).
    View { bus: Option<Bus> },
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
    /// Highest since the last ones, in dB, left and right: the channels, and the mix.
    Levels { channels: Vec<[f32; 2]>, master: [f32; 2] },
    /// JPEG in base64.
    Picture { bus: Bus, jpeg: String },
    Error { message: String },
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
        for b in [Bus::Black, Bus::Program, Bus::Preview, Bus::Multiview, Bus::Input(8), Bus::Aux(4)] {
            assert_eq!(b.to_string().parse(), Ok(b));
        }
        for bad in ["input0", "input9", "aux5", "input", "pgm", ""] {
            assert!(bad.parse::<Bus>().is_err(), "{bad}");
        }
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
        assert_eq!(parse(r#"{"cmd":"set_ndi","bus":"program","on":true}"#), Command::SetNdi { bus: Bus::Program, on: true });
        assert_eq!(parse(r#"{"cmd":"set_input","input":1,"name":"A","source":{"type":"capture","device":"/dev/video0"}}"#), Command::SetInput { input: 1, name: "A".into(), source: Kind::Capture { device: "/dev/video0".into() } });
    }
}
