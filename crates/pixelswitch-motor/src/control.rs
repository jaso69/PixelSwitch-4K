//! The control port: JSON lines over TCP. One thread per connection reads and another
//! writes, so a slow or silent client never holds up the engine.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::lock::{Lock, random};
use pixelswitch_proto::{Bus, Command, Event, OutputState, PORT};
use tracing::{error, info, warn};

use crate::input::lock;
use crate::show::Remote;

/// Longest order accepted.
const LINE_MAX: u64 = 64 * 1024;
/// Before the password.
const LOGIN_MAX: usize = 1024;
const LOGIN_TIME: Duration = Duration::from_secs(20);
const WRONG_WAIT: Duration = Duration::from_secs(1);
const KNOCKING_MAX: usize = 4;
const KNOCKING_ALL: usize = 64;

pub enum Msg {
    Join(u64, Client),
    Leave(u64),
    Order(u64, Command),
    Bad(u64, String),
    /// Open or not, and the new password, already made into what is kept.
    Remote(u64, bool, Option<Lock>),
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
    /// What let it in; None: it is on this computer.
    pub pass: Option<Lock>,
}

impl Client {
    pub fn local(&self) -> bool {
        self.pass.is_none()
    }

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

/// The door: where it listens, and with what password.
pub struct Control {
    tx: Sender<Msg>,
    lock: Arc<Mutex<Option<Lock>>>,
    /// Said when starting the engine; None: here, or everywhere if it is open.
    fixed: Option<SocketAddr>,
    listening: Option<(SocketAddr, TcpListener, JoinHandle<()>)>,
}

impl Control {
    pub fn start(fixed: Option<SocketAddr>, remote: &Remote, tx: Sender<Msg>) -> anyhow::Result<Control> {
        let mut c = Control { tx, lock: Arc::new(Mutex::new(remote.lock.clone())), fixed, listening: None };
        c.listen(c.place(remote.open))?;
        Ok(c)
    }

    fn place(&self, open: bool) -> SocketAddr {
        self.fixed.unwrap_or_else(|| if open { (Ipv4Addr::UNSPECIFIED, PORT) } else { (Ipv4Addr::LOCALHOST, PORT) }.into())
    }

    pub fn fixed(&self) -> bool {
        self.fixed.is_some()
    }

    /// Whether others can reach it.
    pub fn open(&self) -> bool {
        self.listening.as_ref().is_some_and(|l| !l.0.ip().is_loopback())
    }

    pub fn set(&mut self, remote: &Remote) -> Result<(), String> {
        let known = std::mem::replace(&mut *lock(&self.lock), remote.lock.clone());
        let to = self.place(remote.open);
        let Some(before) = self.listening.as_ref().map(|l| l.0) else { return Ok(()) };
        if before == to {
            return Ok(());
        }
        self.stop();
        self.listen(to).map_err(|e| {
            if let Err(e) = self.listen(before) {
                error!("el control se ha quedado cerrado: {e:#}");
            }
            *lock(&self.lock) = known;
            format!("{e:#}")
        })
    }

    /// Those already connected go on.
    fn stop(&mut self) {
        if let Some((_, listener, thread)) = self.listening.take() {
            // SAFETY: a plain system call on a descriptor that is open. It wakes the thread.
            unsafe { libc::shutdown(listener.as_raw_fd(), libc::SHUT_RDWR) };
            drop(listener);
            let _ = thread.join();
        }
    }

    fn listen(&mut self, addr: SocketAddr) -> anyhow::Result<()> {
        let listener = TcpListener::bind(addr).with_context(|| t!("no se puede escuchar en {addr} (¿hay otra mesa en marcha?)", "cannot listen on {addr} (is there another mixer running?)"))?;
        info!("control en {addr}");
        if !addr.ip().is_loopback() && lock(&self.lock).is_none() {
            warn!("sin contraseña no entra nadie de fuera: ponla en «Salidas y formato» o con «pixelswitch red abrir»");
        }
        let (tx, lock, ours) = (self.tx.clone(), self.lock.clone(), listener.try_clone()?);
        let thread = std::thread::spawn(move || {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            loop {
                match ours.accept() {
                    Ok((stream, _)) => {
                        let (tx, lock) = (tx.clone(), lock.clone());
                        std::thread::spawn(move || {
                            if let Err(e) = welcome(stream, NEXT.fetch_add(1, Ordering::Relaxed), &tx, &lock) {
                                warn!("conexión de control: {e:#}");
                            }
                        });
                    }
                    // Woken by `stop`.
                    Err(e) if e.raw_os_error() == Some(libc::EINVAL) => return,
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        });
        self.listening = Some((addr, listener, thread));
        Ok(())
    }
}

/// This computer's address on the network, by the way out it would take. Nothing is sent.
pub fn address() -> Option<String> {
    let s = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    Some(s.local_addr().ok()?.ip()).filter(|ip| !ip.is_unspecified() && !ip.is_loopback()).map(|ip| ip.to_string())
}

/// Those who have not said the password yet, by where they come from: one computer cannot
/// leave the others out, nor all of them fill this one.
static KNOCKING: Mutex<BTreeMap<IpAddr, usize>> = Mutex::new(BTreeMap::new());

struct Knock(IpAddr);

impl Knock {
    fn new(from: IpAddr) -> Option<Knock> {
        let mut all = lock(&KNOCKING);
        let here = all.get(&from).copied().unwrap_or(0);
        if here >= KNOCKING_MAX || all.values().sum::<usize>() >= KNOCKING_ALL {
            return None;
        }
        all.insert(from, here + 1);
        Some(Knock(from))
    }
}

impl Drop for Knock {
    fn drop(&mut self) {
        let mut all = lock(&KNOCKING);
        if let Some(n) = all.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                all.remove(&self.0);
            }
        }
    }
}

/// A short line before `until`.
fn line_by(reader: &mut BufReader<TcpStream>, until: Instant) -> anyhow::Result<Vec<u8>> {
    let mut text = Vec::new();
    loop {
        let left = until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).context("no ha dicho la contraseña a tiempo")?;
        reader.get_ref().set_read_timeout(Some(left))?;
        let some = reader.fill_buf().context("no ha dicho la contraseña")?;
        ensure!(!some.is_empty(), "se ha ido sin decir la contraseña");
        let end = some.iter().position(|b| *b == b'\n');
        let n = end.map_or(some.len(), |e| e + 1);
        text.extend_from_slice(&some[..n]);
        reader.consume(n);
        ensure!(text.len() <= LOGIN_MAX, "eso no es una contraseña");
        if end.is_some() {
            return Ok(text);
        }
    }
}

/// Asks for the password. Some: what it was compared with.
fn login(reader: &mut BufReader<TcpStream>, asked: &Mutex<Option<Lock>>) -> anyhow::Result<Lock> {
    let mut out = reader.get_ref().try_clone()?;
    let mut say = |e: Event| out.write_all(line(&e).as_bytes());
    let Some(wanted) = lock(asked).clone() else {
        say(Event::Denied { message: tr("esa mesa no tiene contraseña: hay que ponerla en su propio equipo, en «Salidas y formato»", "that mixer has no password: it has to be set on its own computer, in “Outputs”").into(), wrong: false })?;
        bail!("no hay contraseña puesta");
    };
    let nonce = random()?;
    say(Event::Locked { salt: wanted.salt.clone(), rounds: wanted.rounds, nonce: nonce.clone() })?;
    let text = line_by(reader, Instant::now() + LOGIN_TIME)?;
    let right = match serde_json::from_slice(&text) {
        Ok(Command::Login { proof: Some(p), .. }) => wanted.proved(&nonce, &p),
        Ok(Command::Login { password: Some(p), .. }) => {
            // One at a time: it is work, and anybody can ask for it.
            static ONE: Mutex<()> = Mutex::new(());
            let _one = lock(&ONE);
            wanted.opens(&p)
        }
        _ => {
            say(Event::Denied { message: tr("falta la contraseña: lo primero es la orden «login»", "the password is missing: the “login” command comes first").into(), wrong: false })?;
            bail!("no ha dicho la contraseña");
        }
    };
    if !right {
        std::thread::sleep(WRONG_WAIT);
        say(Event::Denied { message: tr("esa no es la contraseña", "that is not the password").into(), wrong: true })?;
        bail!("contraseña equivocada");
    }
    Ok(wanted)
}

fn welcome(stream: TcpStream, id: u64, tx: &Sender<Msg>, asked: &Mutex<Option<Lock>>) -> anyhow::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let from = stream.peer_addr()?.ip().to_canonical();
    let (mut reader, writer) = (BufReader::new(stream.try_clone()?), stream.try_clone()?);
    let mut pass = None;
    if !from.is_loopback() {
        // Without a word in the log: there may be thousands.
        let Some(_knock) = Knock::new(from) else { return Ok(()) };
        pass = Some(login(&mut reader, asked).with_context(|| from.to_string())?);
        stream.set_read_timeout(None)?;
        info!("control desde {from}");
    }
    let (out, lines) = sync_channel(64);
    let waiting = Arc::new(AtomicUsize::new(0));
    tx.send(Msg::Join(id, Client { out, stream, waiting: waiting.clone(), view: None, meters: false, pass }))?;
    std::thread::spawn(move || write(writer, &lines, &waiting));
    read(reader, id, tx);
    let _ = tx.send(Msg::Leave(id));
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

fn read(mut reader: BufReader<TcpStream>, id: u64, tx: &Sender<Msg>) {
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
        // A web page open on this computer can send things here, but not without its own
        // headers first: nothing after them is listened to.
        if text.trim_ascii_start().first() != Some(&b'{') {
            let _ = tx.send(Msg::Bad(id, tr("aquí solo se entienden órdenes en JSON, una por línea", "only JSON commands are understood here, one per line").into()));
            return;
        }
        let msg = match serde_json::from_slice(&text) {
            // Here and not in the engine, which would stop while it is made.
            Ok(Command::SetRemote { open, password }) => match password.map(|p| Lock::new(&p)).transpose() {
                Ok(lock) => Msg::Remote(id, open, lock),
                Err(e) => Msg::Bad(id, e),
            },
            Ok(c) => Msg::Order(id, c),
            Err(e) => Msg::Bad(id, t!("orden no válida: {e}", "invalid command: {e}")),
        };
        if tx.send(msg).is_err() {
            return;
        }
    }
}
