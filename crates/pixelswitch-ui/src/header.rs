//! The band at the top: the pages, what is recording and broadcasting, and how it all goes.

use eframe::egui::{self, Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, Role};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Signal, State};

use crate::{App, Drawer, PAGES, Page, sound, take, theme};

const HEIGHT: f32 = 56.0;
/// Of what is in the band, but for the tabs.
const INNER: f32 = 40.0;
const TOP: Color32 = Color32::from_rgb(27, 39, 57);

/// Something of that page needs to be known from any other: its colour, and why.
fn light(page: Page, s: &State) -> Option<(Color32, &'static str)> {
    let drawer = match page {
        Page::Pip => Drawer::Pip,
        Page::Titles => Drawer::Titles,
        Page::Inputs => return s.inputs.iter().any(|i| i.signal == Signal::Lost).then_some((theme::WARN, tr("Hay entradas sin señal", "Some inputs have no signal"))),
        _ => return None,
    };
    drawer.light(s).map(|c| (c, if c == theme::RED { tr("Hay algo en el aire", "Something is on air") } else { tr("Hay algo en el previo", "Something is in the preview") }))
}

fn shade(painter: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = Mesh::default();
    for (at, color) in [(rect.left_top(), top), (rect.right_top(), top), (rect.right_bottom(), bottom), (rect.left_bottom(), bottom)] {
        mesh.colored_vertex(at, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
}

/// The program's icon, as in `empaquetado/pixelswitch.svg`.
fn logo(painter: &Painter, rect: Rect) {
    let scale = rect.width() / 240.0;
    let part = |x: f32, y: f32, w: f32, h: f32, round: f32, color: Color32| {
        let at = rect.min + Vec2::new(x - 8.0, y - 8.0) * scale;
        painter.rect_filled(Rect::from_min_size(at, Vec2::new(w, h) * scale), round * scale, color);
    };
    painter.rect(rect, 48.0 * scale, theme::BG, Stroke::new(1.0, theme::LINE), StrokeKind::Inside);
    let key = Color32::from_rgb(47, 67, 96);
    part(38.0, 46.0, 84.0, 54.0, 9.0, theme::GREEN);
    part(134.0, 46.0, 84.0, 54.0, 9.0, theme::RED);
    for (x, y, color) in [(38.0, 122.0, key), (86.0, 122.0, theme::RED), (38.0, 172.0, theme::GREEN), (86.0, 172.0, key)] {
        part(x, y, 36.0, 36.0, 8.0, color);
    }
    part(170.0, 122.0, 12.0, 86.0, 6.0, key);
    part(146.0, 140.0, 60.0, 26.0, 8.0, theme::TEXT);
}

/// Drawn on a square of 20 by 20.
fn icon(painter: &Painter, page: Page, center: Pos2, ink: Color32) {
    let at = |x: f32, y: f32| center + Vec2::new(x - 10.0, y - 10.0);
    let stroke = Stroke::new(1.6, ink);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(points.iter().map(|p| at(p.0, p.1)).collect(), stroke));
    };
    let shape = |points: &[(f32, f32)]| {
        painter.add(Shape::closed_line(points.iter().map(|p| at(p.0, p.1)).collect(), stroke));
    };
    let frame = |x: f32, y: f32, x2: f32, y2: f32| {
        painter.rect_stroke(Rect::from_min_max(at(x, y), at(x2, y2)), 2.0, stroke, StrokeKind::Middle);
    };
    let block = |x: f32, y: f32, x2: f32, y2: f32| {
        painter.rect_filled(Rect::from_min_max(at(x, y), at(x2, y2)), 1.0, ink);
    };
    match page {
        Page::Mixer => {
            frame(2.0, 3.0, 18.0, 11.0);
            for x in [1.2, 7.6, 14.0] {
                block(x, 14.0, x + 4.8, 17.8);
            }
        }
        Page::Pip => {
            frame(2.0, 4.0, 18.0, 16.0);
            block(10.0, 9.5, 15.8, 13.8);
        }
        Page::Titles => {
            line(&[(4.0, 6.5), (4.0, 3.5), (16.0, 3.5), (16.0, 6.5)]);
            line(&[(10.0, 3.5), (10.0, 16.5)]);
            line(&[(7.5, 16.5), (12.5, 16.5)]);
        }
        Page::Memories => shape(&[(5.0, 3.0), (15.0, 3.0), (15.0, 17.0), (10.0, 13.0), (5.0, 17.0)]),
        Page::Inputs => {
            line(&[(11.0, 3.0), (17.5, 3.0), (17.5, 17.0), (11.0, 17.0)]);
            line(&[(2.0, 10.0), (12.0, 10.0)]);
            line(&[(8.5, 6.5), (12.0, 10.0), (8.5, 13.5)]);
        }
        Page::Sound => {
            shape(&[(2.0, 7.5), (5.5, 7.5), (9.5, 4.0), (9.5, 16.0), (5.5, 12.5), (2.0, 12.5)]);
            line(&[(12.5, 7.2), (13.6, 8.5), (14.0, 10.0), (13.6, 11.5), (12.5, 12.8)]);
            line(&[(15.2, 4.6), (17.2, 7.0), (18.0, 10.0), (17.2, 13.0), (15.2, 15.4)]);
        }
        Page::Outputs => {
            frame(2.0, 3.0, 18.0, 13.0);
            line(&[(10.0, 13.0), (10.0, 17.0)]);
            line(&[(6.0, 17.0), (14.0, 17.0)]);
        }
        Page::Surface => {
            for (x, y) in [(4.0, 12.5), (10.0, 6.5), (16.0, 10.5)] {
                line(&[(x, 2.5), (x, 17.5)]);
                painter.circle_filled(at(x, y), 2.9, ink);
            }
        }
        Page::Take => {
            painter.circle_stroke(center, 7.5, stroke);
            painter.circle_filled(center, 3.6, ink);
        }
        Page::Help => {
            painter.circle_stroke(center, 7.8, stroke);
            painter.text(center, Align2::CENTER_CENTER, "?", FontId::proportional(13.0), ink);
        }
    }
}

fn tab(ui: &mut Ui, name: &str, page: Page, open: bool, light: Option<(Color32, &str)>, tight: bool) -> Response {
    let text = ui.painter().layout_no_wrap(name.into(), FontId::proportional(13.0), Color32::PLACEHOLDER);
    let (margin, least) = if tight { (9.0, 46.0) } else { (16.0, 54.0) };
    let (rect, response) = ui.allocate_exact_size(Vec2::new((text.size().x + margin).max(least), HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, open, name));
    let painter = ui.painter_at(rect);
    if open {
        shade(&painter, rect, theme::ACCENT.gamma_multiply(0.04), theme::ACCENT.gamma_multiply(0.28));
        painter.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 3.0), rect.max), 0.0, theme::ACCENT);
    } else if response.hovered() {
        painter.rect_filled(rect.shrink2(Vec2::new(1.0, 5.0)), 6.0, theme::KEY);
    }
    if response.has_focus() {
        painter.rect_stroke(rect.shrink2(Vec2::new(1.0, 5.0)), 6.0, Stroke::new(1.0, theme::ACCENT), StrokeKind::Inside);
    }
    let bright = open || response.hovered();
    let middle = Pos2::new(rect.center().x, rect.top() + 20.0);
    icon(&painter, page, middle, if open { theme::ACCENT } else if bright { theme::TEXT } else { theme::MUTED });
    painter.galley(Pos2::new(rect.center().x - text.size().x / 2.0, rect.top() + 33.0), text, if open { Color32::WHITE } else { theme::TEXT });
    if let Some((color, _)) = light {
        painter.circle(middle + Vec2::new(13.0, -8.0), 4.5, color.gamma_multiply(1.3), Stroke::new(1.5, theme::CARD));
    }
    match light {
        Some((_, why)) => response.on_hover_text(why),
        None => response,
    }
}

/// The sound and the frames, as in the display of a machine.
fn display(ui: &mut Ui, s: &State, meters: &sound::Meters, meter: f32) {
    const NUMBERS: f32 = 74.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(meter + NUMBERS + 30.0, INNER), Sense::hover());
    ui.painter().rect(rect, 7.0, theme::BG, Stroke::new(1.0, theme::LINE), StrokeKind::Inside);
    let sound = Rect::from_min_size(rect.min + Vec2::new(10.0, 0.0), Vec2::new(meter, INNER));
    // Always, and above all while recording: it is how it is known that there is sound.
    sound::small_meter(ui, sound, meters, s.audio.mute);
    let split = sound.right() + 10.0;
    ui.painter().vline(split, rect.y_range().shrink(8.0), Stroke::new(1.0, theme::LINE));

    let numbers = Rect::from_min_max(Pos2::new(split, rect.top()), rect.max);
    let slow = s.stats.lost_now > 0 || (s.stats.fps < s.format.rate() * 0.98 && s.stats.fps > 0.0);
    let lost = t!("{} perdidos", "{} lost", s.stats.lost_now);
    let below = if s.stats.lost_now > 0 { lost.clone() } else { format!("{}×{}", s.format.width, s.format.height) };
    let x = numbers.center().x;
    let painter = ui.painter_at(numbers);
    painter.text(Pos2::new(x, rect.top() + 14.0), Align2::CENTER_CENTER, format!("{:.1} fps", s.stats.fps), FontId::proportional(15.0), if slow { theme::WARN } else { theme::TEXT });
    painter.text(Pos2::new(x, rect.top() + 29.0), Align2::CENTER_CENTER, below, FontId::proportional(11.0), if slow { theme::WARN } else { theme::MUTED });
    ui.interact(numbers, ui.scope_id().with("fotogramas"), Sense::hover()).on_hover_text(t!(
        "{}\n{lost} en el último minuto, {} desde que se abrió la mesa\n{}\n{} ms por fotograma, {} el peor",
        "{}\n{lost} in the last minute, {} since the mixer was opened\n{}\n{} ms per frame, {} at worst",
        s.format, s.stats.lost, s.stats.gpu, s.stats.frame_ms, s.stats.worst_ms
    ));
}

impl App {
    pub fn header(&mut self, ui: &mut Ui) {
        // From edge to edge of the window, over the margin of the page.
        let window = ui.ctx().content_rect();
        let page = ui.max_rect();
        let band = Rect::from_min_size(window.min, Vec2::new(window.width(), HEIGHT));
        shade(ui.painter(), band, TOP, theme::CARD);
        ui.painter().hline(band.x_range(), band.bottom(), Stroke::new(1.0, theme::LINE));
        ui.allocate_space(Vec2::new(page.width(), band.bottom() - page.top() + 2.0));

        let inside = Rect::from_x_y_ranges(page.x_range(), band.y_range());
        let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(inside).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let ui = &mut bar;
        ui.spacing_mut().item_spacing.x = 0.0;
        let (mark, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
        logo(ui.painter(), mark);
        if inside.width() > 1480.0 {
            ui.add_space(10.0);
            ui.label(RichText::new("PixelSwitch").size(18.0).color(Color32::WHITE));
            ui.add_space(5.0);
            ui.label(RichText::new("4K").size(18.0).color(theme::ACCENT));
        }
        ui.add_space(10.0);
        // In the narrowest windows, for the lights to fit.
        let tight = inside.width() < 1240.0;
        for page in PAGES {
            // Mixing, what goes over the picture, what is connected, and the rest.
            if matches!(page, Page::Pip | Page::Inputs | Page::Take) {
                let (gap, _) = ui.allocate_exact_size(Vec2::new(9.0, HEIGHT), Sense::hover());
                ui.painter().vline(gap.center().x, gap.y_range().shrink(15.0), Stroke::new(1.0, theme::LINE));
            }
            let light = self.state.as_ref().and_then(|s| light(page, s));
            if tab(ui, page.name(), page, self.page == page, light, tight).clicked() {
                self.go(page);
            }
        }
        // Short, there is no room to spare: whole, with the mouse over it.
        ui.add_space(if tight { 2.0 } else { 6.0 });
        let other = egui::Button::new(RichText::new(tr("EN", "ES")).size(13.0).color(theme::MUTED)).frame(false);
        if ui.add(other).on_hover_text(tr("English", "Español")).clicked() {
            let english = !pixelswitch_proto::idioma::english();
            crate::language::choose(english);
            if self.here() {
                self.send(pixelswitch_proto::Command::Language { english });
            }
        }
        ui.add_space(8.0);
        // First what has to be always seen, and the message in what is left.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if let Some(s) = &self.state {
                let busy = [s.record.on, s.stream.on].into_iter().filter(|on| *on).count() as f32 * (take::LIGHT + 8.0);
                display(ui, s, &self.meters, if ui.available_width() - busy > 220.0 { 110.0 } else { 60.0 });
                if take::lights(ui, s, INNER) {
                    self.page = Page::Take;
                }
            }
            let Some((m, _)) = &self.message else { return };
            let text = || RichText::new(m).size(13.0).color(theme::WARN);
            if ui.available_width() > 150.0 {
                ui.add(egui::Label::new(text()).truncate()).on_hover_text(m);
            } else {
                // No room: hanging from the band.
                egui::Area::new(egui::Id::unique("aviso")).order(egui::Order::Foreground).anchor(Align2::RIGHT_TOP, [-12.0, HEIGHT + 6.0]).show(ui.ctx(), |ui| {
                    egui::Frame::new().fill(theme::CARD).stroke(Stroke::new(1.0, theme::WARN)).corner_radius(6).inner_margin(10).show(ui, |ui| {
                        ui.set_max_width(420.0);
                        ui.label(text());
                    });
                });
            }
        });
    }
}
