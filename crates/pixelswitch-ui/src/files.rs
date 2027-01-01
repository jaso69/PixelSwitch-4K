//! Choosing a picture or a video by looking at them. They are the ones of the engine's
//! computer, which may be another one. One click is enough: there is never time.

use std::collections::HashMap;

use eframe::egui::{self, Align2, Color32, ColorImage, FontId, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Command, FileEntry, FileKind, Folder, INPUTS, Kind, Logo, RecordConfig};

use crate::{App, theme};

/// What the file is for.
#[derive(Clone, Copy, PartialEq)]
pub enum Purpose {
    /// Of an input, from 0.
    Input(usize),
    Logo,
    /// Not a file, but the folder for the recordings.
    Recordings,
}

pub struct Listing {
    pub dir: String,
    pub up: Option<String>,
    pub places: Vec<Folder>,
    pub entries: Vec<FileEntry>,
    pub trouble: Option<String>,
}

pub struct Browser {
    purpose: Purpose,
    listing: Option<Listing>,
    /// None: asked for, or it cannot be made.
    thumbs: HashMap<String, Option<TextureHandle>>,
    filter: String,
    by_name: bool,
    /// One to be made inside.
    folder: String,
}

const CELL: Vec2 = Vec2::new(172.0, 138.0);

impl Browser {
    pub fn take(&mut self, l: Listing) {
        self.thumbs.clear();
        self.filter.clear();
        self.listing = Some(l);
    }

    pub fn thumb(&mut self, ctx: &egui::Context, path: String, picture: ColorImage) {
        let t = ctx.load_texture(&path, picture, TextureOptions::LINEAR);
        self.thumbs.insert(path, Some(t));
    }
}

pub fn open(app: &mut App, purpose: Purpose) {
    let from = match (purpose, &app.state) {
        (Purpose::Recordings, Some(s)) => Some(s.record_dir.clone()),
        _ => app.last_dir.clone(),
    };
    app.send(Command::Browse { dir: from });
    app.browser = Some(Browser { purpose, listing: None, thumbs: HashMap::new(), filter: String::new(), by_name: false, folder: String::new() });
}

/// The name without its ending.
pub fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |n| n.0)
}

/// What an input has to be for that file; None: it cannot be shown.
pub fn source(path: &str) -> Option<Kind> {
    match FileKind::of(path)? {
        FileKind::Image => Some(Kind::Image { path: path.into() }),
        FileKind::Video => Some(Kind::Video { path: path.into() }),
        FileKind::Pdf => Some(Kind::Pdf { path: path.into(), page: 1 }),
        FileKind::Folder => None,
    }
}

fn chosen(app: &mut App, purpose: Purpose, path: &str) {
    let Some(s) = &app.state else { return };
    match purpose {
        Purpose::Input(i) => {
            let Some(source) = source(path) else { return };
            let now = &s.inputs[i].config;
            let typed = app.drafts.name(i).unwrap_or(&now.name).trim().to_string();
            // A name given by hand stays; one that came from a file goes with it.
            let from_file = matches!(&now.source, Kind::Image { path } | Kind::Video { path } | Kind::Pdf { path, .. } if stem(path).chars().take(40).eq(typed.chars()));
            let name = if typed.is_empty() || from_file { stem(path).chars().take(40).collect() } else { typed };
            app.send(Command::SetInput { input: i + 1, name, source });
            app.drafts.forget(i);
        }
        Purpose::Logo => {
            app.send(Command::SetLogo { config: Logo { path: Some(path.into()), ..s.logo.config.clone() } });
            // To see it at once, but only here.
            if !s.logo.on {
                app.send(Command::LogoPreview { on: true });
            }
        }
        Purpose::Recordings => app.send(Command::SetRecording { config: RecordConfig { dir: Some(path.into()), ..s.record_config.clone() } }),
    }
}

fn cell(ui: &mut Ui, e: &FileEntry, thumb: Option<&TextureHandle>) -> bool {
    let (rect, response) = ui.allocate_exact_size(CELL, Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect(rect, 6.0, theme::CARD, Stroke::new(1.0, if response.hovered() { theme::ACCENT } else { theme::LINE }), StrokeKind::Inside);
    let frame = Rect::from_min_size(rect.min + Vec2::splat(6.0), Vec2::new(CELL.x - 12.0, 90.0));
    match thumb {
        Some(t) => {
            let size = t.resolution_vec2();
            let size = size * (frame.width() / size.x).min(frame.height() / size.y);
            painter.image(t.id(), Rect::from_center_size(frame.center(), size), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            // Drawn: the letters that come with the program have no icons.
            let (c, ink) = (frame.center(), theme::MUTED);
            match e.kind {
                FileKind::Folder => {
                    painter.rect_filled(Rect::from_min_size(c - Vec2::new(32.0, 25.0), Vec2::new(28.0, 12.0)), 3.0, theme::ACCENT.gamma_multiply(0.6));
                    painter.rect_filled(Rect::from_center_size(c + Vec2::new(0.0, 3.0), Vec2::new(64.0, 42.0)), 4.0, theme::ACCENT.gamma_multiply(0.75));
                }
                FileKind::Image => {
                    painter.rect_stroke(Rect::from_center_size(c, Vec2::new(46.0, 32.0)), 3.0, Stroke::new(2.0, ink), StrokeKind::Inside);
                    painter.circle_filled(c + Vec2::new(-11.0, -6.0), 4.0, ink);
                }
                FileKind::Pdf => {
                    painter.rect_stroke(Rect::from_center_size(c, Vec2::new(32.0, 44.0)), 3.0, Stroke::new(2.0, ink), StrokeKind::Inside);
                    for y in [-9.0, 0.0, 9.0] {
                        painter.line_segment([c + Vec2::new(-9.0, y), c + Vec2::new(9.0, y)], Stroke::new(2.0, ink));
                    }
                }
                FileKind::Video => {
                    painter.add(egui::Shape::convex_polygon(vec![c + Vec2::new(-10.0, -14.0), c + Vec2::new(16.0, 0.0), c + Vec2::new(-10.0, 14.0)], ink, Stroke::NONE));
                }
            }
        }
    }
    let tag = match e.kind { FileKind::Video => tr("VÍDEO", "VIDEO"), FileKind::Pdf => "PDF", _ => "" };
    if !tag.is_empty() {
        let place = Rect::from_min_size(frame.min + Vec2::splat(3.0), Vec2::new(44.0, 16.0));
        painter.rect_filled(place, 3.0, Color32::from_black_alpha(170));
        painter.text(place.center(), Align2::CENTER_CENTER, tag, FontId::proportional(10.0), Color32::WHITE);
    }
    let mut job = egui::text::LayoutJob::simple(e.name.clone(), FontId::proportional(12.5), theme::TEXT, CELL.x - 12.0);
    job.wrap.max_rows = 2;
    job.wrap.break_anywhere = true;
    let text = painter.layout_job(job);
    painter.galley(Pos2::new(rect.min.x + 6.0, frame.max.y + 5.0), text, theme::TEXT);
    let size = if e.kind == FileKind::Folder { String::new() } else { format!("\n{:.1} MB", e.size as f64 / 1e6) };
    response.on_hover_text(format!("{}{size}", e.name)).clicked()
}

/// Over everything, while something is being chosen.
pub fn window(app: &mut App, ctx: &egui::Context) {
    let Some(mut b) = app.browser.take() else { return };
    let (mut go, mut done, mut close) = (None, None, false);
    let screen = ctx.content_rect().size();
    let modal = egui::Modal::new(egui::Id::unique("ficheros")).show(ctx, |ui| {
        ui.set_width((screen.x - 80.0).min(1240.0));
        ui.set_height(screen.y - 90.0);
        ui.horizontal(|ui| {
            ui.heading(match b.purpose {
                Purpose::Input(i) if i < INPUTS => t!("Imagen, vídeo o PDF para la entrada {}", "Image, video or PDF for input {}", i + 1),
                Purpose::Recordings => tr("Carpeta para las grabaciones", "Folder for the recordings").into(),
                _ => tr("Imagen del logotipo", "Logo image").into(),
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.button(tr("Cancelar", "Cancel")).clicked();
                let order = if b.by_name { tr("Por nombre", "By name") } else { tr("Recientes primero", "Newest first") };
                if ui.button(order).on_hover_text(tr("Cambiar el orden", "Change the order")).clicked() {
                    b.by_name = !b.by_name;
                }
                ui.add(egui::TextEdit::singleline(&mut b.filter).hint_text(tr("Filtrar por nombre", "Filter by name")).desired_width(180.0));
            });
        });
        let Some(l) = &b.listing else {
            ui.centered_and_justified(|ui| ui.label(tr("Mirando la carpeta…", "Reading the folder…")));
            return;
        };
        ui.horizontal(|ui| {
            if ui.add_enabled(l.up.is_some(), egui::Button::new(tr("Subir", "Up"))).clicked() {
                go = l.up.clone();
            }
            if ui.button(tr("Actualizar", "Refresh")).clicked() {
                go = Some(l.dir.clone());
            }
            ui.add(egui::Label::new(RichText::new(&l.dir).color(theme::MUTED)).truncate());
        });
        if b.purpose == Purpose::Recordings {
            ui.horizontal(|ui| {
                let new = b.folder.trim();
                let right = !new.contains('/') && !new.starts_with('.');
                let label = if new.is_empty() { tr("Grabar en esta carpeta", "Record to this folder") } else { tr("Crearla y grabar en ella", "Create it and record there") };
                if ui.add_enabled(right && l.trouble.is_none(), egui::Button::new(RichText::new(label).color(Color32::WHITE)).fill(theme::BLUE)).clicked() {
                    let dir = l.dir.trim_end_matches('/');
                    done = Some(if new.is_empty() { l.dir.clone() } else { format!("{dir}/{new}") });
                }
                ui.add(egui::TextEdit::singleline(&mut b.folder).hint_text(tr("o el nombre de una nueva, dentro de esta", "or the name of a new one, inside this one")).desired_width(300.0).char_limit(80));
                if !right {
                    ui.colored_label(theme::WARN, tr("sin barras, y sin un punto al principio", "no slashes, and no dot at the beginning"));
                }
            });
        }
        ui.separator();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(170.0);
                ScrollArea::vertical().id_salt("sitios").show(ui, |ui| {
                    for p in &l.places {
                        if ui.add_sized([165.0, 32.0], egui::Button::selectable(p.path == l.dir, &p.name).truncate()).on_hover_text(&p.path).clicked() {
                            go = Some(p.path.clone());
                        }
                    }
                });
            });
            ui.separator();
            ui.vertical(|ui| {
                if let Some(t) = &l.trouble {
                    ui.colored_label(theme::ERROR, t);
                    return;
                }
                let filter = b.filter.to_lowercase();
                let useful = |k: FileKind| match b.purpose {
                    Purpose::Input(_) => true,
                    Purpose::Logo => matches!(k, FileKind::Folder | FileKind::Image),
                    Purpose::Recordings => k == FileKind::Folder,
                };
                let fits = |e: &&FileEntry| useful(e.kind) && (filter.is_empty() || e.name.to_lowercase().contains(&filter));
                let mut shown: Vec<&FileEntry> = l.entries.iter().filter(fits).collect();
                if b.by_name {
                    shown.sort_by_key(|e| (e.kind != FileKind::Folder, e.name.to_lowercase()));
                }
                if shown.is_empty() {
                    ui.colored_label(theme::MUTED, if b.purpose == Purpose::Recordings { tr("No tiene más carpetas dentro.", "It has no folders inside.") } else if b.purpose == Purpose::Logo { tr("Aquí no hay imágenes.", "There are no images here.") } else { tr("Aquí no hay imágenes, vídeos ni PDF.", "There are no images, videos or PDFs here.") });
                }
                let gap = ui.spacing().item_spacing.x;
                let columns = (((ui.available_width() - 14.0 + gap) / (CELL.x + gap)) as usize).max(1);
                ScrollArea::vertical().id_salt("ficheros").auto_shrink(false).show_rows(ui, CELL.y, shown.len().div_ceil(columns), |ui, rows| {
                    for row in rows {
                        ui.horizontal(|ui| {
                            for e in shown.iter().skip(row * columns).take(columns) {
                                if e.kind != FileKind::Folder && !b.thumbs.contains_key(&e.path) {
                                    b.thumbs.insert(e.path.clone(), None);
                                    app.send(Command::Thumb { path: e.path.clone() });
                                }
                                if cell(ui, e, b.thumbs.get(&e.path).and_then(Option::as_ref)) {
                                    if e.kind == FileKind::Folder { go = Some(e.path.clone()) } else { done = Some(e.path.clone()) }
                                }
                            }
                        });
                    }
                });
            });
        });
    });
    if let Some(dir) = go {
        app.send(Command::Browse { dir: Some(dir) });
    }
    if let Some(path) = done {
        if b.purpose != Purpose::Recordings {
            app.last_dir = b.listing.as_ref().map(|l| l.dir.clone());
        }
        chosen(app, b.purpose, &path);
    } else if !close && !modal.should_close() {
        app.browser = Some(b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_file_is() {
        assert_eq!(stem("/a/Logo final.v2.png"), "Logo final.v2");
        assert_eq!(source("/a/b.JPG"), Some(Kind::Image { path: "/a/b.JPG".into() }));
        assert_eq!(source("/a/b.mov"), Some(Kind::Video { path: "/a/b.mov".into() }));
        assert_eq!(source("/a/b.PDF"), Some(Kind::Pdf { path: "/a/b.PDF".into(), page: 1 }));
        assert_eq!(source("/a/b.odt"), None);
    }
}
