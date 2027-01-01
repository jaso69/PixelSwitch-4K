//! The page for names and logo: a list ready beforehand, and one click for each.

use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ComboBox, DragValue, Pos2, Rect, RichText, ScrollArea, Sense, TextEdit, Ui, Vec2};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Command, Logo, State, TITLE_CHARS, TITLES, Title, TitleStyle};

use crate::files::{self, Purpose};
use crate::{App, theme};

/// What is being written is shown as written, not as the engine last said.
const FRESH: Duration = Duration::from_millis(800);

#[derive(Default)]
pub struct Editor {
    list: Option<(Vec<Title>, Instant)>,
    style: Option<(TitleStyle, Instant)>,
    logo: Option<(Logo, Instant)>,
    /// A list to be pasted, while that window is open.
    paste: Option<String>,
    /// The one chosen in the mixer's page.
    which: usize,
}

/// A name on each line, and its role after a tab, a semicolon, a bar, a dash or a comma:
/// what comes out of a spreadsheet, an email or a programme.
fn parse(text: &str) -> Vec<Title> {
    let split = |line: &str| {
        let at = ["\t", ";", "|", " - ", " – ", " — ", ","].iter().find_map(|s| line.split_once(s));
        let (name, role) = at.unwrap_or((line, ""));
        Title { name: name.trim().into(), role: role.trim().trim_matches(['\t', ';']).trim().into() }
    };
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(split).collect()
}

/// Width of the preview button: the word is longer in English.
const PREVIEW: f32 = 88.0;

fn button(ui: &mut Ui, text: &str, width: f32, lit: Option<Color32>) -> bool {
    let ink = if lit.is_some() { Color32::WHITE } else { theme::TEXT };
    ui.add_sized([width, 32.0], egui::Button::new(RichText::new(text).color(ink)).truncate().fill(lit.unwrap_or(theme::KEY))).clicked()
}

fn shown(t: &Title) -> String {
    match (t.name.is_empty(), t.role.is_empty()) {
        (true, true) => tr("(vacío)", "(empty)").into(),
        (true, false) => t.role.clone(),
        _ => t.name.clone(),
    }
}

/// In the mixer's page. True: to the page where they are prepared.
pub fn row(app: &mut App, ui: &mut Ui, s: &State) -> bool {
    let mut adjust = false;
    ui.horizontal(|ui| {
        let t = &s.titles;
        let which = &mut app.titles.which;
        *which = (*which).min(t.list.len().saturating_sub(1));
        let now = t.list.get(*which);
        ComboBox::from_id_salt("rotulo").width(170.0).height(400.0).truncate().selected_text(now.map_or(tr("Ninguno preparado", "None ready").into(), shown)).show_ui(ui, |ui| {
            for (i, title) in t.list.iter().enumerate() {
                ui.selectable_value(which, i, format!("{} · {}", i + 1, shown(title)));
            }
        });
        let n = *which + 1;
        // With another one on air, it changes to this.
        let on = t.air.is_some() && t.air.as_ref() == now;
        let lit = t.air.is_some() || t.level > 0.0;
        if button(ui, if on { tr("Quitar", "Remove") } else if lit { tr("Cambiar", "Change") } else { tr("Al aire", "On air") }, 82.0, lit.then_some(theme::RED)) && now.is_some() {
            app.send(Command::Title { title: (!on).then_some(n) });
        }
        let look = t.preview.is_some();
        if button(ui, tr("Previo", "Preview"), PREVIEW, look.then_some(theme::GREEN)) && (now.is_some() || look) {
            app.send(Command::TitlePreview { title: (!look).then_some(n) });
        }
        if button(ui, "Logo", 62.0, (s.logo.on || s.logo.level > 0.0).then_some(theme::RED)) {
            app.send(Command::Logo { on: !s.logo.on });
        }
        adjust = ui.button(tr("Preparar", "Prepare")).clicked();
    });
    adjust
}

pub fn page(app: &mut App, ui: &mut Ui) {
    let Some(s) = app.state.clone() else { return };
    paste(app, ui.ctx(), &s);
    ui.horizontal_top(|ui| {
        let side = 400.0;
        let width = (ui.available_width() - side - 20.0).max(300.0);
        ui.allocate_ui_with_layout(Vec2::new(width, ui.available_height()), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(width);
            list(app, ui, &s);
        });
        ui.vertical(|ui| {
            ui.set_width(side);
            let aspect = s.format.width as f32 / s.format.height as f32;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(side, side / aspect), Sense::hover());
            ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
            if let Some(t) = &app.picture {
                ui.painter().image(t.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            ui.label(RichText::new(tr("Previo", "Preview")).small().color(theme::MUTED));
            ScrollArea::vertical().id_salt("aspecto").show(ui, |ui| {
                style(app, ui, &s);
                ui.add_space(6.0);
                logo(app, ui, &s);
            });
        });
    });
}

fn list(app: &mut App, ui: &mut Ui, s: &State) {
    let t = &s.titles;
    app.titles.list.take_if(|d| d.1.elapsed() > FRESH);
    let before = app.titles.list.as_ref().map_or_else(|| t.list.clone(), |d| d.0.clone());
    let mut list = before.clone();
    ui.horizontal(|ui| {
        ui.heading(tr("Rótulos", "Titles"));
        if ui.add_enabled(list.len() < TITLES, egui::Button::new(tr("Añadir", "Add"))).clicked() {
            list.push(Title::default());
        }
        if ui.button(tr("Pegar una lista…", "Paste a list…")).on_hover_text(tr("De una hoja de cálculo, un correo o el programa del acto", "From a spreadsheet, an email or the event program")).clicked() {
            app.titles.paste = Some(String::new());
        }
        if (t.air.is_some() || t.level > 0.0) && ui.add(egui::Button::new(RichText::new(tr("Quitar del aire", "Take off air")).color(Color32::WHITE)).fill(theme::RED)).clicked() {
            app.send(Command::Title { title: None });
        }
    });
    if list.is_empty() {
        ui.colored_label(theme::MUTED, tr("Prepara aquí los nombres y cargos: luego, un clic para cada uno.", "Prepare the names and positions here: then, one click for each."));
    }
    let (mut remove, mut up) = (None, None);
    ScrollArea::vertical().id_salt("rotulos").auto_shrink(false).show(ui, |ui| {
        for (i, title) in list.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add_sized([24.0, 30.0], egui::Label::new(RichText::new((i + 1).to_string()).color(theme::MUTED)));
                let room = ((ui.available_width() - 84.0 - PREVIEW - 62.0 - 36.0 - 60.0) / 2.0).max(80.0);
                ui.add(TextEdit::singleline(&mut title.name).hint_text(tr("Nombre", "Name")).desired_width(room).char_limit(TITLE_CHARS));
                ui.add(TextEdit::singleline(&mut title.role).hint_text(tr("Cargo", "Position")).desired_width(room).char_limit(TITLE_CHARS));
                let on = t.air.as_ref() == Some(&*title);
                if button(ui, if on { tr("Quitar", "Remove") } else { tr("Al aire", "On air") }, 82.0, on.then_some(theme::RED)) {
                    app.send(Command::Title { title: (!on).then_some(i + 1) });
                }
                let look = t.preview.as_ref() == Some(&*title);
                if button(ui, tr("Previo", "Preview"), PREVIEW, look.then_some(theme::GREEN)) {
                    app.send(Command::TitlePreview { title: (!look).then_some(i + 1) });
                }
                if ui.add_enabled(i > 0, egui::Button::new(tr("Subir", "Up"))).on_hover_text(tr("Un puesto más arriba", "One place up")).clicked() {
                    up = Some(i);
                }
                if ui.button("×").on_hover_text(tr("Quitar de la lista", "Remove from the list")).clicked() {
                    remove = Some(i);
                }
            });
        }
    });
    if let Some(i) = up {
        list.swap(i, i - 1);
    }
    if let Some(i) = remove {
        list.remove(i);
    }
    if list != before {
        app.titles.list = Some((list.clone(), Instant::now()));
        app.send(Command::SetTitles { list });
    }
}

fn paste(app: &mut App, ctx: &egui::Context, s: &State) {
    let Some(mut text) = app.titles.paste.take() else { return };
    let mut keep = true;
    let modal = egui::Modal::new(egui::Id::unique("pegar")).show(ctx, |ui| {
        ui.set_width(560.0);
        ui.heading(tr("Pegar una lista de rótulos", "Paste a list of titles"));
        ui.label(tr("Uno por línea: el nombre y, después de un tabulador, punto y coma, guion o coma, el cargo.", "One per line: the name and, after a tab, semicolon, dash or comma, the position."));
        ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            let r = ui.add(TextEdit::multiline(&mut text).hint_text(tr("Ana Núñez; Directora general\nLuis Pérez; Jefe de proyecto", "Jane Smith; Managing Director\nJohn Brown; Project Manager")).desired_width(f32::INFINITY).desired_rows(10));
            if text.is_empty() {
                r.request_focus();
            }
        });
        let new = parse(&text);
        ui.horizontal(|ui| {
            let mut put = |ui: &mut Ui, label: String, mut list: Vec<Title>| {
                if ui.add_enabled(!new.is_empty(), egui::Button::new(label)).clicked() {
                    list.extend(new.iter().cloned());
                    list.truncate(TITLES);
                    app.send(Command::SetTitles { list });
                    app.titles.list = None;
                    keep = false;
                }
            };
            put(ui, t!("Añadir {}", "Add {}", new.len()), s.titles.list.clone());
            if !s.titles.list.is_empty() {
                put(ui, t!("Sustituir los {} que hay", "Replace the existing {}", s.titles.list.len()), Vec::new());
            }
            if ui.button(tr("Cancelar", "Cancel")).clicked() {
                keep = false;
            }
        });
    });
    if keep && !modal.should_close() {
        app.titles.paste = Some(text);
    }
}

fn percent(ui: &mut Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, prefix: &str) {
    let mut shown = *v * 100.0;
    if ui.add(DragValue::new(&mut shown).range(range).speed(0.5).fixed_decimals(0).prefix(prefix).suffix(" %")).changed() {
        *v = shown / 100.0;
    }
}

fn fade(ui: &mut Ui, ms: &mut u32) {
    let mut seconds = *ms as f32 / 1000.0;
    if ui.add(DragValue::new(&mut seconds).speed(0.02).range(0.0..=10.0).fixed_decimals(1).prefix(tr("Fundido ", "Fade ")).suffix(" s")).changed() {
        *ms = (seconds * 1000.0).round() as u32;
    }
}

fn style(app: &mut App, ui: &mut Ui, s: &State) {
    app.titles.style.take_if(|d| d.1.elapsed() > FRESH);
    let before = app.titles.style.as_ref().map_or_else(|| s.titles.style.clone(), |d| d.0.clone());
    let mut t = before.clone();
    ui.label(RichText::new(tr("Aspecto de los rótulos", "Look of the titles")).strong().color(theme::MUTED));
    ui.horizontal(|ui| {
        for (name, across) in [(tr("Izquierda", "Left"), 0.0), (tr("Centro", "Center"), 0.5), (tr("Derecha", "Right"), 1.0)] {
            ui.selectable_value(&mut t.across, across, name);
        }
        let mut top = t.top;
        ui.checkbox(&mut top, tr("Arriba", "Top"));
        t.top = top;
    });
    ui.horizontal(|ui| {
        for (name, color) in [(tr("Fondo", "Background"), &mut t.bar), (tr("Texto", "Text"), &mut t.ink), (tr("Franja", "Stripe"), &mut t.accent)] {
            ui.label(name);
            ui.color_edit_button_srgb(color);
        }
    });
    ui.horizontal(|ui| {
        percent(ui, &mut t.size, 40.0..=300.0, tr("Tamaño ", "Size "));
        percent(ui, &mut t.opacity, 0.0..=100.0, tr("Fondo ", "Background "));
        fade(ui, &mut t.ms);
    });
    if t != before {
        app.titles.style = Some((t.clone(), Instant::now()));
        app.send(Command::SetTitleStyle { style: t });
        // What is changed has to be seen.
        if s.titles.air.is_none() && s.titles.preview.is_none() && !s.titles.list.is_empty() {
            app.send(Command::TitlePreview { title: Some(1) });
        }
    }
}

fn logo(app: &mut App, ui: &mut Ui, s: &State) {
    app.titles.logo.take_if(|d| d.1.elapsed() > FRESH);
    // The file comes from the browser: always the engine's.
    let before = app.titles.logo.as_ref().map_or_else(|| s.logo.config.clone(), |d| Logo { path: s.logo.config.path.clone(), ..d.0.clone() });
    let mut l = before.clone();
    ui.label(RichText::new(tr("Logotipo", "Logo")).strong().color(theme::MUTED));
    ui.horizontal(|ui| {
        if ui.button(tr("Elegir…", "Choose…")).clicked() {
            files::open(app, Purpose::Logo);
        }
        match &l.path {
            Some(p) => {
                if button(ui, if s.logo.on { tr("Quitar", "Remove") } else { tr("Al aire", "On air") }, 82.0, (s.logo.on || s.logo.level > 0.0).then_some(theme::RED)) {
                    app.send(Command::Logo { on: !s.logo.on });
                }
                if button(ui, tr("Previo", "Preview"), PREVIEW, s.logo.preview.then_some(theme::GREEN)) {
                    app.send(Command::LogoPreview { on: !s.logo.preview });
                }
                ui.add(egui::Label::new(files::stem(p)).truncate()).on_hover_text(p);
            }
            None => {
                ui.colored_label(theme::MUTED, tr("Mejor un PNG sin fondo", "Best a PNG with no background"));
            }
        }
    });
    if let Some(t) = &s.logo.trouble {
        ui.colored_label(theme::ERROR, t);
    }
    if l.path.is_none() {
        return;
    }
    egui::Grid::new("logo-sitios").spacing([6.0, 6.0]).show(ui, |ui| {
        for (i, (name, x, y)) in [(tr("Arriba izq.", "Top left"), 0.0, 0.0), (tr("Arriba dcha.", "Top right"), 1.0, 0.0), (tr("Abajo izq.", "Bottom left"), 0.0, 1.0), (tr("Abajo dcha.", "Bottom right"), 1.0, 1.0)].into_iter().enumerate() {
            if ui.add_sized([130.0, 28.0], egui::Button::selectable((l.across, l.down) == (x, y), name)).clicked() {
                (l.across, l.down) = (x, y);
            }
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    ui.horizontal(|ui| {
        percent(ui, &mut l.size, 2.0..=100.0, tr("Tamaño ", "Size "));
        percent(ui, &mut l.opacity, 0.0..=100.0, tr("Se ve ", "Opacity "));
        fade(ui, &mut l.ms);
    });
    if l != before {
        app.titles.logo = Some((l.clone(), Instant::now()));
        app.send(Command::SetLogo { config: l });
        if !s.logo.on && !s.logo.preview {
            app.send(Command::LogoPreview { on: true });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_lists() {
        let t = |n: &str, r: &str| Title { name: n.into(), role: r.into() };
        assert_eq!(
            parse("Ana Núñez\tDirectora, zona norte\r\n\n Luis Pérez ; Jefe\nEva - Moderadora\nJuan-Carlos Ruiz, Alcalde\nPúblico\n"),
            [t("Ana Núñez", "Directora, zona norte"), t("Luis Pérez", "Jefe"), t("Eva", "Moderadora"), t("Juan-Carlos Ruiz", "Alcalde"), t("Público", "")]
        );
    }
}
