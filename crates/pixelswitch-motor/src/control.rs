//! The control port: JSON lines over TCP. One thread per connection reads and another
//! writes, so a slow or silent client never holds up the engine.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, sync_channel};
use std::time::Duration;

use anyhow::Context;
use pixelswitch_proto::{Bus, Command, Event, OutputState};
use tracing::{info, warn};

/// Longest order accepted.
const LINE_MAX: u64 = 64 * 1024;

pub enum Msg {
    Join(u64, Client),
    Leave(u64),
    Order(u64, Command),
    Bad(u64, String),
    Monitors(Vec<OutputState>),
    /// Someone closed the window of this output, on its own monitor.
    Closed(String),
    Quit,
}

pub struct Client {
    out: SyncSender<Arc<str>>,
    stream: TcpStream,
    /// Lines waiting to be written.
    waiting: Arc<AtomicUsize>,
    pub view: Option<Bus>,
    /// It wants the sound levels.
    pub meters: bool,
    /// It is on this computer.
    pub local: bool,
}

impl Client {
    /// False: it does not keep up, or it is gone.
    pub fn send(&self, line: Arc<str>) -> bool {
        self.waiting.fetch_add(1, Ordering::Relaxed);
        self.out.try_send(line).is_ok()
    }

    pub fn tell(&self, event: &Event) -> bool {
        self.send(line(event))
    }

    /// Whether another live picture may go: they are skipped, never piled up.
    pub fn free(&self) -> bool {
        self.waiting.load(Ordering::Relaxed) < 2
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

pub fn line(event: &Event) -> Arc<str> {
    (serde_json::to_string(event).expect("siempre es JSON") + "\n").into()
}

pub fn listen(addr: SocketAddr, tx: Sender<Msg>) -> anyhow::Result<()> {
    let listener = TcpListener::bind(addr).with_context(|| format!("no se puede escuchar en {addr} (¿hay otra mesa en marcha?)"))?;
    info!("control en {addr}");
    if !addr.ip().is_loopback() {
        warn!("el control está abierto a la red y no pide contraseña: solo en redes de confianza");
    }
    static NEXT: AtomicU64 = AtomicU64::new(1);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            if let Err(e) = welcome(stream, NEXT.fetch_add(1, Ordering::Relaxed), &tx) {
                warn!("conexión de control: {e:#}");
            }
        }
    });
    Ok(())
}

fn welcome(stream: TcpStream, id: u64, tx: &Sender<Msg>) -> anyhow::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let (reader, writer) = (stream.try_clone()?, stream.try_clone()?);
    let local = stream.peer_addr()?.ip().to_canonical().is_loopback();
    let (out, lines) = sync_channel(64);
    let waiting = Arc::new(AtomicUsize::new(0));
    tx.send(Msg::Join(id, Client { out, stream, waiting: waiting.clone(), view: None, meters: false, local }))?;
    std::thread::spawn(move || write(writer, &lines, &waiting));
    let tx = tx.clone();
    std::thread::spawn(move || {
        read(reader, id, &tx);
        let _ = tx.send(Msg::Leave(id));
    });
    Ok(())
}

fn write(mut stream: TcpStream, lines: &Receiver<Arc<str>>, waiting: &AtomicUsize) {
    while let Ok(line) = lines.recv() {
        if stream.write_all(line.as_bytes()).is_err() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
            return;
        }
        waiting.fetch_sub(1, Ordering::Relaxed);
    }
}

fn read(stream: TcpStream, id: u64, tx: &Sender<Msg>) {
    let mut reader = BufReader::new(stream);
    let mut text = Vec::new();
    loop {
        text.clear();
        match reader.by_ref().take(LINE_MAX).read_until(b'\n', &mut text) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if text.len() as u64 == LINE_MAX {
            return;
        }
        if text.trim_ascii().is_empty() {
            continue;
        }
        let msg = match serde_json::from_slice(&text) {
            Ok(c) => Msg::Order(id, c),
            Err(e) => Msg::Bad(id, format!("orden no válida: {e}")),
        };
        if tx.send(msg).is_err() {
            return;
        }
    }
}
