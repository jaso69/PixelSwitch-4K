//! `pixelswitch`: the operator's interface, which starts the engine in a process of its
//! own: if this one fails or is closed, the outputs go on. It keeps nothing of its own: it paints what the
//! engine says, so there may be several at once.

mod files;
mod help;
mod memory;
mod motor;
mod net;
mod pip;
mod remote;
mod setup;
mod sound;
mod surface;
mod take;
mod theme;
mod titles;

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, ColorImage, FontId, Key, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2};
use pixelswitch_proto::{Bus, Command, Device, Effect, INPUTS, PORT, Signal, SoundDevice, State, multiview};
use net::{Link, Net};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Mixer,
    Pip,
    Titles,
    Memories,
    Inputs,
    Sound,
    Outputs,
    Surface,
    Take,
    Help,
}

/// The sections of the help have the same names.
const PAGES: [(&str, Page); 10] = [
    ("Mesa", Page::Mixer),
    ("PiP y croma", Page::Pip),
    ("Rótulos", Page::Titles),
    ("Presets", Page::Memories),
    ("Entradas", Page::Inputs),
    ("Sonido", Page::Sound),
    ("Salidas y formato", Page::Outputs),
    ("Mandos", Page::Surface),
    ("Grabar y emitir", Page::Take),
    ("Ayuda", Page::Help),
];

pub struct App {
    link: Link,
    addr: String,
    /// None: the mixer is another computer's.
    motor: Option<motor::Motor>,
    pub surface: surface::Surface,
    pub mandos: surface::page::Editor,
    /// The other computer asks for its password.
    login: Option<remote::Login>,
    /// Why it does not let anybody in.
    denied: Option<String>,
    /// The new password, being written.
    pub password: String,
    /// Asking what to do with the engine.
    closing: bool,
    pub state: Option<State>,
    /// Live, of `viewing`.
    pub picture: Option<TextureHandle>,
    /// The same, to look at its colours.
    pub pixels: Option<Arc<ColorImage>>,
    viewing: Bus,
    pub pip: pip::Editor,
    pub titles: titles::Editor,
    pub memory: memory::Editor,
    /// Choosing a file.
    pub browser: Option<files::Browser>,
    /// The folder of the last one chosen.
    pub last_dir: Option<String>,
    pub devices: Vec<Device>,
    pub sound_inputs: Vec<SoundDevice>,
    pub sound_outputs: Vec<SoundDevice>,
    pub meters: sound::Meters,
    pub take: Option<take::Draft>,
    /// Whether the broadcast is really to be cut.
    pub asking_stop: bool,
    message: Option<(String, Instant)>,
    page: Page,
    /// The one the help was opened from.
    before: Page,
    help: help::Reader,
    drawer: Drawer,
    /// The lever goes back and forth, as a real one: which end is the start now.
    lever_up: bool,
    /// Where the hand has it (None: not held).
    lever: Option<f32>,
    /// It got to the end: nothing more until it is let go.
    lever_done: bool,
    pub drafts: setup::Drafts,
}

/// PixelSwitch 4K: mesa de mezclas de vídeo. Sin nada más, abre la interfaz y arranca el
/// motor si no lo está ya.
#[derive(clap::Parser)]
#[command(name = "pixelswitch", version)]
struct Cli {
    /// Maneja la mesa de otro equipo (EQUIPO o EQUIPO:PUERTO), sin arrancar ninguna aquí
    #[arg(long, value_name = "EQUIPO")]
    conectar: Option<String>,
    #[command(subcommand)]
    only: Option<Only>,
}

#[derive(clap::Subcommand)]
enum Only {
    /// Solo el motor, sin interfaz: para equipos dedicados
    Motor(pixelswitch_motor::Args),
    /// Abre o cierra el control desde otros equipos (la mesa tiene que estar en marcha)
    Red {
        #[command(subcommand)]
        what: remote::Red,
    },
    /// Solo los mandos (Stream Deck y MIDI) para la mesa de este equipo, sin interfaz
    Mandos,
    /// Apaga la mesa de este equipo, aunque la interfaz esté cerrada
    Apagar,
}

fn main() -> anyhow::Result<()> {
    let cli = <Cli as clap::Parser>::parse();
    match cli.only {
        Some(Only::Motor(args)) => pixelswitch_motor::run(args),
        Some(Only::Red { what }) => return remote::run(what),
        Some(Only::Mandos) => return surface::alone(format!("127.0.0.1:{PORT}")),
        Some(Only::Apagar) => return motor::turn_off(),
        None => {}
    }
    let (addr, motor) = match cli.conectar {
        None => (format!("127.0.0.1:{PORT}"), Some(motor::Motor::start())),
        Some(a) if a.contains(':') => (a, None),
        Some(a) => (format!("{a}:{PORT}"), None),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("PixelSwitch 4K").with_app_id("pixelswitch").with_inner_size([1280.0, 860.0]).with_min_inner_size([1180.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "pixelswitch",
        options,
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx);
            let (tx, rx) = std::sync::mpsc::channel();
            let link = Link::start(addr.clone(), Some(cc.egui_ctx.clone()), tx.clone());
            let ctx = cc.egui_ctx.clone();
            Ok(Box::new(App {
                surface: surface::start(tx, rx, link.order(), Box::new(move || ctx.request_repaint())),
                mandos: Default::default(),
                link,
                addr,
                motor,
                login: None,
                denied: None,
                password: String::new(),
                closing: false,
                state: None,
                picture: None,
                pixels: None,
                viewing: Bus::Multiview,
                pip: Default::default(),
                titles: Default::default(),
                memory: Default::default(),
                browser: None,
                last_dir: None,
                devices: Vec::new(),
                sound_inputs: Vec::new(),
                sound_outputs: Vec::new(),
                meters: Default::default(),
                take: None,
                asking_stop: false,
                message: None,
                page: Page::Mixer,
                before: Page::Mixer,
                help: Default::default(),
                drawer: Drawer::Pip,
                lever_up: false,
                lever: None,
                lever_done: false,
                drafts: Default::default(),
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("no se puede abrir la ventana: {e}"))
}

/// A lit key, as on a mixer's panel.
pub fn key(ui: &mut Ui, size: Vec2, top: &str, bottom: &str, lit: Option<Color32>) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let edge = if response.hovered() { theme::ACCENT } else { theme::LINE };
    let fill = lit.unwrap_or(theme::KEY);
    let painter = ui.painter_at(rect);
    painter.rect(rect, 6.0, if response.is_pointer_button_down_on() { fill.gamma_multiply(0.7) } else { fill }, Stroke::new(1.0, edge), StrokeKind::Inside);
    let ink = if lit.is_some() { Color32::WHITE } else { theme::TEXT };
    if bottom.is_empty() {
        painter.text(rect.center(), Align2::CENTER_CENTER, top, FontId::proportional(17.0), ink);
    } else {
        painter.text(rect.center() - Vec2::new(0.0, 8.0), Align2::CENTER_CENTER, top, FontId::proportional(18.0), ink);
        let mut name = bottom.to_string();
        let font = FontId::proportional(11.0);
        // Cut to fit.
        while !name.is_empty() && painter.layout_no_wrap(name.clone(), font.clone(), ink).size().x > size.x - 8.0 {
            name.pop();
        }
        painter.text(rect.center() + Vec2::new(0.0, 12.0), Align2::CENTER_CENTER, name, font, ink);
    }
    response
}

/// What is under the keys of the mixer's page.
#[derive(Clone, Copy, PartialEq)]
enum Drawer {
    Pip,
    Titles,
    Scenes,
    Aux,
}

impl Drawer {
    fn name(self) -> &'static str {
        match self {
            Drawer::Pip => "PiP",
            Drawer::Titles => "Rótulos y logo",
            Drawer::Scenes => "Presets",
            Drawer::Aux => "AUX",
        }
    }

    /// Red: something of it is on air. Green: only in the preview.
    fn light(self, s: &State) -> Option<Color32> {
        let (air, ahead) = match self {
            Drawer::Pip => (s.pips.iter().any(|p| p.on || p.level > 0.0), s.pips.iter().any(|p| p.preview)),
            Drawer::Titles => (s.titles.air.is_some() || s.titles.level > 0.0 || s.logo.on || s.logo.level > 0.0, s.titles.preview.is_some() || s.logo.preview),
            Drawer::Scenes | Drawer::Aux => (false, false),
        };
        if air { Some(theme::RED) } else { ahead.then_some(theme::GREEN) }
    }
}

/// With a light, for what it has inside and cannot be seen.
fn tab(ui: &mut Ui, name: &str, open: bool, light: Option<Color32>) -> Response {
    let ink = if open { Color32::WHITE } else { theme::MUTED };
    let text = ui.painter().layout_no_wrap(name.into(), FontId::proportional(15.0), ink);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(text.size().x + 48.0, 30.0), Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect(rect, 6.0, if open { theme::BLUE } else { theme::BG }, Stroke::new(1.0, if response.hovered() { theme::ACCENT } else { theme::LINE }), StrokeKind::Inside);
    painter.galley(rect.center() - text.size() / 2.0, text, ink);
    if let Some(color) = light {
        let at = Pos2::new(rect.right() - 13.0, rect.center().y);
        painter.circle(at, 5.0, color.gamma_multiply(1.3), Stroke::new(1.0, Color32::WHITE));
    }
    response.on_hover_text(match light {
        Some(theme::RED) => "Hay algo en el aire",
        Some(_) => "Hay algo en el previo",
        None => name,
    })
}

impl App {
    /// The engine is this computer's.
    pub fn here(&self) -> bool {
        self.motor.is_some()
    }

    pub fn send(&self, order: Command) {
        self.link.send(&order);
    }

    pub fn warn(&mut self, text: &str) {
        self.message = Some((text.into(), Instant::now()));
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.link.rx.try_recv() {
            match msg {
                Net::State(s) => (self.state, self.login, self.denied) = (Some(*s), None, None),
                Net::Locked(why) => self.login = Some(remote::Login::new(why)),
                Net::Denied(why) => self.denied = Some(why),
                Net::Devices(video, into, out) => (self.devices, self.sound_inputs, self.sound_outputs) = (video, into, out),
                Net::Levels(channels, master) => self.meters.take(channels, master),
                Net::Files(l) => {
                    if let Some(b) = &mut self.browser {
                        b.take(l);
                    }
                }
                Net::Thumb(path, p) => {
                    if let Some(b) = &mut self.browser {
                        b.thumb(ctx, path, p);
                    }
                }
                Net::Error(e) => self.message = Some((e, Instant::now())),
                Net::Gone => {
                    self.state = None;
                    // What a new connection asks for.
                    self.viewing = Bus::Multiview;
                    self.browser = None;
                    self.lever = None;
                }
                Net::Picture(bus, _) if bus != self.viewing => {}
                Net::Picture(_, p) => {
                    let p = Arc::new(p);
                    self.pixels = Some(p.clone());
                    match &mut self.picture {
                        Some(t) => t.set(p, TextureOptions::LINEAR),
                        None => self.picture = Some(ctx.load_texture("directo", p, TextureOptions::LINEAR)),
                    }
                }
            }
        }
        if self.message.as_ref().is_some_and(|m| m.1.elapsed() > Duration::from_secs(5)) {
            self.message = None;
        }
    }

    fn go(&mut self, page: Page) {
        self.pip.stop_picking();
        self.surface.status.lock().unwrap().learning = false;
        if page == Page::Help {
            if self.page != Page::Help {
                self.before = self.page;
                // With the mixer not going, what to do about it.
                let name = if self.state.is_none() { "Si algo falla" } else { PAGES.iter().find(|p| p.1 == self.page).map_or("", |p| p.0) };
                self.help.open(name);
            }
            self.page = page;
            return;
        }
        // Back from the help, what was half written is still there.
        if self.page != Page::Help || self.before != page {
            self.drafts = Default::default();
            self.take = None;
            self.password.clear();
        }
        self.page = page;
        if matches!(page, Page::Inputs | Page::Sound) {
            self.send(Command::Scan);
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            // In a narrow window, closer together: what is recording and the warnings have to fit.
            let usual = (ui.spacing().item_spacing.x, ui.spacing().button_padding.x);
            if ui.available_width() < 1400.0 {
                (ui.spacing_mut().item_spacing.x, ui.spacing_mut().button_padding.x) = (4.0, 7.0);
            }
            for (name, page) in PAGES {
                if ui.selectable_label(self.page == page, RichText::new(name).size(16.0)).clicked() {
                    self.go(page);
                }
            }
            (ui.spacing_mut().item_spacing.x, ui.spacing_mut().button_padding.x) = usual;
            ui.separator();
            let room = ui.available_width();
            // First what has to be always seen, and the message in what is left.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(s) = &self.state {
                    let both = s.record.on && s.stream.on;
                    let busy = if both { 300.0 } else if s.record.on || s.stream.on { 180.0 } else { 0.0 };
                    let slow = s.stats.lost_now > 0 || (s.stats.fps < s.format.rate() * 0.98 && s.stats.fps > 0.0);
                    let lost = format!("{} perdidos", s.stats.lost_now);
                    let text = if room - busy > 420.0 { format!("{} · {:.1} fps · {lost}", s.format, s.stats.fps) } else { format!("{:.1} fps", s.stats.fps) };
                    ui.colored_label(if slow { theme::WARN } else { theme::MUTED }, text).on_hover_text(format!(
                        "{}\n{lost} en el último minuto, {} desde que se abrió la mesa\n{}\n{} ms por fotograma, {} el peor",
                        s.format, s.stats.lost, s.stats.gpu, s.stats.frame_ms, s.stats.worst_ms
                    ));
                    // Always, and above all while recording: it is how it is known that there is sound.
                    sound::small_meter(ui, &self.meters, s.audio.mute, if room - busy > 200.0 { 110.0 } else { 60.0 });
                    if take::lights(ui, s, both && room < 480.0) {
                        self.page = Page::Take;
                    }
                }
                if let Some((m, _)) = &self.message {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(m).color(theme::WARN)).truncate()).on_hover_text(m);
                    });
                }
            });
        });
    }

    fn waiting(&self) -> String {
        match &self.motor {
            Some(m) => match m.trouble() {
                Some(why) => format!("El motor no arranca:\n\n{why}\n\nRegistro: {}", motor::log_path().display()),
                None => "Arrancando…".into(),
            },
            None => match &self.denied {
                Some(why) => format!("La mesa de {} no deja entrar:\n\n{why}", self.addr),
                None => format!("Esperando a la mesa de {}…", self.addr),
            },
        }
    }

    /// Closing the window: with something on air, or an engine that was already there,
    /// it is the operator who says whether it is turned off.
    fn close(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing
            && let (Some(motor), Some(s)) = (&self.motor, &self.state)
        {
            if motor.ours() && !s.record.on && !s.stream.on && !s.outputs.iter().any(|o| o.connected && o.bus.is_some()) {
                self.send(Command::Quit);
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.closing = true;
            }
            return;
        }
        if !self.closing {
            return;
        }
        egui::Modal::new(egui::Id::unique("cerrar")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading("¿Qué hago con la mesa?");
            ui.label("Si la dejas en marcha, las salidas siguen en el aire y al abrir PixelSwitch 4K vuelves a manejarla. Para cerrar una salida desde su monitor: Alt+F4.");
            let busy = self.state.as_ref().map(|s| (s.record.on, s.stream.on));
            if let Some((record, stream)) = busy && (record || stream) {
                let what = match (record, stream) {
                    (true, true) => "Se está grabando y emitiendo: apagar cierra la grabación y corta la emisión.",
                    (true, false) => "Se está grabando: apagar cierra la grabación.",
                    _ => "Se está emitiendo: apagar corta la emisión.",
                };
                ui.colored_label(theme::WARN, what);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let leave = ui.button("Dejarla en marcha").clicked();
                let off = ui.add(egui::Button::new("Apagar todo").fill(theme::RED)).clicked();
                if off {
                    self.send(Command::Quit);
                }
                if leave || off {
                    // `closing` stays: the close that comes now is not asked about.
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if ui.button("Cancelar").clicked() {
                    self.closing = false;
                }
            });
        });
    }

    /// Keys 1 to 8, preview; with Shift, program; space, CUT; Enter, AUTO.
    fn shortcuts(&self, ctx: &egui::Context) {
        if self.page != Page::Mixer || ctx.egui_wants_keyboard_input() {
            return;
        }
        const KEYS: [Key; INPUTS] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8];
        let events = ctx.input(|i| i.events.clone());
        for e in events {
            // By the key's place too: with Shift the character is another one.
            let egui::Event::Key { key, physical_key, pressed: true, repeat: false, modifiers } = e else { continue };
            if modifiers.ctrl || modifiers.alt {
                continue;
            }
            let number = KEYS.iter().position(|k| *k == key || Some(*k) == physical_key);
            match (number, key) {
                (Some(i), _) if modifiers.shift => self.send(Command::Program { input: i + 1 }),
                (Some(i), _) => self.send(Command::Preview { input: i + 1 }),
                (None, Key::Space) => self.send(Command::Cut),
                (None, Key::Enter) => self.send(Command::Auto),
                _ => {}
            }
        }
    }

    fn mixer(&mut self, ui: &mut Ui) {
        let Some(s) = self.state.clone() else { return };
        let keys = 328.0;
        let room = ui.available_size();
        let aspect = s.format.width as f32 / s.format.height as f32;
        let height = (room.y - keys).max(150.0).min(room.x / aspect);
        ui.vertical_centered(|ui| {
            let (rect, response) = ui.allocate_exact_size(Vec2::new(height * aspect, height), Sense::click());
            if let Some(t) = &self.picture {
                ui.painter().image(t.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            if response.clicked() && let Some(p) = response.interact_pointer_pos() {
                let at = (p - rect.min) / rect.size();
                for (bus, [x, y, w, h]) in multiview() {
                    if let Bus::Input(input) = bus && at.x >= x && at.x < x + w && at.y >= y && at.y < y + h {
                        self.send(Command::Preview { input });
                    }
                }
            }
        });
        ui.horizontal_top(|ui| {
            let side = 330.0;
            let width = ((ui.available_width() - side - 90.0) / INPUTS as f32 - 8.0).clamp(48.0, 110.0);
            ui.vertical(|ui| {
                self.sending(ui, &s, width);
                for (name, color, on) in [("PGM", theme::RED, s.program), ("PVW", theme::GREEN, s.preview)] {
                    ui.horizontal(|ui| {
                        ui.add_sized([56.0, 58.0], egui::Label::new(RichText::new(name).strong().color(theme::MUTED)));
                        for (i, input) in s.inputs.iter().enumerate() {
                            let n = i + 1;
                            // Both are on air in the middle of a transition.
                            let lit = if n == on { Some(if s.position > 0.0 { theme::RED } else { color }) } else { None };
                            let name = if input.signal == Signal::Lost { "SIN SEÑAL" } else { &input.config.name };
                            if key(ui, Vec2::new(width, 58.0), &n.to_string(), if name.is_empty() { "—" } else { name }, lit).clicked() {
                                self.send(if color == theme::RED { Command::Program { input: n } } else { Command::Preview { input: n } });
                            }
                        }
                    });
                }
                self.drawers(ui, &s, (width + 8.0) * INPUTS as f32 - 8.0);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                self.tbar(ui, &s);
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| self.transition(ui, &s));
            });
        });
    }

    /// Which auxiliary is sent, and by where.
    fn sending(&mut self, ui: &mut Ui, s: &State, width: f32) {
        ui.horizontal(|ui| {
            ui.add_sized([56.0, 58.0], egui::Label::new(RichText::new("AUX").strong().color(theme::MUTED)));
            for (i, bus) in s.aux.iter().enumerate() {
                let n = i + 1;
                let lost = matches!(bus, Bus::Input(k) if s.inputs.get(k - 1).is_some_and(|i| i.signal == Signal::Lost));
                let name = if lost { "SIN SEÑAL".into() } else { setup::bus_name(*bus, s) };
                if key(ui, Vec2::new(width, 58.0), &format!("AUX {n}"), &name, (s.sent == n).then_some(theme::RED)).clicked() {
                    self.send(Command::SendAux { aux: n });
                }
            }
            let mut by: Vec<String> = s.outputs.iter().filter(|o| o.bus == Some(Bus::Sent)).map(|o| {
                let name = o.name.as_ref().unwrap_or(&o.monitor);
                if o.connected { name.clone() } else { format!("{name} (desconectado)") }
            }).collect();
            if s.ndi_outputs.contains(&Bus::Sent) {
                by.push("NDI".into());
            }
            if by.is_empty() {
                if ui.button("Elegir por dónde sale…").on_hover_text("En «Salidas y formato», pon «AUX (botones)» en un monitor o por NDI").clicked() {
                    self.go(Page::Outputs);
                }
            } else {
                ui.add(egui::Label::new(RichText::new(format!("Sale por {}", by.join(", "))).color(theme::MUTED)).truncate());
            }
        });
    }

    /// What is not used all the time, one thing at a time.
    fn drawers(&mut self, ui: &mut Ui, s: &State, width: f32) {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            // In line with the keys.
            ui.add_space(64.0);
            for d in [Drawer::Pip, Drawer::Titles, Drawer::Scenes, Drawer::Aux] {
                if tab(ui, d.name(), self.drawer == d, d.light(s)).clicked() {
                    self.drawer = d;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(64.0);
            egui::Frame::new().fill(theme::CARD).corner_radius(8).inner_margin(8).show(ui, |ui| {
                ui.set_width(width - 16.0);
                // The same with any of them, so that nothing moves.
                ui.set_height(54.0);
                ui.vertical(|ui| {
                    if self.drawer != Drawer::Aux {
                        ui.add_space(11.0);
                    }
                    // True: to the page where it is prepared.
                    let (more, page) = match self.drawer {
                        Drawer::Pip => (pip::row(self, ui, s), Page::Pip),
                        Drawer::Titles => (titles::row(self, ui, s), Page::Titles),
                        Drawer::Scenes => (memory::row(self, ui, s), Page::Memories),
                        Drawer::Aux => return self.auxes(ui, s),
                    };
                    if more {
                        self.page = page;
                    }
                });
            });
        });
    }

    fn auxes(&self, ui: &mut Ui, s: &State) {
        ui.horizontal(|ui| {
            for (i, now) in s.aux.iter().enumerate() {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(RichText::new(format!("AUX {}", i + 1)).small().color(theme::MUTED));
                    if let Some(source) = setup::bus_combo(ui, ("aux", i), *now, s, false) {
                        self.send(Command::Aux { aux: i + 1, source });
                    }
                });
            }
        });
    }

    fn transition(&mut self, ui: &mut Ui, s: &State) {
        ui.spacing_mut().item_spacing = Vec2::splat(6.0);
        egui::Grid::new("efectos").spacing([6.0, 6.0]).show(ui, |ui| {
            for (i, e) in Effect::ALL.into_iter().enumerate() {
                if ui.add_sized([112.0, 28.0], egui::Button::selectable(s.effect == e, e.label())).clicked() {
                    self.send(Command::Transition { effect: e, ms: s.ms });
                }
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
            let mut seconds = s.ms as f32 / 1000.0;
            if ui.add_sized([112.0, 28.0], egui::DragValue::new(&mut seconds).speed(0.02).range(0.0..=10.0).fixed_decimals(1).suffix(" s")).on_hover_text("Duración de AUTO").changed() {
                self.send(Command::Transition { effect: s.effect, ms: (seconds * 1000.0).round() as u32 });
            }
        });
        ui.horizontal(|ui| {
            if key(ui, Vec2::new(112.0, 56.0), "CUT", "", None).clicked() {
                self.send(Command::Cut);
            }
            if key(ui, Vec2::new(112.0, 56.0), "AUTO", "", s.running.then_some(theme::RED)).clicked() {
                self.send(Command::Auto);
            }
        });
        let lit = (s.ftb || s.ftb_level > 0.0).then_some(theme::RED);
        if key(ui, Vec2::new(230.0, 38.0), if s.ftb { "A NEGRO (pulsa para volver)" } else { "FUNDIDO A NEGRO" }, "", lit).clicked() {
            self.send(Command::Ftb);
        }
    }

    fn tbar(&mut self, ui: &mut Ui, s: &State) {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(62.0, 216.0), Sense::click_and_drag());
        let (top, bottom) = (rect.top() + 16.0, rect.bottom() - 16.0);
        if response.dragged() && !self.lever_done && let Some(p) = response.interact_pointer_pos() {
            let place = ((bottom - p.y) / (bottom - top)).clamp(0.0, 1.0);
            let position = if self.lever_up { 1.0 - place } else { place };
            if self.lever != Some(position) {
                self.lever = Some(position);
                self.send(Command::Tbar { position });
            }
            if position >= 0.999 {
                // Program and preview have swapped: this end is now the start.
                self.lever_up = !self.lever_up;
                self.lever_done = true;
                self.lever = Some(0.0);
            }
        }
        if response.drag_stopped() || !response.is_pointer_button_down_on() {
            self.lever = None;
            self.lever_done = false;
        }
        let position = self.lever.unwrap_or(s.position);
        let place = if self.lever_up { 1.0 - position } else { position };
        let y = bottom - place * (bottom - top);
        let painter = ui.painter_at(rect);
        painter.rect(rect, 8.0, theme::CARD, Stroke::new(1.0, theme::LINE), StrokeKind::Inside);
        painter.line_segment([Pos2::new(rect.center().x, top), Pos2::new(rect.center().x, bottom)], Stroke::new(6.0, theme::BG));
        let handle = Rect::from_center_size(Pos2::new(rect.center().x, y), Vec2::new(50.0, 22.0));
        painter.rect(handle, 5.0, if position > 0.0 { theme::RED } else { theme::MUTED }, Stroke::new(1.0, theme::TEXT), StrokeKind::Inside);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.close(&ctx);
        files::window(self, &ctx);
        if !self.closing {
            if ctx.input(|i| i.key_pressed(Key::F1)) {
                self.go(if self.page == Page::Help { self.before } else { Page::Help });
            }
            self.shortcuts(&ctx);
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG).inner_margin(12.0)).show(ui, |ui| {
            self.header(ui);
            // Before anything else: it is needed most when the engine does not start.
            if self.page == Page::Help {
                self.help.page(ui);
                return;
            }
            if self.state.is_none() && self.motor.as_ref().is_some_and(|m| m.off()) {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.4);
                    ui.label(RichText::new("La mesa está apagada").size(20.0).color(theme::WARN));
                    if key(ui, Vec2::new(180.0, 48.0), "ENCENDER", "", Some(theme::BLUE)).clicked() {
                        self.motor = Some(motor::Motor::start());
                    }
                });
                return;
            }
            if self.state.is_none() && remote::ask(ui, &self.addr, &mut self.login, &self.link) {
                return;
            }
            if self.state.is_none() {
                ui.centered_and_justified(|ui| ui.label(RichText::new(self.waiting()).size(20.0).color(theme::WARN)));
                return;
            }
            let view = match self.page {
                Page::Pip => self.pip.picking().map_or(Bus::Preview, Bus::Input),
                Page::Titles => Bus::Preview,
                _ => Bus::Multiview,
            };
            if view != self.viewing {
                (self.viewing, self.picture, self.pixels) = (view, None, None);
                self.send(Command::View { bus: Some(view) });
            }
            match self.page {
                Page::Mixer => self.mixer(ui),
                Page::Pip => pip::page(self, ui),
                Page::Titles => titles::page(self, ui),
                Page::Memories => memory::page(self, ui),
                Page::Inputs => setup::inputs(self, ui),
                Page::Sound => sound::page(self, ui),
                Page::Outputs => setup::outputs(self, ui),
                Page::Surface => surface::page::page(self, ui),
                Page::Take => take::page(self, ui),
                Page::Help => {}
            }
        });
    }
}
