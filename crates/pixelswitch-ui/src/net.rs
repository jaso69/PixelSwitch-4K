//! The connection to the engine: a thread reads, and connects again every second while
//! there is nobody on the other side.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use eframe::egui::{self, ColorImage};
use pixelswitch_proto::{Bus, Command, Device, Event, SoundDevice, State};

use crate::files::Listing;

pub enum Net {
    State(Box<State>),
    Picture(Bus, ColorImage),
    /// Video, and sound in and out.
    Devices(Vec<Device>, Vec<SoundDevice>, Vec<SoundDevice>),
    Levels(Vec<[f32; 2]>, [f32; 2]),
    Files(Listing),
    /// Of that file; the ones that cannot be made do not come.
    Thumb(String, ColorImage),
    Error(String),
    Gone,
}

pub struct Link {
    stream: Arc<Mutex<Option<TcpStream>>>,
    pub rx: Receiver<Net>,
}

impl Link {
    pub fn start(addr: String, ctx: egui::Context) -> Link {
        let (tx, rx) = channel();
        let stream = Arc::new(Mutex::new(None));
        let shared = stream.clone();
        std::thread::spawn(move || {
            loop {
                let _ = session(&addr, &shared, &tx, &ctx);
                *shared.lock().unwrap() = None;
                if tx.send(Net::Gone).is_err() {
                    return;
                }
                ctx.request_repaint();
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        Link { stream, rx }
    }

    pub fn send(&self, order: &Command) {
        if let Some(s) = self.stream.lock().unwrap().as_mut() {
            let _ = write(s, order);
        }
    }
}

fn write(s: &mut TcpStream, order: &Command) -> std::io::Result<()> {
    s.write_all((serde_json::to_string(order)? + "\n").as_bytes())
}

fn decode(jpeg: &str) -> Result<ColorImage, Box<dyn std::error::Error>> {
    let data = base64::engine::general_purpose::STANDARD.decode(jpeg)?;
    let rgb = image::load_from_memory_with_format(&data, image::ImageFormat::Jpeg)?.into_rgb8();
    Ok(ColorImage::from_rgb([rgb.width() as usize, rgb.height() as usize], rgb.as_raw()))
}

fn session(addr: &str, shared: &Mutex<Option<TcpStream>>, tx: &Sender<Net>, ctx: &egui::Context) -> Result<(), Box<dyn std::error::Error>> {
    let to = addr.to_socket_addrs()?.next().ok_or("dirección no válida")?;
    let mut stream = TcpStream::connect_timeout(&to, Duration::from_secs(3))?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    // The engine says something every second: silence is a cut cable.
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    write(&mut stream, &Command::View { bus: Some(Bus::Multiview) })?;
    write(&mut stream, &Command::Meters { on: true })?;
    write(&mut stream, &Command::Scan)?;
    let reader = BufReader::new(stream.try_clone()?);
    *shared.lock().unwrap() = Some(stream);
    for line in reader.lines() {
        let msg = match serde_json::from_str(&line?)? {
            Event::State(s) => Net::State(s),
            Event::Devices { devices, sound_inputs, sound_outputs } => Net::Devices(devices, sound_inputs, sound_outputs),
            Event::Levels { channels, master } => Net::Levels(channels, master),
            Event::Error { message } => Net::Error(message),
            Event::Picture { bus, jpeg } => {
                Net::Picture(bus, decode(&jpeg)?)
            }
            Event::Files { dir, up, places, entries, trouble } => Net::Files(Listing { dir, up, places, entries, trouble }),
            Event::Thumb { path, jpeg: Some(jpeg) } => Net::Thumb(path, decode(&jpeg)?),
            Event::Thumb { jpeg: None, .. } => continue,
        };
        tx.send(msg)?;
        ctx.request_repaint();
    }
    Ok(())
}
