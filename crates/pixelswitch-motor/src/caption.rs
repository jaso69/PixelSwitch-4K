//! Names and logo over the program. They are drawn once, in a thread of its own and at
//! the size they will have, and from then on they are one more picture for the GPU.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{Title, TitleStyle};
use tracing::warn;

/// A picture for each use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    /// The name on air.
    Air,
    /// The one of the preview, when it is not the same.
    Ahead,
    Logo,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Want {
    /// With the width and height of the mixer.
    Title(Title, TitleStyle, (u32, u32)),
    /// File, and the height it will have.
    Logo(String, u32),
}

/// Straight RGBA.
pub struct Drawing {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub type Done = (Slot, Want, Result<Drawing, String>);

pub struct Drawer {
    asks: Sender<(Slot, Want)>,
    pub done: Receiver<Done>,
}

impl Drawer {
    pub fn start() -> Drawer {
        let (asks, rx) = channel::<(Slot, Want)>();
        let (tx, done) = channel();
        std::thread::spawn(move || {
            let mut pen: Option<Pen> = None;
            let mut logo: Option<(String, image::RgbaImage)> = None;
            while let Ok(first) = rx.recv() {
                // While something is dragged only the last one matters.
                let mut last = HashMap::from([first]);
                last.extend(rx.try_iter());
                for (slot, want) in last {
                    let drawn = match &want {
                        Want::Title(t, style, size) => Ok(pen.get_or_insert_with(Pen::new).title(t, style, *size)),
                        Want::Logo(path, height) => load(path, &mut logo).map(|p| fit(p, *height)),
                    };
                    if let Err(e) = &drawn {
                        warn!("logotipo: {e}");
                    }
                    if tx.send((slot, want, drawn)).is_err() {
                        return;
                    }
                }
            }
        });
        Drawer { asks, done }
    }

    pub fn ask(&self, slot: Slot, want: Want) {
        let _ = self.asks.send((slot, want));
    }
}

fn load<'a>(path: &str, last: &'a mut Option<(String, image::RgbaImage)>) -> Result<&'a image::RgbaImage, String> {
    if last.as_ref().is_none_or(|l| l.0 != path) {
        let read = || -> anyhow::Result<image::RgbaImage> { Ok(image::ImageReader::open(path)?.with_guessed_format()?.decode()?.into_rgba8()) };
        *last = Some((path.into(), read().map_err(|e| t!("no se puede abrir: {e}", "cannot be opened: {e}"))?));
    }
    last.as_ref().map(|l| &l.1).ok_or_else(|| tr("sin imagen", "no image").into())
}

/// With the colour weighed by how much is seen: otherwise what is hidden in the
/// transparent parts comes out as a halo.
fn fit(p: &image::RgbaImage, height: u32) -> Drawing {
    let mut p = p.clone();
    for c in p.pixels_mut() {
        let a = c.0[3] as u16;
        for i in 0..3 {
            c.0[i] = ((c.0[i] as u16 * a + 127) / 255) as u8;
        }
    }
    let width = ((p.width() as u64 * height as u64 / p.height().max(1) as u64) as u32).clamp(1, 4096);
    let mut small = image::imageops::resize(&p, width, height.max(1), image::imageops::FilterType::CatmullRom);
    for c in small.pixels_mut() {
        let a = (c.0[3] as u16).max(1);
        for i in 0..3 {
            c.0[i] = (c.0[i] as u16 * 255 / a).min(255) as u8;
        }
    }
    Drawing { width: small.width(), height: small.height(), data: small.into_raw() }
}

struct Pen {
    fonts: FontSystem,
    cache: SwashCache,
    family: String,
}

impl Pen {
    fn new() -> Pen {
        let mut fonts = FontSystem::new();
        // In case there is no other.
        fonts.db_mut().load_font_data(epaint_default_fonts::UBUNTU_LIGHT.to_vec());
        let there = |name: &&&str| fonts.db().faces().any(|f| f.families.iter().any(|(n, _)| n == **name));
        let family = ["Ubuntu Sans", "Ubuntu", "Adwaita Sans", "Noto Sans", "Open Sans", "Cantarell", "DejaVu Sans"].iter().find(there).unwrap_or(&"Ubuntu").to_string();
        Pen { fonts, cache: SwashCache::new(), family }
    }

    /// The line and its width.
    fn line(&mut self, text: &str, size: f32, weight: Weight) -> (Buffer, f32) {
        let mut b = Buffer::new(&mut self.fonts, Metrics::new(size, size * 1.25));
        b.set_wrap(Wrap::None);
        b.set_size(None, None);
        b.set_text(text, &Attrs::new().family(Family::Name(&self.family)).weight(weight), Shaping::Advanced, None);
        b.shape_until_scroll(&mut self.fonts, false);
        let width = b.layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
        (b, width)
    }

    fn title(&mut self, t: &Title, style: &TitleStyle, (w, h): (u32, u32)) -> Drawing {
        let mut size = h as f32 * 0.05 * style.size;
        let parts = |size: f32| {
            let mut all = Vec::new();
            if !t.name.trim().is_empty() {
                all.push((t.name.trim(), size, Weight::BOLD));
            }
            if !t.role.trim().is_empty() {
                all.push((t.role.trim(), size * 0.64, Weight::NORMAL));
            }
            all
        };
        // Strip, space on each side, and the text.
        let around = |size: f32| size * (0.2 + 0.55 + 0.7);
        let most = w as f32 * 0.9;
        let mut lines: Vec<_> = parts(size).into_iter().map(|(text, s, weight)| self.line(text, s, weight)).collect();
        let widest = lines.iter().map(|l| l.1).fold(0.0, f32::max);
        // A long one is made smaller, not cut.
        if widest + around(size) > most {
            size *= most / (widest + around(size));
            lines = parts(size).into_iter().map(|(text, s, weight)| self.line(text, s, weight)).collect();
        }
        let widest = lines.iter().map(|l| l.1).fold(0.0, f32::max);
        let tall: f32 = lines.iter().map(|l| l.0.metrics().line_height).sum();
        let (width, height) = (((widest + around(size)).ceil() as u32).clamp(1, w), ((tall + size * 0.6).ceil() as u32).clamp(1, h));
        let strip = (size * 0.2).round() as u32;
        let [br, bg, bb] = style.bar;
        let back = [br, bg, bb, (style.opacity.clamp(0.0, 1.0) * 255.0).round() as u8];
        let [ar, ag, ab] = style.accent;
        let mut data: Vec<u8> = (0..height).flat_map(|_| (0..width).flat_map(|x| if x < strip { [ar, ag, ab, 255] } else { back })).collect();
        let [ir, ig, ib] = style.ink;
        let (left, mut top) = ((size * 0.75).round() as i32, (size * 0.3).round() as i32);
        for (mut line, _) in lines {
            let tall = line.metrics().line_height;
            line.draw(&mut self.fonts, &mut self.cache, Color::rgb(ir, ig, ib), |x, y, bw, bh, c| {
                for (px, py) in (0..bh as i32).flat_map(|j| (0..bw as i32).map(move |i| (x + i + left, y + j + top))) {
                    if c.a() > 0 && (0..width as i32).contains(&px) && (0..height as i32).contains(&py) {
                        let i = ((py as u32 * width + px as u32) * 4) as usize;
                        over(&mut data[i..i + 4], [c.r(), c.g(), c.b(), c.a()]);
                    }
                }
            });
            top += tall.round() as i32;
        }
        Drawing { width, height, data }
    }
}

fn over(under: &mut [u8], c: [u8; 4]) {
    let (a, b) = (c[3] as f32 / 255.0, under[3] as f32 / 255.0);
    let all = a + b * (1.0 - a);
    if all > 0.0 {
        for i in 0..3 {
            under[i] = ((c[i] as f32 * a + under[i] as f32 * b * (1.0 - a)) / all).round() as u8;
        }
        under[3] = (all * 255.0).round() as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        let mut pen = Pen::new();
        let style = TitleStyle::default();
        let mut draw = |name: &str, role: &str| pen.title(&Title { name: name.into(), role: role.into() }, &style, (1920, 1080));
        let (one, two) = (draw("Ana Núñez", ""), draw("Ana Núñez", "Directora"));
        assert!(two.height > one.height && one.width > 100);
        assert_eq!(two.data.len(), (two.width * two.height * 4) as usize);
        // Something has been written, in the colour of the text.
        assert!(two.data.as_chunks::<4>().0.iter().filter(|p| p[..3] == style.ink).count() > 200);
        let long = draw(&"Nombre larguísimo ".repeat(12), "");
        assert!(long.width <= 1920 * 9 / 10 + 2 && long.height < one.height);
        // Nothing to say, and other alphabets.
        assert!(draw("", "").width > 0 && draw("Нина 山田", "مدير").width > 50);
    }

    #[test]
    fn transparent_edges_keep_their_colour() {
        let p = image::RgbaImage::from_fn(40, 20, |x, _| image::Rgba(if x < 20 { [200, 0, 0, 255] } else { [0, 255, 0, 0] }));
        let d = fit(&p, 10);
        assert_eq!((d.width, d.height), (20, 10));
        assert!(d.data.as_chunks::<4>().0.iter().all(|p| p[3] < 20 || p[1] < 12));
    }
}
