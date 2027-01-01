//! What is kept from one day to the next: `~/.config/pixelswitch/pixelswitch.json`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Audio, Bus, CHANNELS, DELAY_MAX_MS, GAIN_MAX_DB, SILENCE_DB, Format, INPUTS, InputConfig, Kind, MEMORIES, Pattern, RecordConfig};
use pixelswitch_proto::lock::Lock;
use serde::{Deserialize, Serialize};

use crate::mixer::Mixer;

/// How the names of the test windows begin: they are among the outputs, but not kept.
pub const TEST_WINDOW: &str = "ventana ";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamConfig {
    pub server: String,
    pub key: String,
    pub kbps: u32,
}

impl Default for StreamConfig {
    fn default() -> StreamConfig {
        StreamConfig { server: String::new(), key: String::new(), kbps: 6000 }
    }
}

impl StreamConfig {
    /// The whole address: with RTMP, the key goes at the end.
    pub fn url(&self) -> String {
        if self.key.is_empty() || self.server.starts_with("srt://") { self.server.clone() } else { format!("{}/{}", self.server.trim_end_matches('/'), self.key) }
    }
}

/// Who may come in from other computers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remote {
    pub open: bool,
    pub lock: Option<Lock>,
}

/// The table as it was: not what belongs to the place (format, monitors, NDI, recordings).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub name: String,
    pub inputs: Vec<InputConfig>,
    pub audio: Audio,
    pub mixer: Mixer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Show {
    pub format: Format,
    pub inputs: Vec<InputConfig>,
    /// What each monitor shows, by connector.
    pub outputs: BTreeMap<String, Bus>,
    /// What is sent by NDI.
    pub ndi: Vec<Bus>,
    pub audio: Audio,
    pub record: RecordConfig,
    pub stream: StreamConfig,
    pub mixer: Mixer,
    /// Shared, because the whole is copied at every order.
    pub memories: Vec<Arc<Memory>>,
    pub remote: Remote,
}

impl Default for Show {
    fn default() -> Show {
        let input = |name: &str, source| InputConfig { name: name.into(), source };
        let mut inputs = vec![
            input(tr("Barras", "Bars"), Kind::Pattern { pattern: Pattern::Bars }),
            input(tr("Movimiento", "Motion"), Kind::Pattern { pattern: Pattern::Ball }),
        ];
        inputs.resize_with(INPUTS, Default::default);
        // No outputs: the first time, no monitor is taken without asking.
        Show { format: Format::default(), inputs, outputs: BTreeMap::new(), ndi: Vec::new(), audio: Audio::default(), record: Default::default(), stream: Default::default(), mixer: Mixer::default(), memories: Vec::new(), remote: Remote::default() }
    }
}

/// Within what the faders reach, whatever is asked for.
pub fn repair(a: &mut Audio) {
    a.master_db = a.master_db.clamp(SILENCE_DB, GAIN_MAX_DB);
    for c in &mut a.channels {
        c.gain_db = c.gain_db.clamp(SILENCE_DB, GAIN_MAX_DB);
        c.delay_ms = c.delay_ms.min(DELAY_MAX_MS);
        c.device = c.device.take().filter(|d| !d.is_empty());
    }
}

pub fn default_path() -> anyhow::Result<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(std::env::var_os("HOME").context(tr("no hay carpeta personal (HOME)", "there is no home folder (HOME)"))?).join(".config"),
    };
    Ok(base.join("pixelswitch/pixelswitch.json"))
}

impl Show {
    pub fn load(path: &Path) -> anyhow::Result<Show> {
        let text = match std::fs::read(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Show::default()),
            Err(e) => return Err(e).with_context(|| path.display().to_string()),
        };
        // Not replaced by the default one: it would be lost on saving.
        let mut show: Show = serde_json::from_slice(&text).with_context(|| t!("{} no se entiende; corrígelo o quítalo", "{} cannot be understood; fix it or remove it", path.display()))?;
        show.inputs.resize_with(INPUTS, Default::default);
        show.mixer.repair();
        show.audio.channels.resize_with(CHANNELS, Default::default);
        repair(&mut show.audio);
        show.memories.truncate(MEMORIES);
        for m in &mut show.memories {
            let m = Arc::make_mut(m);
            m.inputs.resize_with(INPUTS, Default::default);
            m.mixer.repair();
            m.audio.channels.resize_with(CHANNELS, Default::default);
            repair(&mut m.audio);
        }
        if !show.format.valid() {
            show.format = Format::default();
        }
        Ok(show)
    }

    /// Whole or not at all, even if the power goes off. Private: a stream's address may
    /// have a password.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let new = path.with_extension("json.nuevo");
        let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
        let mut kept = self.clone();
        kept.outputs.retain(|name, _| !name.starts_with(TEST_WINDOW));
        file.write_all(&serde_json::to_vec_pretty(&kept)?)?;
        file.sync_all()?;
        std::fs::rename(&new, path)?;
        Ok(())
    }
}
