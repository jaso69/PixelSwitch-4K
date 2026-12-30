//! What is set up once: what each input is, what each monitor shows, and the format.

use std::collections::HashMap;
use std::hash::Hash;

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, ComboBox, Response, RichText, TextEdit, Ui, ViewportCommand};
use pixelswitch_proto::{AUXES, Bus, Command, Device, Format, INPUTS, InputConfig, Kind, Pattern, Signal, State};

use crate::files::{self, Purpose};
use crate::{App, remote, theme};

/// Inputs being changed, until «Aplicar»: a half-written address is not to be opened.
#[derive(Default)]
pub struct Drafts(HashMap<usize, InputConfig>);

impl Drafts {
    /// The name being given to an input.
    pub fn name(&self, i: usize) -> Option<&String> {
        self.0.get(&i).map(|d| &d.name)
    }

    pub fn forget(&mut self, i: usize) {
        self.0.remove(&i);
    }
}

pub fn bus_name(bus: Bus, s: &State) -> String {
    match bus {
        Bus::Black => "Negro".into(),
        Bus::Program => "Programa".into(),
        Bus::Preview => "Previo".into(),
        Bus::Multiview => "Multiview".into(),
        Bus::Aux(n) => format!("AUX {n}"),
        Bus::Sent => "AUX (botones)".into(),
        Bus::Input(n) => match s.inputs.get(n - 1).map(|i| i.config.name.as_str()).unwrap_or("") {
            "" => format!("Entrada {n}"),
            name => format!("{n} · {name}"),
        },
    }
}

fn buses(aux: bool) -> Vec<Bus> {
    let mut all = vec![Bus::Program, Bus::Preview, Bus::Multiview];
    if aux {
        all.push(Bus::Sent);
        all.extend((1..=AUXES).map(Bus::Aux));
    }
    all.extend((1..=INPUTS).map(Bus::Input));
    all.push(Bus::Black);
    all
}

/// Some: another one was chosen.
pub fn bus_combo(ui: &mut Ui, id: impl Hash + std::fmt::Debug, width: f32, now: Bus, s: &State, aux: bool) -> Option<Bus> {
    let mut chosen = now;
    ComboBox::from_id_salt(id).width(width).truncate().selected_text(RichText::new(bus_name(now, s)).size(12.0)).show_ui(ui, |ui| {
        for b in buses(aux) {
            ui.selectable_value(&mut chosen, b, bus_name(b, s));
        }
    }).response.on_hover_text(bus_name(now, s));
    (chosen != now).then_some(chosen)
}

const KINDS: [&str; 10] = ["Vacía", "Capturadora", "Vídeo", "Imagen", "PDF", "Red (RTSP, SRT…)", "NDI®", "Color", "Barras", "Movimiento"];

fn index(k: &Kind) -> usize {
    match k {
        Kind::None => 0,
        Kind::Capture { .. } => 1,
        Kind::Video { .. } => 2,
        Kind::Image { .. } => 3,
        Kind::Pdf { .. } => 4,
        Kind::Stream { .. } => 5,
        Kind::Ndi { .. } => 6,
        Kind::Color { .. } => 7,
        Kind::Pattern { pattern: Pattern::Bars } => 8,
        Kind::Pattern { pattern: Pattern::Ball } => 9,
    }
}

fn blank(index: usize, app: &App) -> Kind {
    match index {
        1 => Kind::Capture { device: app.devices.first().map(|d| d.path.clone()).unwrap_or_default() },
        2 => Kind::Video { path: String::new() },
        3 => Kind::Image { path: String::new() },
        4 => Kind::Pdf { path: String::new(), page: 1 },
        5 => Kind::Stream { uri: String::new() },
        6 => Kind::Ndi { source: String::new() },
        7 => Kind::Color { rgb: [0, 60, 160] },
        8 => Kind::Pattern { pattern: Pattern::Bars },
        9 => Kind::Pattern { pattern: Pattern::Ball },
        _ => Kind::None,
    }
}

/// Without the spaces and line ends that come along when an address is pasted.
fn tidy(mut k: Kind) -> Kind {
    if let Kind::Video { path: text } | Kind::Image { path: text } | Kind::Pdf { path: text, .. } | Kind::Stream { uri: text } = &mut k {
        *text = text.trim().into();
    }
    // An image opened as a video, or the other way round, only gives an error.
    match &k {
        // One that already is a PDF stays at its page.
        Kind::Video { path } | Kind::Image { path } | Kind::Pdf { path, .. } => files::source(path).filter(|s| !s.same(&k)).unwrap_or(k),
        _ => k,
    }
}

fn copy_item(ui: &mut Ui, text: &str) {
    if ui.add_enabled(!text.is_empty(), egui::Button::new("Copiar")).clicked() {
        ui.ctx().copy_text(text.into());
        ui.close();
    }
}

/// A text box with a menu on the right button, for whoever does not use the keyboard.
pub fn field(ui: &mut Ui, text: &mut String, hint: &str, width: f32, limit: usize) -> Response {
    edit(ui, text, hint, width, limit, false)
}

/// One that shows dots.
pub fn secret(ui: &mut Ui, text: &mut String, hint: &str, width: f32, limit: usize) -> Response {
    edit(ui, text, hint, width, limit, true)
}

fn edit(ui: &mut Ui, text: &mut String, hint: &str, width: f32, limit: usize, hidden: bool) -> Response {
    let response = ui.add(TextEdit::singleline(text).hint_text(hint).desired_width(width).char_limit(limit).password(hidden));
    response.context_menu(|ui| {
        if !hidden {
            copy_item(ui, text);
        }
        if ui.button("Pegar").on_hover_text("Sustituye lo que hay").clicked() {
            // All of it selected, so that what comes takes its place.
            let mut state = TextEdit::load_state(ui.ctx(), response.id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()))));
            state.store(ui.ctx(), response.id);
            response.request_focus();
            ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
            ui.close();
        }
        if ui.add_enabled(!text.is_empty(), egui::Button::new("Borrar")).clicked() {
            text.clear();
            ui.close();
        }
    });
    response
}

/// The number of a DeckLink card says nothing to anybody.
fn device_label(d: &Device) -> String {
    if d.path.starts_with("decklink:") { d.name.clone() } else { format!("{} ({})", d.name, d.path) }
}

const NO_NDI: &str = "el equipo del motor no tiene NDI";
const GET_NDI: &str = "Descarga el SDK de NDI para Linux en ndi.video, instala su librería y reinicia la mesa. Está explicado en «Ayuda», en «NDI y DeckLink».";

fn complete(k: &Kind) -> bool {
    match k {
        Kind::Capture { device } => !device.is_empty(),
        Kind::Ndi { source } => !source.is_empty(),
        Kind::Video { path } | Kind::Image { path } | Kind::Pdf { path, .. } => path.trim().starts_with('/'),
        Kind::Stream { uri } => uri.contains("://"),
        _ => true,
    }
}

pub fn inputs(app: &mut App, ui: &mut Ui) {
    let Some(s) = app.state.clone() else { return };
    ui.horizontal(|ui| {
        ui.heading("Entradas");
        if ui.button("Buscar capturadoras").clicked() {
            app.send(Command::Scan);
        }
        ui.colored_label(theme::MUTED, match app.devices.len() {
            0 => "ninguna encontrada".into(),
            1 => "1 encontrada".into(),
            n => format!("{n} encontradas"),
        });
    });
    let mut browse = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for (i, state) in s.inputs.iter().enumerate() {
            let mut draft = app.drafts.0.get(&i).cloned().unwrap_or_else(|| state.config.clone());
            // Turned meanwhile: applying a new name is not to bring back the page there was.
            if draft.source.same(&state.config.source) {
                draft.source = state.config.source.clone();
            }
            egui::Frame::new().fill(theme::CARD).corner_radius(8).inner_margin(10).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_sized([24.0, 30.0], egui::Label::new(RichText::new((i + 1).to_string()).size(20.0).strong()));
                    field(ui, &mut draft.name, "Nombre", 130.0, 40);
                    let mut kind = index(&draft.source);
                    ComboBox::from_id_salt(("tipo", i)).width(150.0).height(400.0).selected_text(KINDS[kind]).show_ui(ui, |ui| {
                        for (n, name) in KINDS.iter().enumerate() {
                            ui.selectable_value(&mut kind, n, *name);
                        }
                    });
                    if kind != index(&draft.source) {
                        draft.source = blank(kind, app);
                        if matches!(draft.source, Kind::Video { .. } | Kind::Image { .. } | Kind::Pdf { .. }) {
                            browse = Some(i);
                        }
                    }
                    match &mut draft.source {
                        Kind::Capture { device } => {
                            let name = app.devices.iter().find(|d| d.path == *device).map_or(device.clone(), device_label);
                            ComboBox::from_id_salt(("dispositivo", i)).width(300.0).selected_text(if name.is_empty() { "Elige una" } else { &name }).show_ui(ui, |ui| {
                                for d in &app.devices {
                                    ui.selectable_value(device, d.path.clone(), device_label(d)).on_hover_text(d.formats.join("\n"));
                                }
                            });
                        }
                        Kind::Video { path } | Kind::Image { path } | Kind::Pdf { path, .. } => {
                            if ui.add(egui::Button::new("Elegir…").fill(theme::BLUE)).clicked() {
                                browse = Some(i);
                            }
                            field(ui, path, "o pega aquí la ruta", 220.0, 4096).on_hover_text(if path.is_empty() { "Ruta completa del fichero" } else { path.as_str() });
                        }
                        Kind::Stream { uri } => {
                            field(ui, uri, "rtsp://equipo/canal", 300.0, 4096);
                        }
                        Kind::Ndi { source } => {
                            let shown = match (&s.ndi, source.as_str()) {
                                (_, name) if !name.is_empty() => name,
                                (Some(found), _) if found.is_empty() => "Buscando en la red…",
                                _ => "Elige una",
                            }
                            .to_string();
                            if let Some(found) = &s.ndi {
                                ComboBox::from_id_salt(("ndi", i)).width(300.0).selected_text(shown).show_ui(ui, |ui| {
                                    for name in found {
                                        ui.selectable_value(source, name.clone(), name);
                                    }
                                });
                            } else {
                                ui.colored_label(theme::WARN, NO_NDI).on_hover_text(GET_NDI);
                            }
                        }
                        Kind::Color { rgb } => {
                            ui.color_edit_button_srgb(rgb);
                        }
                        // Without having to say first which of them.
                        Kind::None => {
                            if ui.button("Imagen, vídeo o PDF…").clicked() {
                                browse = Some(i);
                            }
                        }
                        Kind::Pattern { .. } => {}
                    }
                    if draft != state.config {
                        if ui.add_enabled(complete(&draft.source), egui::Button::new("Aplicar").fill(theme::BLUE)).clicked() {
                            draft.source = tidy(draft.source.clone());
                            app.send(Command::SetInput { input: i + 1, name: draft.name.clone(), source: draft.source.clone() });
                        }
                        if ui.button("Deshacer").clicked() {
                            draft = state.config.clone();
                        }
                    }
                    let (color, text) = match state.signal {
                        Signal::Empty => (theme::MUTED, "vacía".into()),
                        Signal::Connecting => (theme::WARN, "conectando…".into()),
                        Signal::Ok => (theme::GREEN.gamma_multiply(1.5), state.info.clone()),
                        Signal::Lost => (theme::ERROR, state.info.clone()),
                    };
                    ui.add(egui::Label::new(RichText::new(&text).color(color)).truncate()).on_hover_text(&text).context_menu(|ui| copy_item(ui, &text));
                });
            });
            if draft == state.config {
                app.drafts.0.remove(&i);
            } else {
                app.drafts.0.insert(i, draft);
            }
        }
    });
    if let Some(i) = browse {
        files::open(app, Purpose::Input(i));
    }
}

const SIZES: [(u32, u32); 3] = [(1280, 720), (1920, 1080), (3840, 2160)];
const RATES: [((u32, u32), &str); 7] =
    [((24, 1), "24"), ((25, 1), "25"), ((30_000, 1001), "29,97"), ((30, 1), "30"), ((50, 1), "50"), ((60_000, 1001), "59,94"), ((60, 1), "60")];

pub fn outputs(app: &mut App, ui: &mut Ui) {
    let Some(s) = app.state.clone() else { return };
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        screens(app, ui, &s);
        ui.add_space(16.0);
        remote::settings(app, ui, &s.remote);
    });
}

fn screens(app: &mut App, ui: &mut Ui, s: &State) {
    ui.heading("Salidas");
    ui.label(RichText::new("El monitor elegido se llena entero con esa señal. «Libre» lo deja para el escritorio.").small().color(theme::MUTED));
    if s.outputs.is_empty() {
        ui.colored_label(theme::WARN, "El motor no ve ningún monitor.");
    }
    for o in &s.outputs {
        egui::Frame::new().fill(theme::CARD).corner_radius(8).inner_margin(10).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_sized([160.0, 30.0], egui::Label::new(RichText::new(o.name.as_ref().unwrap_or(&o.monitor)).size(17.0).strong()).truncate());
                let mut chosen = o.bus;
                ComboBox::from_id_salt(("salida", &o.monitor)).width(170.0).selected_text(o.bus.map_or("Libre".into(), |b| bus_name(b, s))).show_ui(ui, |ui| {
                    ui.selectable_value(&mut chosen, None, "Libre");
                    for b in buses(true) {
                        ui.selectable_value(&mut chosen, Some(b), bus_name(b, s));
                    }
                });
                if chosen != o.bus {
                    app.send(Command::SetOutput { monitor: o.monitor.clone(), bus: chosen });
                }
                if let Some(t) = &o.trouble {
                    ui.colored_label(theme::ERROR, t);
                } else if o.connected {
                    ui.colored_label(theme::MUTED, format!("{}×{} a {:.2} Hz", o.width, o.height, o.hz));
                    let times = o.hz / s.format.rate();
                    if o.hz > 0.0 && (times - times.round()).abs() > 0.01 {
                        ui.colored_label(theme::WARN, format!("no va al paso de la mesa ({:.2} fps): el movimiento dará tirones", s.format.rate()));
                    }
                } else {
                    ui.colored_label(theme::ERROR, "desconectado");
                }
            });
        });
    }
    ui.add_space(16.0);
    ui.heading("Salidas por NDI®");
    ui.label(RichText::new("Los demás equipos de la red las ven como «PixelSwitch Programa», «PixelSwitch AUX 1»… NDI® es una marca registrada de Vizrt NDI AB.").small().color(theme::MUTED));
    if s.ndi.is_some() {
        ui.horizontal_wrapped(|ui| {
            for bus in [Bus::Program, Bus::Preview, Bus::Multiview, Bus::Sent].into_iter().chain((1..=AUXES).map(Bus::Aux)) {
                let mut on = s.ndi_outputs.contains(&bus);
                if ui.checkbox(&mut on, bus_name(bus, s)).changed() {
                    app.send(Command::SetNdi { bus, on });
                }
            }
        });
    } else {
        ui.colored_label(theme::WARN, format!("Sin NDI: {NO_NDI}."));
        ui.colored_label(theme::MUTED, GET_NDI);
    }
    ui.add_space(16.0);
    ui.heading("Formato de la mesa");
    ui.label(RichText::new("Al cambiarlo se reinician todas las entradas: se ve un corte.").small().color(theme::MUTED));
    let mut format: Format = s.format;
    ui.horizontal(|ui| {
        ComboBox::from_id_salt("tamaño").selected_text(format!("{}×{}", format.width, format.height)).show_ui(ui, |ui| {
            for (w, h) in SIZES {
                if ui.selectable_label((format.width, format.height) == (w, h), format!("{w}×{h}")).clicked() {
                    (format.width, format.height) = (w, h);
                }
            }
        });
        let now = RATES.iter().find(|r| r.0 == format.fps).map_or_else(|| format!("{:.2}", format.rate()), |r| r.1.into());
        ComboBox::from_id_salt("ritmo").selected_text(format!("{now} fps")).show_ui(ui, |ui| {
            for (fps, name) in RATES {
                ui.selectable_value(&mut format.fps, fps, format!("{name} fps"));
            }
        });
    });
    if format != s.format {
        app.send(Command::SetFormat { format });
    }
}
