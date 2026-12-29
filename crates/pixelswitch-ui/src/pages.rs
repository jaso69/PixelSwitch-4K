//! The PDF tab of the mixer's page: turning the pages of each one.

use eframe::egui::{self, Button, DragValue, RichText, Ui};
use pixelswitch_proto::{Command, Kind, State};

use crate::{App, theme};

/// Page it is at and how many there are, of an input with a PDF already open.
pub fn at(s: &State, input: usize) -> Option<(usize, usize)> {
    let i = s.inputs.get(input.checked_sub(1)?)?;
    let Kind::Pdf { page, .. } = i.config.source else { return None };
    // The file may have fewer now than when that page was chosen.
    (i.pages > 0).then(|| (page.clamp(1, i.pages), i.pages))
}

/// True: to the page where they are prepared.
pub fn row(app: &mut App, ui: &mut Ui, s: &State) -> bool {
    let all: Vec<usize> = (1..=s.inputs.len()).filter(|n| matches!(s.inputs[n - 1].config.source, Kind::Pdf { .. })).collect();
    if all.is_empty() {
        return ui.horizontal(|ui| {
            ui.label(RichText::new("Ninguna entrada es un PDF.").color(theme::MUTED));
            ui.button("Elegir uno…").clicked()
        }).inner;
    }
    let keys = s.document();
    egui::ScrollArea::horizontal().id_salt("documentos").show(ui, |ui| {
        ui.horizontal(|ui| {
            for (i, n) in all.iter().copied().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                let name = &s.inputs[n - 1].config.name;
                let label = if name.is_empty() { n.to_string() } else { format!("{n} · {}", name.chars().take(18).collect::<String>()) };
                let mine = keys == Some(n);
                ui.label(RichText::new(label).strong().color(if mine { theme::TEXT } else { theme::MUTED }))
                    .on_hover_text(if mine { "Las teclas Av Pág y Re Pág y los mandos pasan las páginas de este" } else { "Las teclas y los mandos pasan las de otro: el que está en programa, en un PiP o en previo" });
                let Some((page, pages)) = at(s, n) else {
                    ui.label(RichText::new("sin abrir").color(theme::WARN));
                    continue;
                };
                if ui.add_enabled(page > 1, Button::new("Anterior")).clicked() {
                    app.send(Command::TurnPage { input: Some(n), by: -1 });
                }
                let mut to = page;
                // Sent once decided, and not at every digit: they would all go through the air.
                let field = ui.add(DragValue::new(&mut to).range(1..=pages).speed(0.0).update_while_editing(false)).on_hover_text("Haz clic y escribe la página");
                if field.changed() && to != page {
                    app.send(Command::SetPage { input: Some(n), page: to });
                }
                ui.label(RichText::new(format!("de {pages}")).color(theme::MUTED));
                if ui.add_enabled(page < pages, Button::new("Siguiente").fill(theme::BLUE)).clicked() {
                    app.send(Command::TurnPage { input: Some(n), by: 1 });
                }
            }
        });
    });
    false
}
