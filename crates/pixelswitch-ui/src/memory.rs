//! The page for the memories: the table kept as it was, to have it ready for an event.

use eframe::egui::{self, Color32, RichText, ScrollArea, TextEdit, Ui, Vec2};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Command, MEMORIES, NAME_CHARS, State};

use crate::{App, theme};

/// What cannot be undone, or would be seen, is asked first. With the memory's place.
#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Load(usize),
    Over(usize),
    Delete(usize),
}

#[derive(Default)]
pub struct Editor {
    name: String,
    /// The one being renamed.
    draft: Option<(usize, String)>,
    ask: Option<Ask>,
}

/// Something of this table is being seen somewhere.
fn live(s: &State) -> bool {
    s.record.on || s.stream.on || !s.ndi_outputs.is_empty() || s.outputs.iter().any(|o| o.connected && o.bus.is_some())
}

/// In the mixer's page, a key for each scene. True: to the page of the memories.
pub fn row(app: &App, ui: &mut Ui, s: &State) -> bool {
    let mut more = false;
    ui.horizontal(|ui| {
        if s.memories.is_empty() {
            ui.colored_label(theme::MUTED, tr("Ninguno guardado todavía.", "None saved yet."));
        }
        let fit = (((ui.available_width() - 90.0) / 118.0) as usize).clamp(2, 8);
        for (i, m) in s.memories.iter().enumerate().take(fit) {
            if ui.add_sized([110.0, 32.0], egui::Button::new(&m.name).truncate()).on_hover_text(t!("{}\nPone su programa, PiP, logotipo y auxiliares", "{}\nSets its program, PiP, logo and auxiliaries", m.name)).clicked() {
                app.send(Command::LoadMemory { memory: i + 1, scene: true });
            }
        }
        more = ui.button(if s.memories.is_empty() { tr("Guardar uno", "Save one") } else { tr("Más", "More") }).clicked();
    });
    more
}

pub fn page(app: &mut App, ui: &mut Ui) {
    let Some(s) = app.state.clone() else { return };
    ask(app, ui.ctx(), &s);
    ui.horizontal(|ui| {
        ui.heading("Presets");
        let field = ui.add(TextEdit::singleline(&mut app.memory.name).hint_text(tr("Nombre: Gala, Congreso día 1…", "Name: Gala, Conference day 1…")).desired_width(260.0).char_limit(NAME_CHARS));
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let save = ui.add_enabled(s.memories.len() < MEMORIES, egui::Button::new(tr("Guardar la mesa como está", "Save the mixer as it is")).fill(theme::BLUE)).clicked();
        if (save || enter) && s.memories.len() < MEMORIES {
            let name = std::mem::take(&mut app.memory.name);
            app.send(Command::SaveMemory { memory: None, name });
        }
    });
    ui.colored_label(theme::MUTED, tr("Guarda entradas, sonido, PiP, rótulos, logotipo y lo que hay en programa. No guarda monitores, formato, grabación ni emisión.", "Saves inputs, sound, PiP, titles, logo and what is in program. It does not save monitors, format, recording or streaming."));
    ui.colored_label(theme::MUTED, tr("«Solo escena» cambia programa, PiP, logotipo y auxiliares, con la transición que se guardó: para usarlo en directo.", "“Scene only” changes program, PiP, logo and auxiliaries, with the saved transition: for live use."));
    ui.add_space(6.0);
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for (i, m) in s.memories.iter().enumerate() {
            egui::Frame::new().fill(theme::CARD).corner_radius(8).inner_margin(10).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_sized([24.0, 32.0], egui::Label::new(RichText::new((i + 1).to_string()).size(20.0).strong()));
                    let mut name = app.memory.draft.as_ref().filter(|d| d.0 == i).map_or_else(|| m.name.clone(), |d| d.1.clone());
                    let field = ui.add(TextEdit::singleline(&mut name).desired_width(220.0).char_limit(NAME_CHARS));
                    if field.lost_focus() {
                        app.memory.draft = None;
                        if !name.trim().is_empty() && name.trim() != m.name {
                            app.send(Command::RenameMemory { memory: i + 1, name });
                        }
                    } else if field.has_focus() {
                        app.memory.draft = Some((i, name));
                    }
                    if ui.add_sized([110.0, 32.0], egui::Button::new(tr("Cargar todo", "Load all")).fill(theme::BLUE)).clicked() {
                        if live(&s) {
                            app.memory.ask = Some(Ask::Load(i));
                        } else {
                            app.send(Command::LoadMemory { memory: i + 1, scene: false });
                        }
                    }
                    if ui.add_sized([110.0, 32.0], egui::Button::new(tr("Solo escena", "Scene only"))).clicked() {
                        app.send(Command::LoadMemory { memory: i + 1, scene: true });
                    }
                    if ui.button(tr("Guardar encima", "Overwrite")).clicked() {
                        app.memory.ask = Some(Ask::Over(i));
                    }
                    if ui.button(tr("Borrar", "Delete")).clicked() {
                        app.memory.ask = Some(Ask::Delete(i));
                    }
                    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
                    let about = t!("{} · {} · programa: {}", "{} · {} · program: {}", count(m.inputs, tr("entrada", "input"), tr("entradas", "inputs")), count(m.titles, tr("rótulo", "title"), tr("rótulos", "titles")), m.program);
                    ui.add(egui::Label::new(RichText::new(about).color(theme::MUTED)).truncate());
                });
            });
        }
    });
}

fn ask(app: &mut App, ctx: &egui::Context, s: &State) {
    let Some(what) = app.memory.ask else { return };
    let (Ask::Load(i) | Ask::Over(i) | Ask::Delete(i)) = what;
    let Some(m) = s.memories.get(i) else {
        app.memory.ask = None;
        return;
    };
    let (title, text, yes, order) = match what {
        Ask::Load(_) => (tr("¿Cargar todo el preset?", "Load the whole preset?"), tr("La mesa está en uso: cambiarán de golpe las entradas, el programa y el sonido, y se verá.", "The mixer is in use: inputs, program and sound will change at once, and it will be seen."), tr("Cargar todo", "Load all"), Command::LoadMemory { memory: i + 1, scene: false }),
        Ask::Over(_) => (tr("¿Guardar encima?", "Overwrite?"), tr("Se pierde lo que tenía ese preset, y queda la mesa como está ahora.", "What that preset had is lost, and the mixer as it is now takes its place."), tr("Guardar encima", "Overwrite"), Command::SaveMemory { memory: Some(i + 1), name: String::new() }),
        Ask::Delete(_) => (tr("¿Borrar el preset?", "Delete the preset?"), tr("No se puede recuperar.", "It cannot be recovered."), tr("Borrar", "Delete"), Command::DeleteMemory { memory: i + 1 }),
    };
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::unique("memoria")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.heading(title);
        ui.label(RichText::new(&m.name).strong());
        ui.label(text);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(RichText::new(yes).color(Color32::WHITE)).fill(theme::RED).min_size(Vec2::new(120.0, 32.0))).clicked() {
                app.send(order);
                close = true;
            }
            close |= ui.button(tr("Cancelar", "Cancel")).clicked();
        });
    });
    if close || modal.should_close() {
        app.memory.ask = None;
    }
}
