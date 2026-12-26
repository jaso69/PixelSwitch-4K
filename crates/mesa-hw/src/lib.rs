//! Hardware discovery without tying to any manufacturer. `capture.rs` and `display.rs`
//! are copies of the ones in RPG-Wall's `wall-hw` (0.1.33).

mod capture;
mod display;

pub use capture::{CaptureDevice, KS, probe_capture};
pub use display::{Connector, DisplayDevice, Monitor, probe_displays};
