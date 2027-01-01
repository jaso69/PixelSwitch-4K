//! The page for recording and broadcasting the program.

use eframe::egui::{self, Align2, Color32, ComboBox, FontId, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, Role};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Command, RecordConfig, State, TakeState};

use crate::files::{self, Purpose};
use crate::setup::{field, secret};
use crate::{App, key, theme};

/// What is being written, until «Guardar».
#[derive(Clone, PartialEq)]
pub struct Draft {
    server: String,
    /// Empty: the one there was.
    key: String,
    kbps: u32,
}

fn rates() -> [(u32, &'static str); 6] {
    [(0, tr("Automática", "Automatic")), (8, "8 Mb/s"), (15, "15 Mb/s"), (25, "25 Mb/s"), (50, "50 Mb/s"), (100, "100 Mb/s")]
}
const SERVERS: [(&str, &str); 3] = [("YouTube", "rtmps://a.rtmps.youtube.com/live2"), ("Twitch", "rtmps://live.twitch.tv/app"), ("Facebook", "rtmps://live-api-s.facebook.com:443/rtmp")];

pub fn clock(seconds: u64) -> String {
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb >= 1000.0 { format!("{:.1} GB", mb / 1000.0) } else { format!("{mb:.0} MB") }
}

/// Colour and words for how it goes.
fn status(t: &TakeState, live: &str) -> (Color32, String) {
    match (t.on, &t.trouble) {
        _ if t.finishing => (theme::WARN, tr("cerrando…", "closing…").into()),
        (true, Some(why)) => (theme::ERROR, t!("reintentando: {why}", "retrying: {why}")),
        (true, None) if t.live => (theme::ERROR, format!("{live} {}", clock(t.seconds))),
        (true, None) => (theme::WARN, tr("conectando…", "connecting…").into()),
        (false, Some(why)) => (theme::ERROR, why.clone()),
        (false, None) => (theme::MUTED, tr("parada", "stopped").into()),
    }
}

/// Width of each of the lights.
pub const LIGHT: f32 = 104.0;

/// In the header, while there is something going on. True: it was clicked.
pub fn lights(ui: &mut Ui, s: &State, height: f32) -> bool {
    let mut clicked = false;
    for (t, name) in [(&s.stream, tr("EN DIRECTO", "LIVE")), (&s.record, "REC")] {
        if !t.on {
            continue;
        }
        let ok = t.live && t.trouble.is_none() && !t.finishing;
        let below = if ok {
            clock(t.seconds)
        } else if t.finishing {
            tr("cerrando…", "closing…").into()
        } else if t.trouble.is_some() {
            tr("reintentando…", "retrying…").into()
        } else {
            tr("conectando…", "connecting…").into()
        };
        let (rect, response) = ui.allocate_exact_size(Vec2::new(LIGHT, height), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{name} {below}")));
        let edge = if response.hovered() || response.has_focus() { Color32::WHITE } else { Color32::from_white_alpha(50) };
        let painter = ui.painter_at(rect);
        painter.rect(rect, 7.0, if ok { theme::RED } else { theme::WARN.gamma_multiply(0.5) }, Stroke::new(1.0, edge), StrokeKind::Inside);
        painter.circle_filled(rect.left_center() + Vec2::new(14.0, 0.0), 4.5, Color32::WHITE);
        for (y, text, size) in [(-7.0, name, 11.0), (7.0, below.as_str(), if ok { 15.0 } else { 12.0 })] {
            painter.text(rect.left_center() + Vec2::new(26.0, y), Align2::LEFT_CENTER, text, FontId::proportional(size), Color32::WHITE);
        }
        clicked |= response.on_hover_text(status(t, tr("en marcha", "running")).1).clicked();
    }
    clicked
}

fn details(ui: &mut Ui, t: &TakeState) {
    if t.on && t.bytes > 0 {
        ui.colored_label(theme::MUTED, size(t.bytes));
    }
    if t.dropped > 0 {
        ui.colored_label(theme::WARN, t!("{} fotogramas fuera", "{} frames dropped", t.dropped)).on_hover_text(tr("El codificador, el disco o la red no han dado abasto", "The encoder, the disk or the network could not keep up"));
    }
}

pub fn page(app: &mut App, ui: &mut Ui) {
    let Some(s) = app.state.clone() else { return };
    let saved = Draft { server: s.stream_server.clone(), key: String::new(), kbps: s.stream_kbps };
    let mut d = app.take.clone().unwrap_or_else(|| saved.clone());
    let card = || egui::Frame::new().fill(theme::CARD).corner_radius(8).inner_margin(14);

    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.heading(tr("Grabación", "Recording"));
        ui.label(RichText::new(tr("El programa con su sonido, en MP4. Si se va la luz, lo grabado hasta entonces se puede ver.", "The program with its sound, in MP4. If the power goes out, what was recorded until then can be played.")).small().color(theme::MUTED));
        ui.horizontal(|ui| {
            let on = s.record.on;
            if key(ui, Vec2::new(150.0, 48.0), if on { tr("PARAR", "STOP") } else { tr("GRABAR", "RECORD") }, "", on.then_some(theme::RED)).clicked() && !s.record.finishing {
                app.send(Command::Record { on: !on });
            }
            let (color, text) = status(&s.record, tr("grabando", "recording"));
            ui.label(RichText::new(text).size(17.0).color(color));
            details(ui, &s.record);
        });
        if let Some(f) = &s.record.file {
            ui.horizontal(|ui| {
                ui.colored_label(theme::MUTED, if s.record.on { tr("En", "In") } else { tr("Última:", "Last:") });
                ui.add(egui::Label::new(f).truncate()).on_hover_text(f);
            });
        }
        ui.horizontal(|ui| {
            ui.label(tr("Carpeta", "Folder"));
            if ui.button(tr("Elegir carpeta…", "Choose folder…")).on_hover_text(if s.record.on { tr("Para la próxima grabación", "For the next recording") } else { tr("Dónde se guardan las grabaciones", "Where the recordings are saved") }).clicked() {
                files::open(app, Purpose::Recordings);
            }
            if s.record_config.dir.is_some() && ui.button(tr("La de siempre", "The usual one")).on_hover_text(tr("Vídeos, en la carpeta PixelSwitch", "Videos, in the PixelSwitch folder")).clicked() {
                app.send(Command::SetRecording { config: RecordConfig { dir: None, mbps: s.record_config.mbps } });
            }
            ui.add(egui::Label::new(&s.record_dir).truncate()).on_hover_text(&s.record_dir);
        });
        ui.horizontal(|ui| {
            ui.label(tr("Calidad", "Quality"));
            let mbps = s.record_config.mbps;
            let mut new = mbps;
            let shown = rates().iter().find(|r| r.0 == mbps).map_or_else(|| format!("{mbps} Mb/s"), |r| r.1.into());
            ComboBox::from_id_salt("calidad").selected_text(shown).show_ui(ui, |ui| {
                for (n, name) in rates() {
                    ui.selectable_value(&mut new, n, name);
                }
            });
            if new != mbps {
                app.send(Command::SetRecording { config: RecordConfig { mbps: new, ..s.record_config.clone() } });
            }
            let low = s.record_room < 5_000;
            ui.colored_label(if low { theme::WARN } else { theme::MUTED }, t!("{} libres", "{} free", size(s.record_room * 1_000_000)));
        });
    });
    ui.add_space(8.0);
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.heading(tr("Emisión en directo", "Live streaming"));
        ui.label(RichText::new(tr("El programa con su sonido, a YouTube, Twitch… (RTMP) o a otro equipo (SRT). Si se corta, se vuelve a conectar sola.", "The program with its sound, to YouTube, Twitch… (RTMP) or to another computer (SRT). If it drops, it reconnects by itself.")).small().color(theme::MUTED));
        let changed = d.server.trim() != saved.server || !d.key.trim().is_empty() || d.kbps != saved.kbps;
        ui.horizontal(|ui| {
            let on = s.stream.on;
            let press = key(ui, Vec2::new(150.0, 48.0), if on { tr("PARAR", "STOP") } else { tr("EMITIR", "STREAM") }, "", on.then_some(theme::RED)).clicked();
            if press && !s.stream.finishing {
                if on {
                    app.asking_stop = true;
                } else {
                    app.send(Command::Stream { on: true });
                }
            }
            if app.asking_stop && on {
                ui.label(tr("¿Cortar la emisión?", "Stop streaming?"));
                if ui.add(egui::Button::new(tr("Sí, cortar", "Yes, stop")).fill(theme::RED)).clicked() {
                    app.send(Command::Stream { on: false });
                    app.asking_stop = false;
                }
                if ui.button("No").clicked() {
                    app.asking_stop = false;
                }
            } else {
                app.asking_stop = false;
                let (color, text) = status(&s.stream, tr("en directo", "live"));
                ui.label(RichText::new(text).size(17.0).color(color));
                details(ui, &s.stream);
            }
        });
        ui.horizontal(|ui| {
            ui.label(tr("Servidor", "Server"));
            field(ui, &mut d.server, tr("rtmps://… o srt://equipo:puerto", "rtmps://… or srt://host:port"), 420.0, 1000);
            for (name, address) in SERVERS {
                if ui.button(name).clicked() {
                    d.server = address.into();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(tr("Clave", "Key"));
            secret(ui, &mut d.key, if s.stream_key { tr("guardada; escribe otra para cambiarla", "saved; type another to change it") } else { tr("la que da el servicio", "the one the service gives you") }, 420.0, 1000);
            if s.stream_key && d.key.is_empty() && ui.button(tr("Olvidar", "Forget")).clicked() {
                app.send(Command::SetStream { server: saved.server.clone(), key: Some(String::new()), kbps: saved.kbps });
            }
            ui.label(tr("Calidad", "Quality"));
            ui.add(egui::DragValue::new(&mut d.kbps).range(500..=50_000).speed(50).suffix(" kb/s"));
        });
        if changed {
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(tr("Guardar", "Save")).fill(theme::BLUE)).clicked() {
                    let new = d.key.trim();
                    app.send(Command::SetStream { server: d.server.trim().into(), key: (!new.is_empty()).then(|| new.into()), kbps: d.kbps });
                    d = Draft { server: d.server.trim().into(), key: String::new(), kbps: d.kbps };
                }
                if ui.button(tr("Deshacer", "Undo")).clicked() {
                    d = saved.clone();
                }
                if s.stream.on {
                    ui.colored_label(theme::WARN, tr("se aplicará la próxima vez que emitas", "it will apply the next time you stream"));
                }
            });
        }
    });
    app.take = (d != saved).then_some(d);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_sizes() {
        assert_eq!(clock(3725), "01:02:05");
        assert_eq!(size(2_340_000_000), "2.3 GB");
        assert_eq!(size(12_000_000), "12 MB");
    }
}
