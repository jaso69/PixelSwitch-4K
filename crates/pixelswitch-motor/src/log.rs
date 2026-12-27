//! The log, which must neither fill the disk nor hide what matters: with a limit, and
//! what repeats itself is counted instead of written.

use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tracing::{Level, Metadata};
use tracing_subscriber::fmt::MakeWriter;

use crate::input::lock;

/// Of each of the two files: this one and the one before.
const MAX: u64 = 10_000_000;
/// How long the same warning is only counted.
const WINDOW: Duration = Duration::from_secs(60);
/// Different warnings followed at once.
const KNOWN: usize = 200;

struct Seen {
    since: Instant,
    more: u64,
}

/// Warnings of the last minute.
#[derive(Default)]
struct Echoes(HashMap<String, Seen>);

impl Echoes {
    /// Whether it has to be written: it is not one more of the same.
    fn fresh(&mut self, text: &str, now: Instant) -> bool {
        if let Some(s) = self.0.get_mut(text) {
            s.more += 1;
            return false;
        }
        if self.0.len() < KNOWN {
            self.0.insert(text.into(), Seen { since: now, more: 0 });
        }
        true
    }

    /// Those whose time is over, with how many more there were. Those that go on are
    /// followed for another while.
    fn due(&mut self, now: Instant) -> Vec<(String, u64)> {
        let mut told = Vec::new();
        self.0.retain(|text, s| {
            if now.duration_since(s.since) < WINDOW {
                return true;
            }
            if s.more == 0 {
                return false;
            }
            told.push((text.clone(), s.more));
            *s = Seen { since: now, more: 0 };
            true
        });
        told
    }
}

static ECHOES: Mutex<Option<Echoes>> = Mutex::new(None);

/// Where `tracing` writes: each event comes whole, in one go.
struct Out;

struct Line {
    counted: bool,
}

impl<'a> MakeWriter<'a> for Out {
    type Writer = Line;

    fn make_writer(&'a self) -> Line {
        Line { counted: false }
    }

    fn make_writer_for(&'a self, about: &Metadata<'_>) -> Line {
        Line { counted: *about.level() <= Level::WARN }
    }
}

impl Write for Line {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.counted {
            let text = String::from_utf8_lossy(data);
            // Without the time, which is always another.
            let what = text.split_once(' ').map_or(&*text, |t| t.1).trim();
            if !lock(&ECHOES).get_or_insert_default().fresh(what, Instant::now()) {
                return Ok(data.len());
            }
        }
        std::io::stdout().write_all(data)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stdout().flush()
    }
}

/// Starts another file if this one is full. `outs` are the descriptors that write in it:
/// changing them, and not only ours, catches what the libraries in C say too.
fn turn(path: &Path, outs: &[RawFd], max: u64) -> std::io::Result<bool> {
    let there = std::fs::metadata(path)?;
    if there.len() < max {
        return Ok(false);
    }
    for fd in outs {
        // Not to touch a file that somebody else writes.
        let ours = std::fs::metadata(format!("/proc/self/fd/{fd}"))?;
        if (ours.dev(), ours.ino()) != (there.dev(), there.ino()) {
            return Ok(false);
        }
    }
    std::fs::rename(path, path.with_extension("log.anterior"))?;
    let new = File::create(path)?;
    for fd in outs {
        // SAFETY: both are open; the old one is replaced in one step, with nobody left without it.
        if unsafe { libc::dup2(new.as_raw_fd(), *fd) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(true)
}

/// `file`: where the output already goes, when it is a file to be kept small.
pub fn start(file: Option<PathBuf>) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,wgpu_hal=error,wgpu_core=warn,naga=warn".into());
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(Out).init();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let due = lock(&ECHOES).get_or_insert_default().due(Instant::now());
            for (text, more) in due {
                let _ = writeln!(std::io::stdout(), "Otras {more} veces en un minuto: {text}");
            }
            if let Some(path) = &file {
                // Without room or permission there is nothing to be done, nor where to say it.
                let _ = turn(path, &[libc::STDOUT_FILENO, libc::STDERR_FILENO], MAX);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_ones_are_counted() {
        let (mut e, t) = (Echoes::default(), Instant::now());
        assert!(e.fresh("a", t) && e.fresh("b", t));
        assert!(!e.fresh("a", t) && !e.fresh("a", t));
        assert!(e.due(t + WINDOW / 2).is_empty());
        assert_eq!(e.due(t + WINDOW), [("a".into(), 2)]);
        // One goes on being followed, and the other is new again.
        assert!(!e.fresh("a", t + WINDOW) && e.fresh("b", t + WINDOW));
        assert_eq!(e.due(t + WINDOW * 2), [("a".into(), 1)]);
        assert!(e.due(t + WINDOW * 3).is_empty() && e.0.is_empty());
        for i in 0..KNOWN * 2 {
            assert!(e.fresh(&i.to_string(), t));
        }
        assert_eq!(e.0.len(), KNOWN);
    }

    #[test]
    fn a_full_file_gives_way() {
        let dir = std::env::temp_dir().join(format!("pixelswitch-registro-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, before) = (dir.join("motor.log"), dir.join("motor.log.anterior"));
        let mut out = File::create(&path).unwrap();
        let fd = [out.as_raw_fd()];
        out.write_all(b"uno").unwrap();
        assert!(!turn(&path, &fd, 4).unwrap());
        out.write_all(b"dos").unwrap();
        assert!(turn(&path, &fd, 4).unwrap());
        out.write_all(b"tres!").unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();
        assert_eq!((read(&before), read(&path)), ("unodos".into(), "tres!".into()));
        // Somebody else's.
        std::fs::write(dir.join("otro.log"), "lleno").unwrap();
        assert!(!turn(&dir.join("otro.log"), &fd, 4).unwrap());
        // The oldest goes.
        assert!(turn(&path, &fd, 4).unwrap());
        assert_eq!((read(&before), read(&path)), ("tres!".into(), String::new()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
