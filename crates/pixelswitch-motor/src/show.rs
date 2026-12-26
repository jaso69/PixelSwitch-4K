//! What is kept from one day to the next: `~/.config/pixelswitch/pixelswitch.json`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context;
use pixelswitch_proto::{Bus, Format, INPUTS, InputConfig, Kind, Pattern};
use serde::{Deserialize, Serialize};

use crate::mixer::Mixer;

/// How the names of the test windows begin: they are among the outputs, but not kept.
pub const TEST_WINDOW: &str = "ventana ";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Show {
    pub format: Format,
    pub inputs: Vec<InputConfig>,
    /// What each monitor shows, by connector.
    pub outputs: BTreeMap<String, Bus>,
    /// What is sent by NDI.
    pub ndi: Vec<Bus>,
    pub mixer: Mixer,
}

impl Default for Show {
    fn default() -> Show {
        let input = |name: &str, source| InputConfig { name: name.into(), source };
        let mut inputs = vec![
            input("Barras", Kind::Pattern { pattern: Pattern::Bars }),
            input("Movimiento", Kind::Pattern { pattern: Pattern::Ball }),
        ];
        inputs.resize_with(INPUTS, Default::default);
        // No outputs: the first time, no monitor is taken without asking.
        Show { format: Format::default(), inputs, outputs: BTreeMap::new(), ndi: Vec::new(), mixer: Mixer::default() }
    }
}

pub fn default_path() -> anyhow::Result<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(std::env::var_os("HOME").context("no hay carpeta personal (HOME)")?).join(".config"),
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
        let mut show: Show = serde_json::from_slice(&text).with_context(|| format!("{} no se entiende; corrígelo o quítalo", path.display()))?;
        show.inputs.resize_with(INPUTS, Default::default);
        show.mixer.repair();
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
