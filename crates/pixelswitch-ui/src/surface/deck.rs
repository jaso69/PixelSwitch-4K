//! Stream Deck of any size: one thread for each, which reads its keys and draws them.

use pixelswitch_proto::t;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use elgato_streamdeck::images::ImageRect;
use elgato_streamdeck::info::Kind;
use elgato_streamdeck::{StreamDeck, StreamDeckError, StreamDeckInput, list_devices, new_hidapi, refresh_device_list};
use image::{DynamicImage, Rgb, RgbImage};

use super::{DeckInfo, Face, In};

const LOOK: Duration = Duration::from_secs(2);
const READ: Duration = Duration::from_millis(15);

pub enum Touch {
    Key(usize, bool),
    /// On to the next page, or back.
    Page(bool),
    Turn(usize, i8),
    Push(usize),
}

/// What a key shows; after the keys, the dials.
pub struct Show(pub usize, pub Face);

/// What is done with a device, real or not.
trait Panel: Send {
    /// Waits a little.
    fn read(&mut self) -> Result<Vec<Touch>, String>;
    fn show(&mut self, all: BTreeMap<usize, Face>) -> Result<(), String>;
}

struct Real {
    deck: StreamDeck,
    /// Those down: the device tells how all are, not what changes.
    keys: Vec<bool>,
    dials: Vec<bool>,
}

/// Those that are not as they were, and how they are now.
fn changes(before: &mut Vec<bool>, now: Vec<bool>) -> Vec<(usize, bool)> {
    before.resize(now.len(), false);
    let news = now.iter().zip(&*before).enumerate().filter(|(_, (n, b))| n != b).map(|(i, (n, _))| (i, *n)).collect();
    *before = now;
    news
}

impl Panel for Real {
    fn read(&mut self) -> Result<Vec<Touch>, String> {
        let keys = self.deck.kind().key_count() as usize;
        Ok(match self.deck.read_input(Some(READ)) {
            Ok(StreamDeckInput::ButtonStateChange(now)) => changes(&mut self.keys, now)
                .into_iter()
                // After the keys, the two touch points of the Neo.
                .filter_map(|(i, down)| if i < keys { Some(Touch::Key(i, down)) } else { down.then_some(Touch::Page(i > keys)) })
                .collect(),
            Ok(StreamDeckInput::EncoderStateChange(now)) => changes(&mut self.dials, now).into_iter().filter(|c| c.1).map(|c| Touch::Push(c.0)).collect(),
            Ok(StreamDeckInput::EncoderTwist(all)) => all.into_iter().enumerate().filter(|t| t.1 != 0).map(|(i, n)| Touch::Turn(i, n)).collect(),
            Ok(StreamDeckInput::TouchScreenSwipe(from, to)) => vec![Touch::Page(to.0 < from.0)],
            // Bad data: it is still there.
            Ok(_) | Err(StreamDeckError::BadData) => Vec::new(),
            Err(e) => return Err(e.to_string()),
        })
    }

    fn show(&mut self, all: BTreeMap<usize, Face>) -> Result<(), String> {
        let kind = self.deck.kind();
        if !kind.is_visual() {
            return Ok(());
        }
        let keys = kind.key_count() as usize;
        let (w, h) = kind.key_image_format().size;
        for (i, face) in all {
            if i < keys {
                self.deck.set_button_image(i as u8, DynamicImage::ImageRgb8(draw(&face, w as u32, h as u32))).map_err(|e| e.to_string())?;
            } else if kind == Kind::Plus {
                let rect = ImageRect::from_image(DynamicImage::ImageRgb8(draw(&face, 200, 100))).map_err(|e| e.to_string())?;
                self.deck.write_lcd(((i - keys) * 200) as u16, 0, &rect).map_err(|e| e.to_string())?;
            }
        }
        self.deck.flush().map_err(|e| e.to_string())
    }
}

/// To try the program without a device: `PIXELSWITCH_DECK_PRUEBA=folder:8x4`. The keys are
/// left there as images, and those written in the file `toca` («3 1», «3 0») are pressed.
struct Fake(PathBuf);

impl Fake {
    fn from_env() -> Option<(DeckInfo, Fake)> {
        let v = std::env::var("PIXELSWITCH_DECK_PRUEBA").ok()?;
        let (dir, size) = v.rsplit_once(':')?;
        let (cols, rows) = size.split_once('x')?;
        Some((DeckInfo { serial: "prueba".into(), name: "Stream Deck de prueba".into(), cols: cols.parse().ok()?, rows: rows.parse().ok()?, dials: 0 }, Fake(dir.into())))
    }
}

impl Panel for Fake {
    fn read(&mut self) -> Result<Vec<Touch>, String> {
        std::thread::sleep(READ);
        let file = self.0.join("toca");
        let Ok(text) = std::fs::read_to_string(&file) else { return Ok(Vec::new()) };
        let _ = std::fs::remove_file(&file);
        Ok(text.lines().filter_map(|l| l.split_once(' ')).filter_map(|(k, d)| Some(Touch::Key(k.parse().ok()?, d == "1"))).collect())
    }

    fn show(&mut self, all: BTreeMap<usize, Face>) -> Result<(), String> {
        all.iter().try_for_each(|(i, f)| draw(f, 96, 96).save_with_format(self.0.join(format!("{i}.jpg")), image::ImageFormat::Jpeg)).map_err(|e| e.to_string())
    }
}

/// A key: a large word and a small one under it, cut to what fits.
fn draw(face: &Face, w: u32, h: u32) -> RgbImage {
    let mut picture = RgbImage::from_pixel(w, h, Rgb(face.fill));
    let font = FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).expect("letra incluida");
    let side = h as f32;
    let mut write = |text: &str, size: f32, middle: f32| {
        let width = |t: &str, size: f32| {
            let f = font.as_scaled(PxScale::from(size));
            t.chars().map(|c| f.h_advance(f.glyph_id(c))).sum::<f32>()
        };
        let room = w as f32 * 0.94;
        // First smaller, down to what can be read; and then cut.
        let size = (size * (room / width(text, size)).min(1.0)).max(side * 0.19);
        let mut text = text.to_string();
        while width(&text, size) > room * 1.01 && text.pop().is_some() {}
        let f = font.as_scaled(PxScale::from(size));
        let mut x = (w as f32 - width(&text, size)) / 2.0;
        for c in text.chars() {
            let id = f.glyph_id(c);
            let glyph = id.with_scale_and_position(f.scale(), point(x, middle + (f.ascent() + f.descent()) / 2.0));
            x += f.h_advance(id);
            let Some(o) = font.outline_glyph(glyph) else { continue };
            let at = o.px_bounds().min;
            o.draw(|gx, gy, cover| {
                let (px, py) = (gx as i32 + at.x as i32, gy as i32 + at.y as i32);
                if (0..w as i32).contains(&px) && (0..h as i32).contains(&py) {
                    let p = picture.get_pixel_mut(px as u32, py as u32);
                    // A light letter on a small screen: made a bit bolder.
                    let a = (cover * 1.5).min(1.0);
                    p.0 = p.0.map(|v| (v as f32 + (255.0 - v as f32) * a) as u8);
                }
            });
        }
    };
    if face.bottom.is_empty() {
        write(&face.top, side * 0.34, side * 0.5);
    } else {
        write(&face.top, side * 0.36, side * 0.36);
        write(&face.bottom, side * 0.23, side * 0.74);
    }
    picture
}

pub fn start(tx: Sender<In>) {
    if let Some((info, panel)) = Fake::from_env() {
        attend(info, Box::new(panel), tx.clone());
    }
    std::thread::spawn(move || {
        let mut api = match new_hidapi() {
            Ok(a) => a,
            Err(e) => return drop(tx.send(In::Trouble(t!("sin Stream Deck: {e}", "no Stream Deck: {e}")))),
        };
        let mut open: Vec<(String, std::thread::JoinHandle<()>)> = Vec::new();
        let mut refused = false;
        loop {
            open.retain(|o| !o.1.is_finished());
            let found = list_devices(&api);
            for (kind, serial) in found {
                if open.iter().any(|o| o.0 == serial) {
                    continue;
                }
                match StreamDeck::connect(&api, kind, &serial) {
                    Ok(deck) => {
                        refused = false;
                        let _ = deck.set_brightness(80);
                        let info = DeckInfo {
                            serial: serial.clone(),
                            name: deck.product().unwrap_or_else(|_| "Stream Deck".into()),
                            cols: kind.column_count() as usize,
                            rows: kind.row_count() as usize,
                            // The strip of the largest one is another way round: untried.
                            dials: if kind == Kind::Plus { 4 } else { 0 },
                        };
                        open.push((serial, attend(info, Box::new(Real { deck, keys: Vec::new(), dials: Vec::new() }), tx.clone())));
                    }
                    Err(e) => {
                        if !std::mem::replace(&mut refused, true) && tx.send(In::Trouble(t!("hay un Stream Deck, pero no se puede abrir (desenchúfalo y vuelve a enchufarlo; si sigue igual, puede que lo tenga otro programa): {e}", "there is a Stream Deck, but it cannot be opened (unplug it and plug it in again; if that does not help, another program may be using it): {e}"))).is_err() {
                            return;
                        }
                    }
                }
            }
            std::thread::sleep(LOOK);
            let _ = refresh_device_list(&mut api);
        }
    });
}

/// Until it is unplugged.
fn attend(info: DeckInfo, mut panel: Box<dyn Panel>, tx: Sender<In>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let (out, faces): (Sender<Show>, Receiver<Show>) = channel();
        let serial = info.serial.clone();
        if tx.send(In::DeckIn(info, out)).is_err() {
            return;
        }
        loop {
            // Only the last one for each key.
            let mut all = BTreeMap::new();
            loop {
                match faces.try_recv() {
                    Ok(Show(i, f)) => drop(all.insert(i, f)),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            let done = if all.is_empty() { Ok(()) } else { panel.show(all) };
            match done.and_then(|()| panel.read()) {
                Ok(news) => {
                    for t in news {
                        if tx.send(In::Deck(serial.clone(), t)).is_err() {
                            return;
                        }
                    }
                }
                Err(_) => return drop(tx.send(In::DeckOut(serial))),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changes() {
        let mut before = Vec::new();
        assert_eq!(changes(&mut before, vec![false, true]), [(1, true)]);
        assert_eq!(changes(&mut before, vec![true, true]), [(0, true)]);
        assert_eq!(changes(&mut before, vec![true, false]), [(1, false)]);
    }

    #[test]
    fn whole_words() {
        // A word that has been made smaller to fit is not cut too.
        let last = |t: &str| draw(&Face { top: t.into(), ..Face::default() }, 96, 96).enumerate_pixels().filter(|p| p.2.0[0] > 100).map(|p| p.0).max();
        assert!(["Rótulo", "EMITIR", "General"].iter().all(|t| last(t) > Some(85)));
    }

    #[test]
    fn keys_are_drawn_inside() {
        for (w, h) in [(72, 72), (96, 96), (200, 100)] {
            let p = draw(&Face { top: "NEGRO".into(), bottom: "Un nombre larguísimo que no cabe".into(), fill: [200, 0, 0] }, w, h);
            assert_eq!((p.dimensions(), p.get_pixel(0, 0).0), ((w, h), [200, 0, 0]));
            assert!(p.pixels().any(|p| p.0[1] > 200));
        }
        draw(&Face::default(), 72, 72);
    }
}
