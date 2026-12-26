//! The page for the pictures in picture: they are placed by hand on the preview.

use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ColorImage, ComboBox, CursorIcon, DragValue, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use pixelswitch_proto::{Command, INPUTS, PIP_BORDER_MAX, Pip, PipState, State};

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

#[derive(Default)]
pub struct Editor {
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

const PLACES: [(&str, f32, f32); 6] = [
    ("Arriba izq.", 0.0, 0.0),
    ("Arriba dcha.", 1.0, 0.0),
    ("Centro izq.", 0.0, 0.5),
    ("Centro dcha.", 1.0, 0.5),
    ("Abajo izq.", 0.0, 1.0),
    ("Abajo dcha.", 1.0, 1.0),
];
/// Width over height.
const SHAPES: [(&str, Option<f32>); 3] = [("Entera", None), ("Cuadrada", Some(1.0)), ("Vertical", Some(9.0 / 16.0))];

fn source_name(s: &State, n: usize) -> String {
    let name = s.inputs.get(n - 1).map(|i| i.config.name.as_str()).unwrap_or_default();
    if name.is_empty() { format!("Entrada {n}") } else { format!("{n} · {name}") }
}

/// On air and preview, for one of them.
fn switches(app: &App, ui: &mut Ui, i: usize, p: &PipState, name: String, width: f32) {
    let lit = p.on || p.level > 0.0;
    let air = egui::Button::new(RichText::new(name).color(if lit { Color32::WHITE } else { theme::TEXT })).truncate().fill(if lit { theme::RED } else { theme::KEY });
    if ui.add_sized([width, 32.0], air).on_hover_text(if p.on { "Quitar del aire" } else { "Poner en el aire" }).clicked() {
        app.send(Command::Pip { pip: i + 1, on: !p.on });
    }
    let look = egui::Button::new("Previo").fill(if p.preview { theme::GREEN } else { theme::KEY });
    if ui.add_sized([74.0, 32.0], look).on_hover_text("Verla solo en el previo, para prepararla").clicked() {
        app.send(Command::PipPreview { pip: i + 1, on: !p.preview });
    }
}

/// In the mixer's page. True: to the page where they are adjusted.
pub fn row(app: &App, ui: &mut Ui, s: &State) -> bool {
    let mut adjust = false;
    ui.horizontal(|ui| {
        ui.add_sized([56.0, 32.0], egui::Label::new(RichText::new("PiP").strong().color(theme::MUTED)));
        let width = ((ui.available_width() - 2.0 * 90.0 - 100.0) / 2.0).clamp(80.0, 170.0);
        for (i, p) in s.pips.iter().enumerate() {
            switches(app, ui, i, p, format!("PiP {}: {}", i + 1, source_name(s, p.config.source)), width);
        }
        adjust = ui.button("Ajustar").clicked();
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
        for (i, state) in s.pips.iter().enumerate() {
            let lit = if state.on { Some(theme::RED) } else if i == which { Some(theme::BLUE) } else { None };
            if key(ui, Vec2::new(110.0, 40.0), &format!("PiP {}", i + 1), "", lit).clicked() {
                (app.pip.which, app.pip.draft, app.pip.grip, app.pip.pick) = (i, None, None, None);
            }
        }
        ui.separator();
        switches(app, ui, which, now, if now.on { "En el aire" } else { "Poner en el aire" }.into(), 150.0);
        if app.pip.picking().is_some() {
            ui.colored_label(theme::WARN, "Esta es la entrada: pulsa sobre el color que hay que quitar.");
            if ui.button("Cancelar").clicked() {
                app.pip.pick = None;
            }
        } else {
            ui.add(egui::Label::new(RichText::new("Este es el previo: arrastra el recuadro para moverlo, y su esquina para el tamaño.").color(theme::MUTED)).truncate());
        }
    });
    if app.pip.which != which {
        return;
    }
    if let Some((Pick::Auto(since), _)) = app.pip.pick {
        let color = app.pixels.as_ref().map(|p| backdrop(p));
        if let Some(Some(color)) = color {
            (p.key.on, p.key.color, app.pip.pick) = (true, color, None);
        } else if color.is_some() || since.elapsed() > PATIENCE {
            app.pip.pick = None;
            app.warn("No encuentro un fondo verde o azul en esa entrada: prueba con el cuentagotas");
        }
    }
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
        let picking = app.pip.pick.is_some();
        let place = |p: &Pip| {
            let [x, y, w, h] = p.rect();
            Rect::from_min_size(rect.min + Vec2::new(x, y) * rect.size(), Vec2::new(w, h) * rect.size())
        };
        let grip_at = |at: Pos2| {
            let r = place(&before);
            if at.distance(r.right_bottom()) < CORNER { Some(Grip::Size) } else { r.contains(at).then_some(Grip::Move) }
        };
        if response.drag_started() && !picking {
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
        match app.pip.grip.or_else(|| response.hover_pos().filter(|_| !picking).and_then(grip_at)) {
            Some(Grip::Size) => ui.set_cursor_icon(CursorIcon::ResizeNwSe),
            Some(Grip::Move) => ui.set_cursor_icon(CursorIcon::Move),
            None => {}
        }
        if !picking {
            let r = place(&p);
            painter.rect(r, 0.0, Color32::TRANSPARENT, Stroke::new(1.5, theme::ACCENT), StrokeKind::Outside);
            painter.rect_filled(Rect::from_center_size(r.right_bottom(), Vec2::splat(11.0)), 2.0, theme::ACCENT);
        }

        let pick = &mut app.pip.pick;
        ui.vertical(|ui| {
            egui::ScrollArea::vertical().id_salt("pip-mandos").show(ui, |ui| controls(ui, &s, &mut p, aspect, pick));
        });
    });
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

fn controls(ui: &mut Ui, s: &State, p: &mut Pip, aspect: f32, pick: &mut Option<(Pick, usize)>) {
    let title = |ui: &mut Ui, text: &str| ui.label(RichText::new(text).strong().color(theme::MUTED));
    title(ui, "Imagen");
    ComboBox::from_id_salt("pip-entrada").width(220.0).selected_text(source_name(s, p.source)).show_ui(ui, |ui| {
        for n in 1..=INPUTS {
            ui.selectable_value(&mut p.source, n, source_name(s, n));
        }
    });
    if pick.is_some_and(|k| k.1 != p.source) {
        *pick = None;
    }
    title(ui, "Croma: quitar el fondo verde o azul");
    ui.horizontal(|ui| {
        if ui.add(egui::Button::new("Quitar fondo").fill(theme::BLUE)).on_hover_text("Busca solo el color de la tela y lo quita").clicked() {
            *pick = Some((Pick::Auto(Instant::now()), p.source));
        }
        if ui.button("Cuentagotas").on_hover_text("Elegir el color pulsando sobre la imagen").clicked() {
            *pick = Some((Pick::Hand, p.source));
        }
        if p.key.on {
            ui.color_edit_button_srgb(&mut p.key.color);
        }
        ui.checkbox(&mut p.key.on, "Croma");
    });
    if p.key.on {
        ui.horizontal(|ui| {
            for (v, name, help) in [
                (&mut p.key.reach, "Quita ", "Súbelo si queda fondo; bájalo si se borra parte de la persona"),
                (&mut p.key.soft, "Suave ", "Lo gradual que es el borde: pelo, transparencias"),
                (&mut p.key.spill, "Limpia ", "Quita el reflejo de la tela en la persona"),
            ] {
                let mut shown = *v * 100.0;
                if ui.add(DragValue::new(&mut shown).range(0.0..=100.0).speed(0.3).fixed_decimals(0).prefix(name).suffix(" %")).on_hover_text(help).changed() {
                    *v = shown / 100.0;
                }
            }
        });
        if p.key.hue().is_none() {
            ui.colored_label(theme::WARN, "Ese color es casi gris: no se puede quitar");
        }
    }
    title(ui, "Sitio");
    egui::Grid::new("pip-sitios").spacing([6.0, 6.0]).show(ui, |ui| {
        for (i, (name, x, y)) in PLACES.into_iter().enumerate() {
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
    ui.horizontal(|ui| {
        let mut size = p.size;
        if percent(&mut size, ui, 5.0..=100.0, "Tamaño ") {
            p.resize(size, 0.5, 0.5);
        }
        if ui.button("Completa").on_hover_text("Toda la pantalla: con croma, la persona queda sobre el programa").clicked() {
            (p.size, p.crop, p.x, p.y) = (1.0, [0.0; 4], 0.0, 0.0);
        }
        if ui.button("Mitad").on_hover_text("La mitad del ancho: con dos, una al lado de la otra").clicked() {
            p.resize(0.5, 0.5, 0.5);
        }
    });
    title(ui, "Forma y recorte");
    ui.horizontal(|ui| {
        for (name, shape) in SHAPES {
            if ui.button(name).clicked() {
                let side = shape.map_or(0.0, |a| ((1.0 - a / aspect) / 2.0).max(0.0));
                p.crop = [side, 0.0, side, 0.0];
            }
        }
    });
    egui::Grid::new("pip-recorte").spacing([6.0, 6.0]).show(ui, |ui| {
        for (i, name) in [(0, "Izq. "), (2, "Dcha. "), (1, "Arriba "), (3, "Abajo ")] {
            percent(&mut p.crop[i], ui, 0.0..=90.0, name);
            if i >= 2 {
                ui.end_row();
            }
        }
    });
    title(ui, if p.key.on { "Entrada" } else { "Borde y entrada" });
    ui.horizontal(|ui| {
        if !p.key.on {
            percent(&mut p.border, ui, 0.0..=PIP_BORDER_MAX * 100.0, "Borde ");
            ui.color_edit_button_srgb(&mut p.color);
        }
        let mut seconds = p.ms as f32 / 1000.0;
        if ui.add(DragValue::new(&mut seconds).speed(0.02).range(0.0..=10.0).fixed_decimals(1).prefix("Fundido ").suffix(" s")).on_hover_text("Lo que tarda en entrar y salir").changed() {
            p.ms = (seconds * 1000.0).round() as u32;
        }
    });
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
