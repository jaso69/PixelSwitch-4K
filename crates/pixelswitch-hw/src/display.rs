//! Display outputs (connectors and monitors) per GPU.

use serde::Serialize;

/// A device that drives display outputs (a DRM card on Linux).
#[derive(Debug, Clone, Serialize)]
pub struct DisplayDevice {
    /// Kernel node, e.g. `card0`.
    pub node: String,
    /// Render node for headless GPU work, e.g. `renderD128`.
    pub render_node: Option<String>,
    pub kernel_driver: String,
    pub pci: Option<String>,
    /// The firmware used this GPU for the boot console.
    pub boot_vga: bool,
    pub connectors: Vec<Connector>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Connector {
    /// e.g. `DP-5`, `HDMI-A-1`, `eDP-1`.
    pub name: String,
    pub connected: bool,
    /// Modes the monitor advertises, preferred mode first.
    pub modes: Vec<String>,
    pub monitor: Option<Monitor>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Monitor {
    /// Three-letter PNP manufacturer code from EDID.
    pub manufacturer: String,
    pub model: Option<String>,
    pub serial: Option<String>,
}

#[cfg(target_os = "linux")]
pub use linux::probe_displays;

#[cfg(not(target_os = "linux"))]
pub fn probe_displays() -> anyhow::Result<Vec<DisplayDevice>> {
    // TODO: enumerate adapters and outputs through DXGI on Windows.
    Ok(Vec::new())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::Path;

    use super::*;

    const DRM: &str = "/sys/class/drm";

    fn read(path: impl AsRef<Path>) -> Option<String> {
        fs::read_to_string(path).ok().map(|s| s.trim().to_string())
    }

    /// PCI address of the device behind a DRM node, from the `device` symlink.
    fn pci_of(node_dir: &Path) -> Option<String> {
        let target = fs::read_link(node_dir.join("device")).ok()?;
        let name = target.file_name()?.to_str()?.to_string();
        // PCI addresses look like 0000:01:00.0; anything else (USB, platform) is ignored.
        (name.len() == 12 && name.as_bytes()[4] == b':').then_some(name)
    }

    pub fn probe_displays() -> anyhow::Result<Vec<DisplayDevice>> {
        let mut names: Vec<String> = fs::read_dir(DRM)?
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        names.sort();

        let mut devices = Vec::new();
        for card in names.iter().filter(|n| n.starts_with("card") && !n.contains('-')) {
            let dir = Path::new(DRM).join(card);
            let pci = pci_of(&dir);
            let kernel_driver = fs::read_link(dir.join("device/driver"))
                .ok()
                .and_then(|p| p.file_name()?.to_str().map(str::to_string))
                .unwrap_or_default();
            let render_node = names
                .iter()
                .find(|n| n.starts_with("renderD") && pci.is_some() && pci_of(&Path::new(DRM).join(n)) == pci)
                .cloned();

            let prefix = format!("{card}-");
            let connectors = names
                .iter()
                .filter_map(|n| n.strip_prefix(&prefix).map(|c| (n, c)))
                .map(|(full, name)| connector(&Path::new(DRM).join(full), name))
                .collect();

            devices.push(DisplayDevice {
                node: card.clone(),
                render_node,
                kernel_driver,
                pci,
                boot_vga: read(dir.join("device/boot_vga")).as_deref() == Some("1"),
                connectors,
            });
        }
        Ok(devices)
    }

    fn connector(dir: &Path, name: &str) -> Connector {
        let connected = read(dir.join("status")).as_deref() == Some("connected");
        let mut modes: Vec<String> = Vec::new();
        for m in read(dir.join("modes")).unwrap_or_default().lines() {
            if !modes.iter().any(|x| x == m) {
                modes.push(m.to_string());
            }
        }
        let monitor = fs::read(dir.join("edid")).ok().and_then(|e| parse_edid(&e));
        Connector { name: name.to_string(), connected, modes, monitor }
    }

    /// Extracts manufacturer, model name and serial from an EDID 1.x base block.
    fn parse_edid(edid: &[u8]) -> Option<Monitor> {
        if edid.len() < 128 || edid[..8] != [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0] {
            return None;
        }
        let id = u16::from_be_bytes([edid[8], edid[9]]);
        let letter = |shift: u16| (b'A' - 1 + ((id >> shift) & 0x1f) as u8) as char;
        let manufacturer = [letter(10), letter(5), letter(0)].iter().collect();

        let (mut model, mut serial) = (None, None);
        for off in [54, 72, 90, 108] {
            let d = &edid[off..off + 18];
            if d[..3] != [0, 0, 0] {
                continue; // detailed timing, not a text descriptor
            }
            let text = String::from_utf8_lossy(&d[5..18])
                .split('\n')
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            match d[3] {
                0xfc if !text.is_empty() => model = Some(text),
                0xff if !text.is_empty() => serial = Some(text),
                _ => {}
            }
        }
        Some(Monitor { manufacturer, model, serial })
    }
}
