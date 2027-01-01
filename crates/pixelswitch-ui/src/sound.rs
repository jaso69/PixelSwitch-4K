//! The sound page: a strip for each channel, the mix, and where it comes out.

use eframe::egui::{self, Align2, Color32, ComboBox, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{AudioChannel, AudioMode, CHANNELS, Command, DELAY_MAX_MS, GAIN_MAX_DB, INPUTS, SILENCE_DB, SoundDevice, State};

use crate::{App, theme};

/// The mix, among the faders.
const MASTER: usize = CHANNELS;

#[derive(Default)]
pub struct Meters {
    /// In dB, falling slowly to be readable: the channels and the mix.
    shown: Vec<[f32; 2]>,
    /// The fader in hand, and where.
    held: Option<(usize, f32)>,
}

impl Meters {
    pub fn take(&mut self, mut channels: Vec<[f32; 2]>, master: [f32; 2]) {
        channels.push(master);
        self.shown.resize(channels.len(), [-120.0; 2]);
        for (s, new) in self.shown.iter_mut().zip(channels) {
            for side in 0..2 {
                s[side] = new[side].max(s[side] - 1.5);
            }
        }
    }

    fn level(&self, i: usize) -> [f32; 2] {
        self.shown.get(i).copied().unwrap_or([-120.0; 2])
    }
}

/// Where a level goes on the scale, 0 to 1: more room where it matters.
pub fn place(db: f32) -> f32 {
    ((db - SILENCE_DB) / (GAIN_MAX_DB - SILENCE_DB)).clamp(0.0, 1.0).powf(1.6)
}

pub fn level_at(place: f32) -> f32 {
    let db = SILENCE_DB + place.clamp(0.0, 1.0).powf(1.0 / 1.6) * (GAIN_MAX_DB - SILENCE_DB);
    (db * 2.0).round() / 2.0
}

fn color(db: f32) -> Color32 {
    if db > -3.0 {
        theme::RED.gamma_multiply(1.2)
    } else if db > -12.0 {
        theme::WARN
    } else {
        theme::GREEN.gamma_multiply(1.4)
    }
}

/// The mix's level, small, for the header: two rows of little lamps.
pub fn small_meter(ui: &mut Ui, rect: Rect, meters: &Meters, mute: bool) {
    const STEP: f32 = 5.0;
    let painter = ui.painter_at(rect);
    let lamps = (rect.width() / STEP) as usize;
    for (side, db) in meters.level(MASTER).into_iter().enumerate() {
        let y = rect.center().y - 8.0 + side as f32 * 9.0;
        for i in 0..lamps {
            let here = i as f32 / lamps as f32;
            let lamp = Rect::from_min_size(Pos2::new(rect.left() + i as f32 * STEP, y), Vec2::new(STEP - 1.5, 7.0));
            painter.rect_filled(lamp, 1.0, if place(db) > here { color(level_at(here)) } else { theme::KEY });
        }
    }
    ui.interact(rect, ui.scope_id().with("vumetro"), Sense::hover()).on_hover_text(if mute { tr("Sonido general en silencio", "Main sound muted") } else { tr("Sonido general", "Main sound") });
}

/// Some: moved to there. Double click: 0 dB.
fn fader(ui: &mut Ui, meters: &mut Meters, i: usize, now: f32, height: f32) -> Option<f32> {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click_and_drag());
    let (top, bottom) = (rect.top() + 10.0, rect.bottom() - 10.0);
    let y = |db: f32| bottom - place(db) * (bottom - top);
    let mut moved = None;
    if response.double_clicked() {
        moved = Some(0.0);
    } else if response.dragged() && let Some(p) = response.interact_pointer_pos() {
        moved = Some(level_at((bottom - p.y) / (bottom - top)));
    }
    if let Some(db) = moved {
        meters.held = Some((i, db));
    } else if meters.held.is_some_and(|h| h.0 == i) && !response.is_pointer_button_down_on() {
        meters.held = None;
    }
    let db = meters.held.filter(|h| h.0 == i).map_or(now, |h| h.1);
    let painter = ui.painter_at(rect);
    let x = rect.center().x - 8.0;
    for mark in [12.0, 6.0, 0.0, -6.0, -12.0, -20.0, -30.0, -40.0, -60.0f32] {
        let strong = mark == 0.0;
        painter.line_segment([Pos2::new(x - 14.0, y(mark)), Pos2::new(x + 14.0, y(mark))], Stroke::new(1.0, if strong { theme::MUTED } else { theme::LINE }));
        let text = if mark <= SILENCE_DB { "-∞".into() } else { format!("{mark:.0}") };
        painter.text(Pos2::new(x - 18.0, y(mark)), Align2::RIGHT_CENTER, text, FontId::proportional(10.0), theme::MUTED);
    }
    painter.line_segment([Pos2::new(x, top), Pos2::new(x, bottom)], Stroke::new(4.0, theme::BG));
    for (side, level) in meters.level(i).into_iter().enumerate() {
        let left = x + 24.0 + side as f32 * 9.0;
        let bar = Rect::from_min_max(Pos2::new(left, top), Pos2::new(left + 7.0, bottom));
        painter.rect_filled(bar, 2.0, theme::BG);
        painter.rect_filled(Rect::from_min_max(Pos2::new(left, y(level)), bar.max), 2.0, color(level));
    }
    let handle = Rect::from_center_size(Pos2::new(x, y(db)), Vec2::new(30.0, 16.0));
    painter.rect(handle, 4.0, if response.hovered() || response.dragged() { theme::ACCENT } else { theme::MUTED }, Stroke::new(1.0, theme::TEXT), StrokeKind::Inside);
    moved.filter(|m| *m != now)
}

fn decibels(ui: &mut Ui, db: f32) {
    let text = if db <= SILENCE_DB { "-∞ dB".into() } else { format!("{db:+.1} dB") };
    ui.vertical_centered(|ui| ui.label(RichText::new(text).small()));
}

fn device_name(all: &[SoundDevice], id: &str) -> String {
    all.iter().find(|d| d.id == id).map_or_else(|| id.into(), |d| d.name.clone())
}

fn strip(app: &mut App, ui: &mut Ui, s: &State, i: usize, height: f32) {
    let channel = &s.audio.channels[i];
    let mut new: AudioChannel = channel.clone();
    let input = s.inputs.get(i);
    let on_air = i + 1 == s.program || (i + 1 == s.preview && s.position > 0.0);
    let (title, name) = match input {
        Some(input) => ((i + 1).to_string(), input.config.name.clone()),
        None => (format!("EXT {}", i + 1 - INPUTS), tr("micro, línea…", "mic, line…").into()),
    };
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).size(17.0).strong().color(if on_air { theme::ERROR } else { theme::TEXT }));
        ui.add(egui::Label::new(RichText::new(if name.is_empty() { "—" } else { &name }).small().color(theme::MUTED)).truncate());
    });
    let modes = if input.is_some() {
        vec![(AudioMode::Follow, tr("VÍDEO", "VIDEO"), tr("Suena cuando su entrada está en el aire", "Heard when its input is on air")), (AudioMode::On, tr("SIEMPRE", "ALWAYS"), tr("Suena siempre", "Always heard")), (AudioMode::Off, tr("NO", "OFF"), tr("No suena", "Not heard"))]
    } else {
        vec![(AudioMode::On, tr("SÍ", "ON"), tr("Suena", "Heard")), (AudioMode::Off, tr("NO", "OFF"), tr("No suena", "Not heard"))]
    };
    // In a channel without a picture, following it is being open.
    let mode = if input.is_none() && channel.mode == AudioMode::Follow { AudioMode::On } else { channel.mode };
    let width = ui.available_width();
    for (m, text, help) in &modes {
        let lit = match m {
            AudioMode::Off => theme::KEY.gamma_multiply(1.8),
            _ => theme::GREEN,
        };
        let button = egui::Button::new(RichText::new(*text).size(12.0)).fill(if mode == *m { lit } else { theme::BG });
        if ui.add_sized([width, 24.0], button).on_hover_text(*help).clicked() {
            new.mode = *m;
        }
    }
    if input.is_none() {
        // To line up with the others.
        ui.add_space(36.0);
    }
    if let Some(db) = fader(ui, &mut app.meters, i, channel.gain_db, height) {
        new.gain_db = db;
    }
    decibels(ui, new.gain_db);
    let mut delay = channel.delay_ms;
    if ui.add_sized([width, 24.0], egui::DragValue::new(&mut delay).range(0..=DELAY_MAX_MS).suffix(" ms")).on_hover_text(tr("Retardo, para que vaya con la imagen", "Delay, to match the picture")).changed() {
        new.delay_ms = delay;
    }
    let own = if input.is_some() { tr("Propio", "Own") } else { tr("Ninguno", "None") };
    let shown = channel.device.as_deref().map_or_else(|| own.to_string(), |d| device_name(&app.sound_inputs, d));
    let trouble = channel.device.as_ref().and_then(|d| s.audio_trouble.get(d));
    let shown_text = RichText::new(&shown).size(12.0).color(if trouble.is_some() { theme::ERROR } else { theme::TEXT });
    let hover = trouble.map_or_else(|| t!("De dónde viene el sonido: {shown}", "Where the sound comes from: {shown}"), |t| format!("{shown}\n{t}"));
    ComboBox::from_id_salt(("sonido", i))
        .width(width - 8.0)
        .truncate()
        .selected_text(shown_text)
        .show_ui(ui, |ui| {
            ui.set_min_width(320.0);
            ui.selectable_value(&mut new.device, None, if input.is_some() { tr("Propio: el que viene con la imagen", "Own: the one that comes with the picture") } else { own });
            for d in &app.sound_inputs {
                ui.selectable_value(&mut new.device, Some(d.id.clone()), &d.name);
            }
        })
        .response
        .on_hover_text(hover);
    if new != *channel {
        app.send(Command::SetAudio { channel: i + 1, audio: new });
    }
}

pub fn page(app: &mut App, ui: &mut Ui) {
    let Some(s) = app.state.clone() else { return };
    if s.audio.channels.len() < CHANNELS {
        return;
    }
    let strips = CHANNELS as f32 + 1.0;
    let width = ((ui.available_width() - 6.0 * strips) / strips - 16.0).max(60.0);
    let height = (ui.available_height() - 430.0).clamp(140.0, 420.0);
    let card = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
        egui::Frame::new().fill(theme::CARD).corner_radius(8).inner_margin(7).show(ui, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = Vec2::splat(4.0);
            ui.spacing_mut().button_padding.x = 4.0;
            ui.vertical(|ui| add(ui));
        });
    };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for i in 0..CHANNELS {
            card(ui, &mut |ui| strip(app, ui, &s, i, height));
        }
        card(ui, &mut |ui| {
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(tr("GENERAL", "MAIN")).size(17.0).strong());
                ui.label(RichText::new(tr("todo", "everything")).small().color(theme::MUTED));
            });
            let w = ui.available_width();
            if ui.add_sized([w, 24.0], egui::Button::new(RichText::new(tr("SILENCIO", "MUTE")).size(12.0)).fill(if s.audio.mute { theme::RED } else { theme::BG })).clicked() {
                app.send(Command::Master { gain_db: s.audio.master_db, mute: !s.audio.mute });
            }
            // To line up with the others.
            ui.add_space(72.0);
            if let Some(gain_db) = fader(ui, &mut app.meters, MASTER, s.audio.master_db, height) {
                app.send(Command::Master { gain_db, mute: s.audio.mute });
            }
            decibels(ui, s.audio.master_db);
        });
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.heading(tr("Salida de sonido", "Sound output"));
        if ui.button(tr("Buscar dispositivos", "Look for devices")).clicked() {
            app.send(Command::Scan);
        }
    });
    ui.label(RichText::new(tr("Las salidas NDI llevan siempre este sonido. El de un monitor HDMI es un dispositivo más de la lista.", "NDI outputs always carry this sound. An HDMI monitor's sound is one more device on the list.")).small().color(theme::MUTED));
    let mut all = app.sound_outputs.clone();
    // Chosen ones that are not there now.
    for id in &s.audio.outputs {
        if !all.iter().any(|d| &d.id == id) {
            all.push(SoundDevice { id: id.clone(), name: t!("{id} (desconectado)", "{id} (disconnected)") });
        }
    }
    if all.is_empty() {
        ui.colored_label(theme::WARN, tr("No se encuentra ninguno.", "None found."));
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for d in all {
            ui.horizontal(|ui| {
                let mut on = s.audio.outputs.contains(&d.id);
                if ui.checkbox(&mut on, &d.name).changed() {
                    app.send(Command::SetSoundOutput { device: d.id.clone(), on });
                }
                if let Some(t) = s.audio_trouble.get(&d.id) {
                    ui.colored_label(theme::ERROR, t);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale() {
        for db in [-60.0, -20.0, 0.0, 6.5, 12.0] {
            assert_eq!(level_at(place(db)), db);
        }
    }
}
