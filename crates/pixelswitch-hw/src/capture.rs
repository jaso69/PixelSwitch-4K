//! Video capture devices (HDMI/SDI capture cards, webcams) via GStreamer's device monitor.
//!
//! The device monitor abstracts V4L2 (Linux), Media Foundation (Windows) and
//! vendor SDKs that ship a device provider (e.g. DeckLink), so no capture card
//! vendor needs special code here.

use std::collections::BTreeMap;

use gstreamer as gst;
use gst::prelude::*;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct CaptureDevice {
    pub name: String,
    /// Capture API: `v4l2`, `mediafoundation`, `kernelstreaming`, `decklink`...
    pub api: String,
    /// Device node or identifier, e.g. `/dev/video0`.
    pub path: Option<String>,
    pub driver: Option<String>,
    /// Bus location (PCIe slot or USB port); used later to pair cards with GPUs.
    pub bus: Option<String>,
    /// Largest resolution and highest frame rate per pixel format, e.g. `YUY2 1280x720 @30`.
    pub formats: Vec<String>,
}

/// Device types that re-expose hardware already listed by a direct API (PipeWire
/// even reports `device.api=v4l2` for the cameras it wraps).
const INDIRECT_TYPES: [&str; 2] = ["PipeWire", "Libcamera"];

/// Prefix of the path of a device read through Windows kernel streaming, the API under
/// DirectShow: WDM cards may be there and not in Media Foundation.
pub const KS: &str = "ks:";

pub fn probe_capture() -> Vec<CaptureDevice> {
    let monitor = gst::DeviceMonitor::new();
    monitor.add_filter(Some("Video/Source"), None);
    // PipeWire hides the V4L2 provider by default; we want direct access to the hardware.
    monitor.set_show_all_devices(true);
    if monitor.start().is_err() {
        return Vec::new();
    }
    let devices = monitor.devices();
    monitor.stop();

    devices
        .iter()
        .filter_map(|dev| {
            let type_name = dev.type_().name();
            if INDIRECT_TYPES.iter().any(|t| type_name.contains(t)) {
                return None;
            }
            let formats = dev.caps().map(|c| summarize_formats(&c)).unwrap_or_default();
            // The kernel streaming provider gives no properties: only its path.
            if type_name == "GstKsDevice" {
                let path = dev.property::<Option<String>>("path")?;
                return Some(CaptureDevice {
                    name: dev.display_name().to_string(),
                    api: "kernelstreaming".into(),
                    path: Some(format!("{KS}{path}")),
                    driver: None,
                    bus: None,
                    formats,
                });
            }
            let props = dev.properties();
            let get = |key: &str| props.as_ref().and_then(|p| p.get::<String>(key).ok());
            let api = get("device.api").unwrap_or_else(|| "desconocida".into());
            Some(CaptureDevice {
                name: dev.display_name().to_string(),
                path: get("device.path").or_else(|| get("api.v4l2.path")),
                driver: get("v4l2.device.driver"),
                bus: get("v4l2.device.bus_info"),
                formats,
                api,
            })
        })
        .collect()
}

/// Collapses a device's caps to one line per pixel format: max size and max frame rate.
fn summarize_formats(caps: &gst::Caps) -> Vec<String> {
    let mut best: BTreeMap<String, (i32, i32, i32)> = BTreeMap::new();
    for s in caps.iter() {
        let format = match s.name().as_str() {
            // DMA_DRM means the device can export dmabufs: the zero-copy path to the GPU.
            "video/x-raw" => match s.get::<String>("format") {
                Ok(f) if f == "DMA_DRM" => {
                    format!("{} (dmabuf)", s.get::<String>("drm-format").unwrap_or_default())
                }
                Ok(f) => f,
                Err(_) => "raw".into(),
            },
            "image/jpeg" => "MJPG".into(),
            other => other.trim_start_matches("video/x-").to_uppercase(),
        };
        let (Some(w), Some(h)) = (max_int(s, "width"), max_int(s, "height")) else {
            continue;
        };
        let fps = max_fps(s);
        let entry = best.entry(format).or_insert((0, 0, 0));
        if w * h > entry.0 * entry.1 {
            *entry = (w, h, fps);
        } else if w * h == entry.0 * entry.1 {
            entry.2 = entry.2.max(fps);
        }
    }
    best.into_iter()
        .map(|(f, (w, h, fps))| if fps > 0 { format!("{f} {w}x{h} @{fps}") } else { format!("{f} {w}x{h}") })
        .collect()
}

/// Largest value of an integer field that may be fixed, a list or a range.
fn max_int(s: &gst::StructureRef, field: &str) -> Option<i32> {
    if let Ok(v) = s.get::<i32>(field) {
        return Some(v);
    }
    if let Ok(list) = s.get::<gst::List>(field) {
        return list.iter().filter_map(|v| v.get::<i32>().ok()).max();
    }
    s.get::<gst::IntRange<i32>>(field).ok().map(|r| r.max())
}

fn max_fps(s: &gst::StructureRef) -> i32 {
    let as_int = |f: gst::Fraction| if f.denom() == 0 { 0 } else { f.numer() / f.denom() };
    if let Ok(f) = s.get::<gst::Fraction>("framerate") {
        return as_int(f);
    }
    if let Ok(list) = s.get::<gst::List>("framerate") {
        return list.iter().filter_map(|v| v.get::<gst::Fraction>().ok()).map(as_int).max().unwrap_or(0);
    }
    if let Ok(range) = s.get::<gst::FractionRange>("framerate") {
        return as_int(range.max());
    }
    0
}
