//! The connection to the engine: a thread reads, and connects again every second while
//! there is nobody on the other side.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use eframe::egui::{self, ColorImage};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::{lock, Bus, Command, Device, Event, SoundDevice, State};

use crate::files::Listing;
use crate::surface;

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
    /// It asks for the password. With what happened to the last one, if there was one.
    Locked(Option<String>),
    /// It does not let anybody in, and why.
    Denied(String),
    Gone,
}

/// How a connection ended.
enum End {
    Cut,
    /// Nothing to do until someone writes the password.
    Locked,
}

pub struct Link {
    password: Arc<Mutex<Option<String>>>,
    stream: Arc<Mutex<Option<TcpStream>>>,
    pub rx: Receiver<Net>,
}

impl Link {
    /// `ctx`: None, without pictures or levels: nobody looks. `surface`: the buttons, which
    /// have to know the state too.
    pub fn start(addr: String, ctx: Option<egui::Context>, surface: Sender<surface::In>) -> Link {
        let (tx, rx) = channel();
        let stream = Arc::new(Mutex::new(None));
        let password = Arc::new(Mutex::new(None));
        let (shared, known) = (stream.clone(), password.clone());
        std::thread::spawn(move || {
            loop {
                let end = session(&addr, &shared, &known, &tx, ctx.as_ref(), &surface).unwrap_or(End::Cut);
                *shared.lock().unwrap() = None;
                let _ = surface.send(surface::In::Gone);
                if tx.send(Net::Gone).is_err() {
                    return;
                }
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
                std::thread::sleep(Duration::from_millis(if matches!(end, End::Locked) { 0 } else { 1000 }));
                while matches!(end, End::Locked) && known.lock().unwrap().is_none() {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
        Link { password, stream, rx }
    }

    /// Kept only while the program is open, to come in again if the connection is cut.
    pub fn open(&self, password: String) {
        *self.password.lock().unwrap() = Some(password);
    }

    /// To send from another thread.
    pub fn order(&self) -> Box<dyn Fn(&Command) + Send> {
        let stream = self.stream.clone();
        Box::new(move |order| {
            if let Some(s) = stream.lock().unwrap().as_mut() {
                let _ = write(s, order);
            }
        })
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

fn session(addr: &str, shared: &Mutex<Option<TcpStream>>, password: &Mutex<Option<String>>, tx: &Sender<Net>, ctx: Option<&egui::Context>, surface: &Sender<surface::In>) -> Result<End, Box<dyn std::error::Error>> {
    let to = addr.to_socket_addrs()?.next().ok_or(tr("dirección no válida", "invalid address"))?;
    let stream = TcpStream::connect_timeout(&to, Duration::from_secs(3))?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    // The engine says something every second: silence is a cut cable.
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let reader = BufReader::new(stream.try_clone()?);
    // Until it is in: nothing else is listened to.
    let mut waiting = Some(stream);
    for line in reader.lines() {
        let msg = match serde_json::from_str(&line?)? {
            Event::Locked { salt, rounds, nonce } => {
                let known = password.lock().unwrap().clone();
                let (Some(p), Some(s)) = (known, &mut waiting) else {
                    tx.send(Net::Locked(None))?;
                    return Ok(End::Locked);
                };
                write(s, &Command::Login { password: None, proof: Some(lock::prove(&p, &salt, rounds, &nonce)) })?;
                continue;
            }
            Event::Denied { message, wrong: true } => {
                *password.lock().unwrap() = None;
                tx.send(Net::Locked(Some(message)))?;
                return Ok(End::Locked);
            }
            Event::Denied { message, .. } => {
                tx.send(Net::Denied(message))?;
                return Ok(End::Cut);
            }
            Event::State(s) => {
                // The first: it is in.
                if let Some(mut stream) = waiting.take() {
                    if ctx.is_some() {
                        write(&mut stream, &Command::View { bus: Some(Bus::Multiview) })?;
                        write(&mut stream, &Command::Meters { on: true })?;
                        write(&mut stream, &Command::Scan)?;
                    }
                    *shared.lock().unwrap() = Some(stream);
                }
                let _ = surface.send(surface::In::State(s.clone()));
                Net::State(s)
            }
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
        if let Some(c) = ctx {
            c.request_repaint();
        }
    }
    Ok(End::Cut)
}
