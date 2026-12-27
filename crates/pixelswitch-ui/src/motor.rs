//! The engine as a process of its own: started if there is none, and again if it fails.

use std::fs::File;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pixelswitch_proto::PORT;

#[derive(Clone, Default)]
pub struct Motor {
    ours: Arc<AtomicBool>,
    off: Arc<AtomicBool>,
    trouble: Arc<Mutex<Option<String>>>,
}

pub fn log_path() -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into())).join(".local/state");
    std::env::var_os("XDG_STATE_HOME").map_or_else(home, PathBuf::from).join("pixelswitch/motor.log")
}

fn there_is_one() -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], PORT)), Duration::from_millis(500)).is_ok()
}

/// Nothing if there is none.
pub fn turn_off() -> anyhow::Result<()> {
    if let Ok(mut s) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], PORT)), Duration::from_millis(500)) {
        s.set_read_timeout(Some(Duration::from_secs(30)))?;
        s.write_all(b"{\"cmd\":\"quit\"}\n")?;
        // Until it closes: then it is off.
        while s.read(&mut [0; 4096]).is_ok_and(|n| n > 0) {}
    }
    Ok(())
}

impl Motor {
    pub fn start() -> Motor {
        let motor = Motor::default();
        let m = motor.clone();
        // Asked now: once the program is updated, its file is another one.
        let program = std::env::current_exe();
        std::thread::spawn(move || {
            while !there_is_one() {
                m.ours.store(true, Ordering::Relaxed);
                let why = match program.as_ref().map_err(|e| std::io::Error::other(e.to_string())).and_then(run) {
                    // Turned off, not failed.
                    Ok(status) if status.success() => {
                        m.off.store(true, Ordering::Relaxed);
                        return;
                    }
                    Ok(status) => last_line().unwrap_or_else(|| status.to_string()),
                    Err(e) => e.to_string(),
                };
                *m.trouble.lock().unwrap() = Some(why);
                std::thread::sleep(Duration::from_secs(2));
            }
            m.ours.store(false, Ordering::Relaxed);
        });
        motor
    }

    /// This interface started it.
    pub fn ours(&self) -> bool {
        self.ours.load(Ordering::Relaxed)
    }

    /// Someone turned it off.
    pub fn off(&self) -> bool {
        self.off.load(Ordering::Relaxed)
    }

    /// Why it ended the last time.
    pub fn trouble(&self) -> Option<String> {
        self.trouble.lock().unwrap().clone()
    }
}

/// Runs the engine until it ends.
fn run(program: &PathBuf) -> std::io::Result<ExitStatus> {
    let log = log_path();
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // The one before is kept: it says why it failed.
    let _ = std::fs::rename(&log, log.with_extension("log.anterior"));
    let out = File::create(&log)?;
    let mut command = Command::new(program);
    command.arg("motor").arg("--registro").arg(&log).env("NO_COLOR", "1").stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out);
    // In a session of its own: closing the terminal or Ctrl+C do not take it off air.
    // SAFETY: setsid is a plain system call, allowed between fork and exec.
    unsafe {
        command.pre_exec(|| rustix::process::setsid().map(|_| ()).map_err(Into::into));
    }
    command.spawn()?.wait()
}

fn last_line() -> Option<String> {
    let text = std::fs::read_to_string(log_path()).ok()?;
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    // `Error: …`, with its causes below, or else whatever it said last.
    let from = lines.iter().rposition(|l| l.starts_with("Error")).unwrap_or(lines.len().checked_sub(1)?);
    Some(lines[from..].join("\n"))
}
