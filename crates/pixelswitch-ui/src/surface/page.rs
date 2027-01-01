//! The page for the controls: what each one does.

use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use eframe::egui::{self, Color32, ComboBox, FontId, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};

use super::{Action, Bind, Config, DeckView, In, MidiKey, layout, midi};
use crate::{App, theme};

pub struct Editor {
    /// The key being changed: the device's serial, page and key.
    key: Option<(String, usize, usize)>,
    /// Page being looked at in each device, when it is not its own.
    page: Option<(String, usize)>,
    /// What the next thing learned will do.
    action: Action,
}

impl Default for Editor {
    fn default() -> Editor {
        Editor { key: None, page: None, action: Action::Tbar }
    }
}

fn actions(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, now: &mut Action, midi: bool) {
    ComboBox::from_id_salt(id).width(230.0).height(420.0).selected_text(now.label()).show_ui(ui, |ui| {
        // A key is not a fader, and only a Stream Deck has pages.
        for a in Action::all().into_iter().filter(|a| if midi { !matches!(a, Action::Page | Action::Nothing) } else { !a.slides() }) {
            ui.selectable_value(now, a, a.label());
        }
    });
}

pub fn page(app: &mut App, ui: &mut Ui) {
    let (decks, ports, config, trouble, busy, learning, learned) = {
        let mut s = app.surface.status.lock().unwrap();
        (s.decks.clone(), s.ports.clone(), s.config.clone(), s.trouble.clone(), s.busy, s.learning, s.learned.take())
    };
    let mut new = config.clone();
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.heading(tr("Mandos", "Controllers"));
        ui.label(RichText::new(tr("Los que estén enchufados a este equipo. Se reconocen solos al conectarlos.", "Those plugged into this computer. They are recognized by themselves.")).small().color(theme::MUTED));
        if busy {
            ui.colored_label(theme::WARN, tr("Los mandos los lleva otro PixelSwitch abierto en este equipo.", "Another PixelSwitch open on this computer is using the controllers."));
        }
        if let Some(t) = &trouble {
            ui.colored_label(theme::WARN, t);
        }
        ui.add_space(8.0);
        if decks.is_empty() {
            ui.strong("Stream Deck");
            ui.colored_label(theme::MUTED, tr("Ninguno conectado. Al enchufarlo, las teclas ya vienen repartidas: aquí se cambian.", "None connected. When you plug it in, the keys are already assigned: change them here."));
        }
        for d in &decks {
            deck(app, ui, d, &mut new);
        }
        ui.add_space(16.0);
        ui.strong("MIDI");
        midi_controls(app, ui, &ports, &mut new, learning, learned);
    });
    if new != config {
        app.surface.status.lock().unwrap().config = new.clone();
        let _ = app.surface.tx.send(In::Config(new));
    }
}

fn deck(app: &mut App, ui: &mut Ui, d: &DeckView, config: &mut Config) {
    let serial = &d.info.serial;
    let pages = d.actions.len();
    let page = app.mandos.page.as_ref().filter(|p| &p.0 == serial).map_or(d.page, |p| p.1.min(pages - 1));
    ui.horizontal(|ui| {
        ui.strong(&d.info.name);
        for p in 0..pages {
            if pages > 1 && ui.selectable_label(p == page, t!("Página {}", "Page {}", p + 1)).clicked() {
                app.mandos.page = Some((serial.clone(), p));
                app.mandos.key = None;
            }
        }
    });
    let side = 78.0;
    for row in 0..d.info.rows {
        ui.horizontal(|ui| {
            for col in 0..d.info.cols {
                let k = row * d.info.cols + col;
                let (rect, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                let chosen = app.mandos.key.as_ref().is_some_and(|c| (&c.0, c.1, c.2) == (serial, page, k));
                let edge = if chosen { Stroke::new(3.0, theme::ACCENT) } else { Stroke::new(1.0, if response.hovered() { theme::ACCENT } else { theme::LINE }) };
                let painter = ui.painter_at(rect);
                let action = d.actions[page][k];
                // Only the page it is showing is known as it is seen.
                let (top, bottom, fill) = match d.faces.get(k).filter(|_| page == d.page) {
                    Some(f) if !f.top.is_empty() => (f.top.clone(), f.bottom.clone(), Color32::from_rgb(f.fill[0], f.fill[1], f.fill[2])),
                    _ => (String::new(), if action == Action::Nothing { String::new() } else { action.label() }, theme::CARD),
                };
                painter.rect(rect, 8.0, fill, edge, StrokeKind::Inside);
                let small = painter.layout(bottom, FontId::proportional(12.0), Color32::WHITE, side - 8.0);
                let large = painter.layout_no_wrap(top, FontId::proportional(18.0), Color32::WHITE);
                let tall = large.size().y * (large.size().x > 0.0) as u8 as f32;
                let y = rect.center().y - (tall + small.size().y) / 2.0;
                painter.galley(egui::pos2(rect.center().x - large.size().x / 2.0, y), large, Color32::WHITE);
                painter.galley(egui::pos2(rect.center().x - small.size().x / 2.0, y + tall), small, Color32::WHITE);
                if response.on_hover_text(action.label()).clicked() {
                    app.mandos.key = Some((serial.clone(), page, k));
                    app.mandos.page = Some((serial.clone(), page));
                }
            }
        });
    }
    ui.horizontal(|ui| {
        let Some((_, p, k)) = app.mandos.key.clone().filter(|c| &c.0 == serial) else {
            ui.colored_label(theme::MUTED, tr("Pulsa aquí una tecla para cambiar lo que hace.", "Press a key here to change what it does."));
            return;
        };
        ui.label(tr("Esta tecla hace:", "This key does:"));
        let mut now = d.actions[p][k];
        actions(ui, ("tecla", serial), &mut now, false);
        let own = config.decks.entry(serial.clone()).or_default();
        let place = format!("{}/{}", p + 1, k + 1);
        if now != d.actions[p][k] {
            if layout(d.info.cols, d.info.rows)[p][k] == now {
                own.remove(&place);
            } else {
                own.insert(place, now);
            }
        }
        if !own.is_empty() && ui.button(tr("Todas como de fábrica", "All back to default")).clicked() {
            own.clear();
        }
        if own.is_empty() {
            config.decks.remove(serial);
        }
    });
}

fn midi_controls(app: &mut App, ui: &mut Ui, ports: &[String], config: &mut Config, learning: bool, learned: Option<(String, MidiKey)>) {
    if ports.is_empty() {
        ui.colored_label(theme::MUTED, tr("Ninguno conectado.", "None connected."));
    } else {
        ui.colored_label(theme::MUTED, t!("Conectados: {}", "Connected: {}", ports.join(", ")));
    }
    if let Some((port, key)) = learned {
        config.midi.retain(|b| (&b.port, b.key) != (&port, key));
        config.midi.push(Bind { port, key, action: app.mandos.action });
    }
    ui.horizontal(|ui| {
        if learning {
            ui.colored_label(theme::WARN, t!("Mueve o pulsa el mando para «{}»…", "Move or press the control for “{}”…", app.mandos.action.label()));
            if ui.button(tr("Cancelar", "Cancel")).clicked() {
                app.surface.status.lock().unwrap().learning = false;
            }
            return;
        }
        actions(ui, "aprender", &mut app.mandos.action, true);
        if ui.add_enabled(!ports.is_empty(), egui::Button::new(tr("Aprender", "Learn")).fill(theme::BLUE)).on_hover_text(tr("Y después, mover o pulsar el mando", "Then, move or press the control")).clicked() {
            app.surface.status.lock().unwrap().learning = true;
        }
        for p in ports.iter().filter(|p| p.contains("nanoKONTROL2")) {
            // What has been taught stays as it is.
            let mut all = midi::nanokontrol2(p);
            all.retain(|n| !config.midi.iter().any(|b| b.port == n.port && b.key == n.key));
            if all.is_empty() {
                continue;
            }
            if ui.button(tr("Usar el reparto para nanoKONTROL2", "Use the nanoKONTROL2 layout")).on_hover_text(tr("Faders: volumen. S: previo. R: programa. M: silencio. Play: AUTO. Stop: CUT", "Faders: volume. S: preview. R: program. M: mute. Play: AUTO. Stop: CUT")).clicked() {
                config.midi.extend(all);
                break;
            }
        }
    });
    let mut remove = None;
    egui::Grid::new("midi").spacing([16.0, 6.0]).show(ui, |ui| {
        for (i, b) in config.midi.iter_mut().enumerate() {
            let there = ports.contains(&b.port);
            ui.colored_label(if there { theme::TEXT } else { theme::MUTED }, format!("{}{}", b.port, if there { "" } else { tr(" (desconectado)", " (disconnected)") }));
            ui.label(b.key.label());
            actions(ui, ("midi", i), &mut b.action, true);
            if ui.button(tr("Quitar", "Remove")).clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        config.midi.remove(i);
    }
    if config.midi.iter().any(|b| b.action.slides()) {
        ui.label(RichText::new(tr("Un fader de volumen no actúa hasta que pasa por el nivel que hay, para que el sonido no dé un salto. La palanca, hasta que toca uno de sus extremos.", "A volume fader does nothing until it passes through the current level, so that the sound does not jump. The T-bar, until it touches one of its ends.")).small().color(theme::MUTED));
    }
}
