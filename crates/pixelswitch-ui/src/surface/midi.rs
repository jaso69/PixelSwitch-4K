//! MIDI controllers: all those plugged in are listened to, and told what to light.

use pixelswitch_proto::t;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use serde::{Deserialize, Serialize};

use super::{Action, Bind, In};

const NAME: &str = "PixelSwitch 4K";
/// How often those plugged in or out are looked for.
const LOOK: Duration = Duration::from_secs(1);

/// A button or a fader: the channel, from 0, and its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiKey {
    Note(u8, u8),
    Cc(u8, u8),
    Bend(u8),
}

impl MidiKey {
    pub fn label(self) -> String {
        match self {
            MidiKey::Note(c, n) => t!("nota {n}, canal {}", "note {n}, channel {}", c + 1),
            MidiKey::Cc(c, n) => t!("control {n}, canal {}", "control {n}, channel {}", c + 1),
            MidiKey::Bend(c) => t!("pitch bend, canal {}", "pitch bend, channel {}", c + 1),
        }
    }

    /// And its value, 0 to 1. None: it is something else.
    fn read(m: &[u8]) -> Option<(MidiKey, f32)> {
        let (kind, c) = (m.first()? & 0xf0, m[0] & 0x0f);
        let (a, b) = (*m.get(1)?, *m.get(2)?);
        let v = b as f32 / 127.0;
        match kind {
            0x80 => Some((MidiKey::Note(c, a), 0.0)),
            0x90 => Some((MidiKey::Note(c, a), v)),
            0xb0 => Some((MidiKey::Cc(c, a), v)),
            0xe0 => Some((MidiKey::Bend(c), ((b as u16) << 7 | a as u16) as f32 / 16383.0)),
            _ => None,
        }
    }

    /// `v`: up to 16383.
    fn write(self, v: u16) -> [u8; 3] {
        let (high, low) = ((v >> 7) as u8 & 0x7f, v as u8 & 0x7f);
        match self {
            MidiKey::Note(c, n) => [0x90 | c, n, high],
            MidiKey::Cc(c, n) => [0xb0 | c, n, high],
            MidiKey::Bend(c) => [0xe0 | c, low, high],
        }
    }
}

/// Korg's usual arrangement, for those who have not changed it.
pub fn nanokontrol2(port: &str) -> Vec<Bind> {
    let cc = |n: usize, action| Bind { port: port.into(), key: MidiKey::Cc(0, n as u8), action };
    let mut all = Vec::new();
    for i in 0..8 {
        all.extend([cc(i, Action::Gain(i + 1)), cc(32 + i, Action::Preview(i + 1)), cc(48 + i, Action::Mute(i + 1)), cc(64 + i, Action::Program(i + 1))]);
    }
    all.extend([cc(41, Action::Auto), cc(42, Action::Cut), cc(45, Action::Record), cc(46, Action::Ftb), cc(43, Action::TitlePrevious), cc(44, Action::TitleNext), cc(60, Action::TitleAir), cc(23, Action::Master)]);
    all
}

/// Its name, without the numbers that change every day: «X:X MIDI 1 28:0».
fn steady(name: &str) -> String {
    let name = name.rsplit_once(' ').filter(|(_, n)| n.split_once(':').is_some_and(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok())).map_or(name, |n| n.0);
    // «Client:Port», usually twice the same.
    match name.split_once(':') {
        Some((client, port)) if port.starts_with(client) => port.into(),
        _ => name.into(),
    }
}

/// Those of the system itself, and our own.
fn not_a_device(name: &str) -> bool {
    ["Midi Through", "PipeWire", NAME].iter().any(|n| name.starts_with(n))
}

type Light = (String, MidiKey, u16);

pub fn start(tx: Sender<In>, lights: Receiver<Light>) {
    std::thread::spawn(move || {
        if let Err(e) = run(&tx, &lights) {
            let _ = tx.send(In::Trouble(t!("sin MIDI: {e}", "no MIDI: {e}")));
        }
    });
}

fn run(tx: &Sender<In>, lights: &Receiver<Light>) -> Result<(), Box<dyn std::error::Error>> {
    let (look_in, look_out) = (MidiInput::new(NAME)?, MidiOutput::new(NAME)?);
    // By their number of today: two may have the same name.
    let mut ins: HashMap<String, (String, MidiInputConnection<()>)> = HashMap::new();
    let mut outs: HashMap<String, (String, MidiOutputConnection)> = HashMap::new();
    let mut known: Option<Vec<String>> = None;
    let mut looked: Option<Instant> = None;
    loop {
        if looked.is_none_or(|l| l.elapsed() >= LOOK) {
            looked = Some(Instant::now());
            let found: Vec<_> = look_in.ports().into_iter().filter_map(|p| Some((look_in.port_name(&p).ok()?, p))).filter(|p| !not_a_device(&p.0)).collect();
            ins.retain(|full, _| found.iter().any(|f| &f.0 == full));
            for (full, port) in found {
                if !ins.contains_key(&full) {
                    let mut input = MidiInput::new(NAME)?;
                    input.ignore(Ignore::All);
                    let (name, tx) = (steady(&full), tx.clone());
                    let from = name.clone();
                    if let Ok(c) = input.connect(&port, "entrada", move |_, m, ()| drop(MidiKey::read(m).map(|(k, v)| tx.send(In::Midi(from.clone(), k, v)))), ()) {
                        ins.insert(full, (name, c));
                    }
                }
            }
            let found: Vec<_> = look_out.ports().into_iter().filter_map(|p| Some((look_out.port_name(&p).ok()?, p))).filter(|p| !not_a_device(&p.0)).collect();
            outs.retain(|full, _| found.iter().any(|f| &f.0 == full));
            for (full, port) in found {
                if !outs.contains_key(&full) && let Ok(c) = MidiOutput::new(NAME)?.connect(&port, "luces") {
                    outs.insert(full.clone(), (steady(&full), c));
                }
            }
            let mut names: Vec<String> = ins.values().map(|i| i.0.clone()).collect();
            names.sort();
            names.dedup();
            if known.as_ref() != Some(&names) {
                known = Some(names.clone());
                tx.send(In::Ports(names))?;
            }
        }
        match lights.recv_timeout(LOOK / 4) {
            Ok((port, key, v)) => {
                for (_, c) in outs.values_mut().filter(|o| o.0 == port) {
                    let _ = c.send(&key.write(v));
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
    fn messages() {
        assert_eq!(MidiKey::read(&[0x91, 36, 127]), Some((MidiKey::Note(1, 36), 1.0)));
        assert_eq!(MidiKey::read(&[0x81, 36, 64]), Some((MidiKey::Note(1, 36), 0.0)));
        assert_eq!(MidiKey::read(&[0xe2, 0x7f, 0x7f]), Some((MidiKey::Bend(2), 1.0)));
        assert_eq!((MidiKey::read(&[0xf8]), MidiKey::read(&[]), MidiKey::read(&[0xc0, 4])), (None, None, None));
        assert_eq!((MidiKey::Cc(0, 7).write(16383), MidiKey::Bend(1).write(8192)), ([0xb0, 7, 127], [0xe1, 0, 64]));
        assert_eq!(steady("nanoKONTROL2:nanoKONTROL2 nanoKONTROL2 _ CTRL 28:0"), "nanoKONTROL2 nanoKONTROL2 _ CTRL");
        assert_eq!(steady("X-Touch MINI:MIDI 1 24:0"), "X-Touch MINI:MIDI 1");
        assert_eq!(steady("Sin número"), "Sin número");
    }
}
