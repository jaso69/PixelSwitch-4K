//! The page for the pictures in picture: they are placed by hand on the preview.

use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ColorImage, ComboBox, CursorIcon, DragValue, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Command, INPUTS, Kind, PIP_BORDER_MAX, Pip, PipState, State};

use crate::{App, key, theme};

/// Without a picture by then, there is none.
const PATIENCE: Duration = Duration::from_secs(3);
/// How near the corner has to be grabbed to change the size.
const CORNER: f32 = 16.0;
/// What is being changed is shown as asked for, not as the engine last said.
const FRESH: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, PartialEq)]
enum Grip {
    Move,
    Size,
}

/// Taking the colour of the key from the input itself.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    /// Found by itself.
    Auto(Instant),
    /// With a click on the picture.
    Hand,
}

/// Few things at a time: there is no time to look for them.
#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Box,
    Key,
}

#[derive(Default)]
pub struct Editor {
    tab: Tab,
    /// From 0.
    which: usize,
    draft: Option<(Pip, Instant)>,
    grip: Option<Grip>,
    /// With the number of the input.
    pick: Option<(Pick, usize)>,
}

impl Editor {
    /// The input whose colours are being looked at, which has to be seen as it comes.
    pub fn picking(&self) -> Option<usize> {
        self.pick.map(|p| p.1)
    }

    pub fn stop_picking(&mut self) {
        self.pick = None;
    }
}

fn average(pixels: &[Color32]) -> Option<[u8; 3]> {
    let n = pixels.len() as u32;
    let sum = pixels.iter().fold([0u32; 3], |s, p| [s[0] + p.r() as u32, s[1] + p.g() as u32, s[2] + p.b() as u32]);
    (n > 0).then(|| sum.map(|v| (v / n) as u8))
}

/// The green or the blue of the cloth: the one there is more of.
fn backdrop(p: &ColorImage) -> Option<[u8; 3]> {
    let excess = |c: &Color32, green: bool| {
        let (r, g, b) = (c.r() as i32, c.g() as i32, c.b() as i32);
        if green { g - r.max(b) } else { b - r.max(g) }
    };
    let seen: Vec<Color32> = p.pixels().iter().step_by(7).copied().collect();
    let of = |green| seen.iter().filter(|c| excess(c, green) > 24).copied().collect::<Vec<_>>();
    let (greens, blues) = (of(true), of(false));
    let green = greens.len() >= blues.len();
    let mut cloth = if green { greens } else { blues };
    if cloth.len() * 20 < seen.len() {
        return None;
    }
    // Neither the shadows and edges nor the brightest spots.
    cloth.sort_by_key(|c| excess(c, green));
    average(&cloth[cloth.len() / 4..(cloth.len() * 3 / 4).max(cloth.len() / 4 + 1)])
}

/// Around a point, given as fractions.
fn sample(p: &ColorImage, at: Vec2) -> Option<[u8; 3]> {
    let [w, h] = p.resolution();
    let (x, y) = ((at.x * w as f32) as usize, (at.y * h as f32) as usize);
    let near: Vec<Color32> = (y.saturating_sub(4)..(y + 5).min(h)).flat_map(|y| (x.saturating_sub(4)..(x + 5).min(w)).map(move |x| y * w + x)).map(|i| p.pixels()[i]).collect();
    average(&near)
}

fn places() -> [(&'static str, f32, f32); 6] {
    [
    (tr("Arriba izq.", "Top left"), 0.0, 0.0),
    (tr("Arriba dcha.", "Top right"), 1.0, 0.0),
    (tr("Centro izq.", "Mid left"), 0.0, 0.5),
    (tr("Centro dcha.", "Mid right"), 1.0, 0.5),
    (tr("Abajo izq.", "Bottom left"), 0.0, 1.0),
    (tr("Abajo dcha.", "Bottom right"), 1.0, 1.0),
    ]
}
/// Width over height.
fn shapes() -> [(&'static str, Option<f32>); 3] {
    [(tr("Entera", "Whole"), None), (tr("Cuadrada", "Square"), Some(1.0)), (tr("Vertical", "Portrait"), Some(9.0 / 16.0))]
}

fn source_name(s: &State, n: usize) -> String {
    let name = s.inputs.get(n.wrapping_sub(1)).map(|i| i.config.name.as_str()).unwrap_or_default();
    if name.is_empty() { t!("Entrada {n}", "Input {n}") } else { format!("{n} · {name}") }
}

/// Puts one of them on air, or takes it off.
fn air(app: &App, ui: &mut Ui, i: usize, p: &PipState, name: String, width: f32) {
    let lit = p.on || p.level > 0.0;
    let air = egui::Button::new(RichText::new(name).color(if lit { Color32::WHITE } else { theme::TEXT })).truncate().fill(if lit { theme::RED } else { theme::KEY });
    if ui.add_sized([width, 32.0], air).on_hover_text(if p.on { tr("Quitar del aire", "Take off air") } else { tr("Poner en el aire", "Put on air") }).clicked() {
        app.send(Command::Pip { pip: i + 1, on: !p.on });
    }
}

/// To see it only in the preview.
fn look(app: &App, ui: &mut Ui, i: usize, p: &PipState) {
    let look = egui::Button::new(tr("Previo", "Preview")).fill(if p.preview { theme::GREEN } else { theme::KEY });
    if ui.add_sized([74.0, 32.0], look).on_hover_text(tr("Verla solo en el previo, para prepararla", "See it only in the preview, to get it ready")).clicked() {
        app.send(Command::PipPreview { pip: i + 1, on: !p.preview });
    }
}

/// Changes places with the program.
fn swap(app: &mut App, ui: &mut Ui, i: usize, p: &PipState) {
    let button = egui::Button::new(tr("Invertir", "Swap")).fill(theme::KEY).min_size(Vec2::new(74.0, 32.0));
    let why = if p.config.key.on { tr("Con croma no se puede invertir: se vería la tela", "It cannot be swapped with chroma key: the backdrop would show") } else { tr("Primero hay que poner el PiP en el aire", "The PiP has to be on air first") };
    let response = ui.add_enabled(p.on && !p.config.key.on, button);
    if response.on_hover_text(tr("Lo del PiP pasa a pantalla completa, y lo del programa al PiP. Otra vez, y vuelve como estaba", "The PiP goes full screen, and the program goes to the PiP. Press again to go back")).on_disabled_hover_text(why).clicked() {
        // What was being adjusted had the other input.
        app.pip.draft = None;
        app.send(Command::SwapPip { pip: i + 1 });
    }
}

/// In the mixer's page. True: to the page where they are adjusted.
pub fn row(app: &mut App, ui: &mut Ui, s: &State) -> bool {
    let mut adjust = false;
    ui.horizontal(|ui| {
        let width = ((ui.available_width() - 2.0 * 90.0 - 100.0) / 2.0).clamp(80.0, 170.0);
        for (i, p) in s.pips.iter().enumerate() {
            if p.config.source == 0 {
                if ui.add_sized([width + 82.0, 32.0], egui::Button::new(RichText::new(t!("PiP {}: añadir…", "PiP {}: add…", i + 1)).color(theme::MUTED))).clicked() {
                    (app.pip.which, app.pip.tab, adjust) = (i, Tab::Box, true);
                }
                continue;
            }
            air(app, ui, i, p, format!("PiP {}: {}", i + 1, source_name(s, p.config.source)), width);
            swap(app, ui, i, p);
        }
        adjust |= ui.button(tr("Ajustar", "Adjust")).clicked();
    });
    adjust
}

pub fn page(app: &mut App, ui: &mut Ui) {
    let Some(s) = app.state.clone() else { return };
    let which = app.pip.which.min(s.pips.len().saturating_sub(1));
    let Some(now) = s.pips.get(which) else { return };
    app.pip.draft.take_if(|d| d.1.elapsed() > FRESH && app.pip.grip.is_none());
    let before = app.pip.draft.as_ref().map_or_else(|| now.config.clone(), |d| d.0.clone());
    let mut p = before.clone();

    ui.horizontal(|ui| {
        for (name, tab) in [("PiP", Tab::Box), (tr("Croma", "Chroma"), Tab::Key)] {
            if crate::tab(ui, name, app.pip.tab == tab, None).clicked() {
                (app.pip.tab, app.pip.pick, app.pip.grip) = (tab, None, None);
            }
        }
        ui.separator();
        for (i, state) in s.pips.iter().enumerate() {
            let lit = if state.on { Some(theme::RED) } else if i == which { Some(theme::BLUE) } else { None };
            if key(ui, Vec2::new(110.0, 40.0), &format!("PiP {}", i + 1), "", lit).clicked() {
                (app.pip.which, app.pip.draft, app.pip.grip, app.pip.pick) = (i, None, None, None);
            }
        }
        ui.separator();
        if now.config.source == 0 {
            return;
        }
        air(app, ui, which, now, if now.on { tr("En el aire", "On air") } else { tr("Poner en el aire", "Put on air") }.into(), 150.0);
        look(app, ui, which, now);
        if app.pip.picking().is_some() {
            ui.colored_label(theme::WARN, tr("Esta es la entrada: pulsa sobre el color que hay que quitar.", "This is the input: click on the color to remove."));
            if ui.button(tr("Cancelar", "Cancel")).clicked() {
                app.pip.pick = None;
            }
        } else {
            let help = match app.pip.tab {
                Tab::Box => tr("Arrastra el recuadro para moverlo, y su esquina para el tamaño.", "Drag the box to move it, and its corner to resize it."),
                Tab::Key => tr("Para una persona delante de una tela verde o azul.", "For a person in front of a green or blue backdrop."),
            };
            ui.add(egui::Label::new(RichText::new(help).color(theme::MUTED)).truncate());
        }
    });
    if app.pip.which != which {
        return;
    }
    if now.config.source == 0 {
        app.pip.draft = None;
        if let Some(source) = choose(ui, &s, which) {
            app.send(Command::SetPip { pip: which + 1, config: Pip { source, ..now.config.clone() } });
            app.send(Command::PipPreview { pip: which + 1, on: true });
        }
        return;
    }
    if let Some((Pick::Auto(since), _)) = app.pip.pick {
        let color = app.pixels.as_ref().map(|p| backdrop(p));
        if let Some(Some(color)) = color {
            (p.key.on, p.key.color, app.pip.pick) = (true, color, None);
        } else if color.is_some() || since.elapsed() > PATIENCE {
            app.pip.pick = None;
            app.warn(tr("No encuentro un fondo verde o azul en esa entrada: prueba con el cuentagotas", "No green or blue background found in that input: try the eyedropper"));
        }
    }
    let mut remove = false;
    ui.horizontal_top(|ui| {
        let aspect = s.format.width as f32 / s.format.height as f32;
        let room = Vec2::new((ui.available_width() - 340.0).max(200.0), ui.available_height());
        let width = room.x.min(room.y * aspect);
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, width / aspect), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::BLACK);
        if let Some(t) = &app.picture {
            painter.image(t.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        if let Some((Pick::Hand, _)) = app.pip.pick {
            ui.set_cursor_icon(if response.hovered() { CursorIcon::Crosshair } else { CursorIcon::Default });
            if response.clicked()
                && let (Some(at), Some(pixels)) = (response.interact_pointer_pos(), &app.pixels)
                && let Some(color) = sample(pixels, (at - rect.min) / rect.size())
            {
                (p.key.on, p.key.color, app.pip.pick) = (true, color, None);
            }
        }
        // What is not being adjusted cannot be moved by mistake.
        let still = app.pip.pick.is_some() || app.pip.tab == Tab::Key;
        let place = |p: &Pip| {
            let [x, y, w, h] = p.rect();
            Rect::from_min_size(rect.min + Vec2::new(x, y) * rect.size(), Vec2::new(w, h) * rect.size())
        };
        let grip_at = |at: Pos2| {
            let r = place(&before);
            if at.distance(r.right_bottom()) < CORNER { Some(Grip::Size) } else { r.contains(at).then_some(Grip::Move) }
        };
        if response.drag_started() && !still {
            app.pip.grip = ui.input(|i| i.pointer.press_origin()).and_then(grip_at);
        }
        if response.dragged() {
            let moved = response.drag_delta() / rect.size();
            match app.pip.grip {
                Some(Grip::Move) => (p.x, p.y) = (p.x + moved.x, p.y + moved.y),
                Some(Grip::Size) => {
                    let by = moved.x / (1.0 - p.crop[0] - p.crop[2]).max(0.1);
                    p.resize(p.size + by, 0.0, 0.0);
                }
                None => {}
            }
        }
        if response.drag_stopped() || !response.is_pointer_button_down_on() {
            app.pip.grip = None;
        }
        match app.pip.grip.or_else(|| response.hover_pos().filter(|_| !still).and_then(grip_at)) {
            Some(Grip::Size) => ui.set_cursor_icon(CursorIcon::ResizeNwSe),
            Some(Grip::Move) => ui.set_cursor_icon(CursorIcon::Move),
            None => {}
        }
        if !still {
            let r = place(&p);
            painter.rect(r, 0.0, Color32::TRANSPARENT, Stroke::new(1.5, theme::ACCENT), StrokeKind::Outside);
            painter.rect_filled(Rect::from_center_size(r.right_bottom(), Vec2::splat(11.0)), 2.0, theme::ACCENT);
        }

        let (tab, pick) = (app.pip.tab, &mut app.pip.pick);
        ui.vertical(|ui| {
            egui::ScrollArea::vertical().id_salt(("pip-mandos", tab == Tab::Key)).show(ui, |ui| match tab {
                Tab::Box => remove = controls(ui, &s, &mut p, aspect, which),
                Tab::Key => cloth(ui, &s, &mut p, pick),
            });
        });
    });
    if remove {
        app.pip.draft = None;
        app.send(Command::RemovePip { pip: which + 1 });
        return;
    }
    p.repair();
    if p != before {
        app.pip.draft = Some((p.clone(), Instant::now()));
        app.send(Command::SetPip { pip: which + 1, config: p });
        // What is adjusted has to be seen.
        if !now.on && !now.preview {
            app.send(Command::PipPreview { pip: which + 1, on: true });
        }
    }
}

/// For an empty one, what it will show.
fn choose(ui: &mut Ui, s: &State, which: usize) -> Option<usize> {
    let mut chosen = None;
    ui.add_space(24.0);
    ui.heading(t!("El PiP {} está vacío. ¿Qué entrada va dentro?", "PiP {} is empty. Which input goes inside?", which + 1));
    ui.colored_label(theme::MUTED, tr("Se verá solo en el previo, hasta que lo pongas en el aire.", "It is only seen in the preview until you put it on air."));
    ui.add_space(8.0);
    egui::Grid::new("pip-elegir").spacing([8.0, 8.0]).show(ui, |ui| {
        for (i, input) in s.inputs.iter().enumerate() {
            let name = if input.config.source == Kind::None { tr("vacía", "empty") } else if input.config.name.is_empty() { "—" } else { &input.config.name };
            if key(ui, Vec2::new(180.0, 64.0), &(i + 1).to_string(), name, None).clicked() {
                chosen = Some(i + 1);
            }
            if i % 4 == 3 {
                ui.end_row();
            }
        }
    });
    chosen
}

fn title(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong().color(theme::MUTED));
}

fn source(ui: &mut Ui, s: &State, p: &mut Pip) {
    title(ui, tr("Entrada", "Input"));
    ComboBox::from_id_salt("pip-entrada").width(220.0).selected_text(source_name(s, p.source)).show_ui(ui, |ui| {
        for n in 1..=INPUTS {
            ui.selectable_value(&mut p.source, n, source_name(s, n));
        }
    });
}

/// Taking the background off.
fn cloth(ui: &mut Ui, s: &State, p: &mut Pip, pick: &mut Option<(Pick, usize)>) {
    source(ui, s, p);
    if pick.is_some_and(|k| k.1 != p.source) {
        *pick = None;
    }
    title(ui, tr("Fondo verde o azul", "Green or blue background"));
    ui.horizontal(|ui| {
        if ui.add(egui::Button::new(tr("Quitar fondo", "Remove background")).fill(theme::BLUE)).on_hover_text(tr("Busca solo el color de la tela y lo quita", "Finds the backdrop's color by itself and removes it")).clicked() {
            *pick = Some((Pick::Auto(Instant::now()), p.source));
        }
        if ui.button(tr("Cuentagotas", "Eyedropper")).on_hover_text(tr("Elegir el color pulsando sobre la imagen", "Choose the color by clicking on the picture")).clicked() {
            *pick = Some((Pick::Hand, p.source));
        }
    });
    if !p.key.on {
        return;
    }
    ui.horizontal(|ui| {
        ui.label("Color");
        ui.color_edit_button_srgb(&mut p.key.color);
        if ui.button(tr("Dejar el fondo", "Keep background")).on_hover_text(tr("Sin croma: se vuelve a ver la tela", "No chroma key: the backdrop is seen again")).clicked() {
            p.key.on = false;
        }
    });
    if p.key.hue().is_none() {
        ui.colored_label(theme::WARN, tr("Ese color es casi gris: no se puede quitar", "That color is almost gray: it cannot be removed"));
    }
    title(ui, tr("Afinar", "Fine-tune"));
    for (v, name, help) in [
        (&mut p.key.reach, tr("Quita", "Remove"), tr("Súbelo si queda fondo; bájalo si se borra parte de la persona.", "Raise it if some background is left; lower it if part of the person disappears.")),
        (&mut p.key.soft, tr("Suave", "Soft"), tr("Lo gradual que es el borde: pelo, transparencias.", "How gradual the edge is: hair, transparencies.")),
        (&mut p.key.spill, tr("Limpia", "Clean"), tr("Quita el reflejo de la tela en la persona.", "Removes the backdrop's reflection on the person.")),
    ] {
        let mut shown = *v * 100.0;
        ui.horizontal(|ui| {
            ui.add_sized([52.0, 20.0], egui::Label::new(name));
            ui.spacing_mut().slider_width = 150.0;
            if ui.add(egui::Slider::new(&mut shown, 0.0..=100.0).fixed_decimals(0).suffix(" %")).changed() {
                *v = shown / 100.0;
            }
        });
        ui.label(RichText::new(help).small().color(theme::MUTED));
    }
    title(ui, tr("Tamaño", "Size"));
    if ui.button(tr("A pantalla completa", "Full screen")).on_hover_text(tr("La persona queda sobre lo que haya en programa", "The person goes over whatever is in program")).clicked() {
        whole(p);
    }
}

fn whole(p: &mut Pip) {
    (p.size, p.crop, p.x, p.y) = (1.0, [0.0; 4], 0.0, 0.0);
}

/// Where it is and what shape it has. True: to be removed.
fn controls(ui: &mut Ui, s: &State, p: &mut Pip, aspect: f32, which: usize) -> bool {
    source(ui, s, p);
    title(ui, tr("Sitio", "Position"));
    egui::Grid::new("pip-sitios").spacing([6.0, 6.0]).show(ui, |ui| {
        for (i, (name, x, y)) in places().into_iter().enumerate() {
            if ui.add_sized([130.0, 28.0], egui::Button::new(name)).clicked() {
                p.place(x, y);
            }
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    let percent = |v: &mut f32, ui: &mut Ui, range: std::ops::RangeInclusive<f32>, prefix: &str| {
        let mut shown = *v * 100.0;
        let changed = ui.add(DragValue::new(&mut shown).range(range).speed(0.2).fixed_decimals(1).prefix(prefix).suffix(" %")).changed();
        if changed {
            *v = shown / 100.0;
        }
        changed
    };
    title(ui, tr("Tamaño", "Size"));
    ui.horizontal(|ui| {
        let mut size = p.size;
        if percent(&mut size, ui, 5.0..=100.0, "") {
            p.resize(size, 0.5, 0.5);
        }
        if ui.button(tr("Mitad", "Half")).on_hover_text(tr("La mitad del ancho: con dos, una al lado de la otra", "Half the width: with two, side by side")).clicked() {
            p.resize(0.5, 0.5, 0.5);
        }
        if ui.button(tr("Completa", "Full")).on_hover_text(tr("Toda la pantalla", "The whole screen")).clicked() {
            whole(p);
        }
    });
    title(ui, tr("Forma", "Shape"));
    ui.horizontal(|ui| {
        for (name, shape) in shapes() {
            if ui.button(name).clicked() {
                let side = shape.map_or(0.0, |a| ((1.0 - a / aspect) / 2.0).max(0.0));
                p.crop = [side, 0.0, side, 0.0];
            }
        }
    });
    ui.add_space(4.0);
    egui::CollapsingHeader::new(tr("Recorte, borde y fundido", "Crop, border and fade")).id_salt("pip-mas").show(ui, |ui| {
        egui::Grid::new("pip-recorte").spacing([6.0, 6.0]).show(ui, |ui| {
            for (i, name) in [(0, tr("Izq. ", "Left ")), (2, tr("Dcha. ", "Right ")), (1, tr("Arriba ", "Top ")), (3, tr("Abajo ", "Bottom "))] {
                percent(&mut p.crop[i], ui, 0.0..=90.0, name);
                if i >= 2 {
                    ui.end_row();
                }
            }
        });
        // Around someone cut out there is none.
        if !p.key.on {
            ui.horizontal(|ui| {
                percent(&mut p.border, ui, 0.0..=PIP_BORDER_MAX * 100.0, tr("Borde ", "Border "));
                ui.color_edit_button_srgb(&mut p.color);
            });
        }
        let mut seconds = p.ms as f32 / 1000.0;
        if ui.add(DragValue::new(&mut seconds).speed(0.02).range(0.0..=10.0).fixed_decimals(1).prefix(tr("Fundido ", "Fade ")).suffix(" s")).on_hover_text(tr("Lo que tarda en entrar y salir", "How long it takes to come in and go out")).changed() {
            p.ms = (seconds * 1000.0).round() as u32;
        }
    });
    ui.add_space(12.0);
    ui.button(RichText::new(t!("Eliminar el PiP {}", "Delete PiP {}", which + 1)).color(theme::ERROR)).on_hover_text(tr("Lo deja vacío. Si está en el aire, se va con su fundido", "Leaves it empty. If it is on air, it goes out with its fade")).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_cloth() {
        let mut p = ColorImage::filled([100, 100], Color32::from_rgb(40, 160, 70));
        for i in 0..4000 {
            p.pixels_mut()[i] = Color32::from_rgb(200, 150, 130);
        }
        assert_eq!(backdrop(&p), Some([40, 160, 70]));
        assert_eq!(sample(&p, Vec2::new(0.5, 0.1)), Some([200, 150, 130]));
        assert_eq!(sample(&p, Vec2::new(1.0, 0.99)), Some([40, 160, 70]));
        assert_eq!(backdrop(&ColorImage::filled([100, 100], Color32::GRAY)), None);
        assert_eq!(backdrop(&ColorImage::filled([100, 100], Color32::from_rgb(20, 60, 180))), Some([20, 60, 180]));
    }
}
