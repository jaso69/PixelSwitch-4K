//! Controlling the mixer from another computer: its password, asked for there and set here.

use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use eframe::egui::{self, RichText, Ui};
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
        ui.label(RichText::new(format!("Contraseña de la mesa de {addr}")).size(20.0));
        ui.add_space(8.0);
        let field = setup::secret(ui, &mut l.text, "Contraseña", 280.0, 200);
        if std::mem::take(&mut l.fresh) {
            field.request_focus();
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(8.0);
        let go = ui.add_enabled(!l.text.is_empty(), egui::Button::new("Entrar").fill(theme::BLUE)).clicked();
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
    ui.heading("Manejar la mesa desde otro equipo");
    if !app.here() {
        ui.colored_label(theme::MUTED, "La contraseña solo se cambia desde el propio equipo de la mesa.");
        return;
    }
    ui.label(RichText::new("Quien tenga la contraseña maneja la mesa entera. Lo que se envía por la red no va cifrado: úsalo en la red del montaje, no en una wifi abierta.").small().color(theme::MUTED));
    if r.open {
        ui.horizontal(|ui| {
            match (&r.address, r.password) {
                (_, false) => ui.colored_label(theme::WARN, "Abierto, pero sin contraseña no entra nadie: pon una"),
                (None, _) => ui.colored_label(theme::WARN, "Abierto, pero este equipo no está en ninguna red"),
                (Some(a), true) => {
                    ui.colored_label(theme::GREEN.gamma_multiply(1.4), "Abierto.");
                    ui.label("En el otro equipo:");
                    let order = format!("pixelswitch --conectar {a}");
                    ui.monospace(&order);
                    if ui.button("Copiar").clicked() {
                        ui.ctx().copy_text(order);
                    }
                    ui.colored_label(theme::MUTED, match r.clients {
                        0 => "nadie conectado".into(),
                        1 => "1 conexión".into(),
                        n => format!("{n} conexiones"),
                    })
                }
            };
        });
    } else {
        ui.colored_label(theme::MUTED, "Cerrado: solo se maneja desde este equipo.");
    }
    ui.horizontal(|ui| {
        let hint = if r.password { "Contraseña nueva" } else { "Contraseña" };
        setup::secret(ui, &mut app.password, hint, 220.0, 200);
        let right = app.password.chars().count() >= PASSWORD_MIN;
        let set = |open: bool| app.send(Command::SetRemote { open, password: right.then(|| app.password.clone()) });
        let mut done = false;
        if r.open {
            if ui.add_enabled(right, egui::Button::new("Cambiar contraseña")).on_hover_text("Los que estén conectados tendrán que poner la nueva").clicked() {
                set(true);
                done = true;
            }
            if !r.fixed && ui.button("Cerrar a la red").on_hover_text("Echa a los que estén conectados").clicked() {
                app.send(Command::SetRemote { open: false, password: None });
                done = true;
            }
        } else if !r.fixed {
            let ready = right || (r.password && app.password.is_empty());
            if ui.add_enabled(ready, egui::Button::new("Abrir a la red").fill(theme::BLUE)).clicked() {
                set(true);
                done = true;
            }
        }
        if !app.password.is_empty() && !right {
            ui.colored_label(theme::WARN, format!("al menos {PASSWORD_MIN} caracteres"));
        } else if !r.open && r.password && app.password.is_empty() {
            ui.colored_label(theme::MUTED, "sin escribir nada, vale la que ya tenía");
        }
        if done {
            app.password.clear();
        }
    });
    if r.fixed {
        ui.colored_label(theme::MUTED, "Dónde escucha se fijó al arrancar el motor, con «--escuchar».");
    }
}

#[derive(clap::Subcommand)]
pub enum Red {
    /// Deja manejar la mesa desde otros equipos. Pide la contraseña que tendrán que poner
    Abrir,
    /// Solo desde este equipo. Echa a los que estén conectados
    Cerrar,
}

/// From the terminal, without showing it, or from another program.
fn read_password() -> anyhow::Result<String> {
    let stdin = std::io::stdin();
    let line = || -> anyhow::Result<String> {
        let mut text = String::new();
        ensure!(stdin.read_line(&mut text)? > 0, "falta la contraseña");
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
    let first = ask("Contraseña nueva")?;
    ensure!(first == ask("Otra vez")?, "no son iguales");
    Ok(first)
}

pub fn run(what: Red) -> anyhow::Result<()> {
    let open = matches!(what, Red::Abrir);
    let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], PORT)), Duration::from_secs(1)).context("no hay ninguna mesa en marcha en este equipo")?;
    let password = if open { Some(read_password()?) } else { None };
    ensure!(password.as_ref().is_none_or(|p| p.chars().count() >= PASSWORD_MIN), "la contraseña necesita al menos {PASSWORD_MIN} caracteres");
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    // The first state is from before.
    let mut lines = BufReader::new(s.try_clone()?).lines();
    lines.next().context("la mesa no contesta")??;
    s.write_all((serde_json::to_string(&Command::SetRemote { open, password })? + "\n").as_bytes())?;
    for line in lines {
        match serde_json::from_str(&line?)? {
            Event::State(s) if s.remote.open == open || s.remote.fixed => break,
            Event::Error { message } => bail!(message),
            _ => {}
        }
    }
    println!("{}", if open { "Abierto a la red, con contraseña." } else { "Cerrado: la mesa solo se maneja desde este equipo." });
    Ok(())
}
