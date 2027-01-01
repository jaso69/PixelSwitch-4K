//! Controlling the mixer from another computer: its password, asked for there and set here.

use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use eframe::egui::{self, RichText, Ui};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::lock::PASSWORD_MIN;
use pixelswitch_proto::{Command, Event, PORT, RemoteState};
use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};

use crate::net::Link;
use crate::{App, setup, theme};

/// The other mixer's password, being written.
pub struct Login {
    text: String,
    wrong: Option<String>,
    /// Given: waiting for its answer.
    sent: bool,
    fresh: bool,
}

impl Login {
    pub fn new(wrong: Option<String>) -> Login {
        Login { text: String::new(), wrong, sent: false, fresh: true }
    }
}

/// False: it is not being asked for.
pub fn ask(ui: &mut Ui, addr: &str, login: &mut Option<Login>, link: &Link) -> bool {
    let Some(l) = login.as_mut().filter(|l| !l.sent) else { return false };
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.35);
        ui.label(RichText::new(t!("Contraseña de la mesa de {addr}", "Password of the mixer at {addr}")).size(20.0));
        ui.add_space(8.0);
        let field = setup::secret(ui, &mut l.text, tr("Contraseña", "Password"), 280.0, 200);
        if std::mem::take(&mut l.fresh) {
            field.request_focus();
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(8.0);
        let go = ui.add_enabled(!l.text.is_empty(), egui::Button::new(tr("Entrar", "Enter")).fill(theme::BLUE)).clicked();
        if let Some(w) = &l.wrong {
            ui.colored_label(theme::ERROR, w);
        }
        if (go || enter) && !l.text.is_empty() {
            link.open(std::mem::take(&mut l.text));
            l.sent = true;
        }
    });
    true
}

pub fn settings(app: &mut App, ui: &mut Ui, r: &RemoteState) {
    ui.heading(tr("Manejar la mesa desde otro equipo", "Control the mixer from another computer"));
    if !app.here() {
        ui.colored_label(theme::MUTED, tr("La contraseña solo se cambia desde el propio equipo de la mesa.", "The password can only be changed from the mixer's own computer."));
        return;
    }
    ui.label(RichText::new(tr("Quien tenga la contraseña maneja la mesa entera. Lo que se envía por la red no va cifrado: úsalo en la red del montaje, no en una wifi abierta.", "Anyone with the password controls the whole mixer. What is sent over the network is not encrypted: use it on the production network, not on an open Wi-Fi.")).small().color(theme::MUTED));
    if r.open {
        ui.horizontal(|ui| {
            match (&r.address, r.password) {
                (_, false) => ui.colored_label(theme::WARN, tr("Abierto, pero sin contraseña no entra nadie: pon una", "Open, but nobody can get in without a password: set one")),
                (None, _) => ui.colored_label(theme::WARN, tr("Abierto, pero este equipo no está en ninguna red", "Open, but this computer is not on any network")),
                (Some(a), true) => {
                    ui.colored_label(theme::GREEN.gamma_multiply(1.4), tr("Abierto.", "Open."));
                    ui.label(tr("En el otro equipo:", "On the other computer:"));
                    let order = t!("pixelswitch --conectar {a}", "pixelswitch --connect {a}");
                    ui.monospace(&order);
                    if ui.button(tr("Copiar", "Copy")).clicked() {
                        ui.ctx().copy_text(order);
                    }
                    ui.colored_label(theme::MUTED, match r.clients {
                        0 => tr("nadie conectado", "nobody connected").into(),
                        1 => tr("1 conexión", "1 connection").into(),
                        n => t!("{n} conexiones", "{n} connections"),
                    })
                }
            };
        });
    } else {
        ui.colored_label(theme::MUTED, tr("Cerrado: solo se maneja desde este equipo.", "Closed: it is only controlled from this computer."));
    }
    ui.horizontal(|ui| {
        let hint = if r.password { tr("Contraseña nueva", "New password") } else { tr("Contraseña", "Password") };
        setup::secret(ui, &mut app.password, hint, 220.0, 200);
        let right = app.password.chars().count() >= PASSWORD_MIN;
        let set = |open: bool| app.send(Command::SetRemote { open, password: right.then(|| app.password.clone()) });
        let mut done = false;
        if r.open {
            if ui.add_enabled(right, egui::Button::new(tr("Cambiar contraseña", "Change password"))).on_hover_text(tr("Los que estén conectados tendrán que poner la nueva", "Those connected will have to enter the new one")).clicked() {
                set(true);
                done = true;
            }
            if !r.fixed && ui.button(tr("Cerrar a la red", "Close to the network")).on_hover_text(tr("Echa a los que estén conectados", "Disconnects those who are connected")).clicked() {
                app.send(Command::SetRemote { open: false, password: None });
                done = true;
            }
        } else if !r.fixed {
            let ready = right || (r.password && app.password.is_empty());
            if ui.add_enabled(ready, egui::Button::new(tr("Abrir a la red", "Open to the network")).fill(theme::BLUE)).clicked() {
                set(true);
                done = true;
            }
        }
        if !app.password.is_empty() && !right {
            ui.colored_label(theme::WARN, t!("al menos {PASSWORD_MIN} caracteres", "at least {PASSWORD_MIN} characters"));
        } else if !r.open && r.password && app.password.is_empty() {
            ui.colored_label(theme::MUTED, tr("sin escribir nada, vale la que ya tenía", "leave it blank to keep the one it had"));
        }
        if done {
            app.password.clear();
        }
    });
    if r.fixed {
        ui.colored_label(theme::MUTED, tr("Dónde escucha se fijó al arrancar el motor, con «--escuchar».", "Where it listens was set when the engine started, with “--listen”."));
    }
}

#[derive(clap::Subcommand)]
pub enum Red {
    /// Deja manejar la mesa desde otros equipos. Pide la contraseña que tendrán que poner
    #[command(visible_alias = "open")]
    Abrir,
    /// Solo desde este equipo. Echa a los que estén conectados
    #[command(visible_alias = "close")]
    Cerrar,
}

/// From the terminal, without showing it, or from another program.
fn read_password() -> anyhow::Result<String> {
    let stdin = std::io::stdin();
    let line = || -> anyhow::Result<String> {
        let mut text = String::new();
        ensure!(stdin.read_line(&mut text)? > 0, tr("falta la contraseña", "the password is missing"));
        Ok(text.trim_end_matches(['\r', '\n']).into())
    };
    if !stdin.is_terminal() {
        return line();
    }
    let before = tcgetattr(&stdin)?;
    let mut hidden = before.clone();
    hidden.local_modes.remove(LocalModes::ECHO);
    let ask = |what: &str| {
        eprint!("{what}: ");
        tcsetattr(&stdin, OptionalActions::Flush, &hidden)?;
        let text = line();
        let _ = tcsetattr(&stdin, OptionalActions::Flush, &before);
        eprintln!();
        text
    };
    let first = ask(tr("Contraseña nueva", "New password"))?;
    ensure!(first == ask(tr("Otra vez", "Again"))?, tr("no son iguales", "they are not the same"));
    Ok(first)
}

pub fn run(what: Red) -> anyhow::Result<()> {
    let open = matches!(what, Red::Abrir);
    let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], PORT)), Duration::from_secs(1)).context(tr("no hay ninguna mesa en marcha en este equipo", "there is no mixer running on this computer"))?;
    let password = if open { Some(read_password()?) } else { None };
    ensure!(password.as_ref().is_none_or(|p| p.chars().count() >= PASSWORD_MIN), t!("la contraseña necesita al menos {PASSWORD_MIN} caracteres", "the password needs at least {PASSWORD_MIN} characters"));
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    // The first state is from before.
    let mut lines = BufReader::new(s.try_clone()?).lines();
    lines.next().context(tr("la mesa no contesta", "the mixer does not answer"))??;
    s.write_all((serde_json::to_string(&Command::SetRemote { open, password })? + "\n").as_bytes())?;
    for line in lines {
        match serde_json::from_str(&line?)? {
            Event::State(s) if s.remote.open == open || s.remote.fixed => break,
            Event::Error { message } => bail!(message),
            _ => {}
        }
    }
    println!("{}", if open { tr("Abierto a la red, con contraseña.", "Open to the network, with a password.") } else { tr("Cerrado: la mesa solo se maneja desde este equipo.", "Closed: the mixer is only controlled from this computer.") });
    Ok(())
}
