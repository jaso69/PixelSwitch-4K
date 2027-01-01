//! What is on air and what comes next: only the logic, without pictures.

use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use pixelswitch_proto::{AUXES, Bus, Effect, INPUTS, Logo, LogoState, MAX_MS, PIPS, Pip, PipState, TITLES, TITLE_CHARS, Title, TitleStyle, TitlesState};
use serde::{Deserialize, Serialize};

/// How long the fade to black takes.
const FTB_SECONDS: f32 = 1.0;

/// A picture in picture. It goes over the program and stays through its transitions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layer {
    #[serde(flatten)]
    pub config: Pip,
    pub on: bool,
    #[serde(skip)]
    pub level: f32,
    #[serde(skip)]
    pub preview: bool,
    /// Empty as soon as it is not seen.
    #[serde(skip)]
    going: bool,
}

/// With an empty one (`source` 0) nothing is on, nor seen: nobody has to look for its input.
impl Layer {
    fn remove(&mut self) {
        (self.on, self.preview, self.going) = (false, false, true);
    }

    pub fn put(&mut self, on: bool) -> Result<(), String> {
        self.ready(on)?;
        self.on = on;
        // It was only to get it ready.
        self.preview = false;
        Ok(())
    }

    pub fn look(&mut self, on: bool) -> Result<(), String> {
        self.ready(on)?;
        self.preview = on;
        Ok(())
    }

    fn ready(&mut self, on: bool) -> Result<(), String> {
        if on && self.config.source == 0 {
            return Err(tr("ese PiP está vacío: elige su imagen en «PiP y croma»", "that PiP is empty: choose its picture in “PiP and chroma”").into());
        }
        if on {
            self.going = false;
        }
        Ok(())
    }

    pub fn set(&mut self, mut config: Pip) {
        config.repair();
        if config.source == 0 {
            return self.remove();
        }
        (self.config, self.going) = (config, false);
    }

    /// How much of it is seen in the program, or in the preview (`ahead`), where there
    /// are no fades.
    pub fn seen(&self, ahead: bool) -> f32 {
        if ahead { if self.preview || self.on { 1.0 } else { 0.0 } } else { self.level }
    }

    pub fn state(&self) -> PipState {
        PipState { config: self.config.clone(), on: self.on, level: self.level, preview: self.preview }
    }
}

/// The names: one at a time, and always the last thing on top.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Titles {
    pub list: Vec<Title>,
    pub style: TitleStyle,
    /// The one asked for, and the one seen: to change, one goes and then the other comes.
    #[serde(skip)]
    pub air: Option<Title>,
    #[serde(skip)]
    pub shown: Option<Title>,
    #[serde(skip)]
    pub level: f32,
    /// Already drawn, and so it can come in.
    #[serde(skip)]
    pub ready: bool,
    #[serde(skip)]
    pub preview: Option<Title>,
}

impl Titles {
    fn number(&self, n: Option<usize>) -> Result<Option<Title>, String> {
        n.map(|n| n.checked_sub(1).and_then(|i| self.list.get(i)).cloned().ok_or_else(|| t!("no existe el rótulo {n}", "there is no title {n}"))).transpose()
    }

    pub fn put(&mut self, n: Option<usize>) -> Result<(), String> {
        self.air = self.number(n)?;
        self.preview = None;
        Ok(())
    }

    pub fn look(&mut self, n: Option<usize>) -> Result<(), String> {
        self.preview = self.number(n)?;
        Ok(())
    }

    pub fn set(&mut self, mut list: Vec<Title>) -> Result<(), String> {
        if list.len() > TITLES {
            return Err(t!("caben {TITLES} rótulos como mucho", "there is room for {TITLES} titles at most"));
        }
        for t in &mut list {
            for text in [&mut t.name, &mut t.role] {
                *text = text.chars().filter(|c| !c.is_control()).take(TITLE_CHARS).collect();
            }
        }
        // The one being got ready is seen as it is written.
        if let Some(i) = self.preview.as_ref().and_then(|p| self.list.iter().position(|t| t == p)) && list.len() == self.list.len() {
            self.preview = Some(list[i].clone());
        }
        self.list = list;
        Ok(())
    }

    /// The one of the preview: what is being got ready or, if nothing, what is on air.
    pub fn ahead(&self) -> Option<&Title> {
        self.preview.as_ref().or(self.air.as_ref())
    }

    fn step(&mut self, ms: f32) {
        // Half to go and half to come.
        let change = ms / (self.style.ms.max(1) as f32);
        if self.air == self.shown {
            if self.shown.is_some() && (self.ready || self.level > 0.0) {
                self.level = (self.level + change).min(1.0);
            }
        } else {
            self.level = (self.level - change).max(0.0);
            if self.level == 0.0 {
                self.shown = self.air.clone();
                self.ready = false;
            }
        }
    }

    pub fn state(&self) -> TitlesState {
        TitlesState { list: self.list.clone(), style: self.style.clone(), air: self.air.clone(), level: self.level, preview: self.preview.clone() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    #[serde(flatten)]
    pub config: Logo,
    pub on: bool,
    #[serde(skip)]
    pub level: f32,
    #[serde(skip)]
    pub ready: bool,
    #[serde(skip)]
    pub preview: bool,
}

impl Mark {
    pub fn seen(&self, ahead: bool) -> f32 {
        if ahead { if self.preview || self.on { 1.0 } else { 0.0 } } else { self.level }
    }

    pub fn state(&self, trouble: Option<String>) -> LogoState {
        LogoState { config: self.config.clone(), on: self.on, level: self.level, preview: self.preview, trouble }
    }
}

/// A picture in picture and the program changing places: what there was goes out while what
/// there is now, already in its place, comes in.
#[derive(Debug, Clone, PartialEq)]
pub struct Swap {
    /// Which of them, from 0.
    pub pip: usize,
    /// What the program had, and what the box had.
    pub program: usize,
    pub source: usize,
    /// 0 to 1.
    pub position: f32,
}

impl Swap {
    /// How much is seen of what comes in: it starts and ends slowly.
    pub fn seen(&self) -> f32 {
        let p = self.position.clamp(0.0, 1.0);
        p * p * (3.0 - 2.0 * p)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mixer {
    pub program: usize,
    pub preview: usize,
    pub effect: Effect,
    pub ms: u32,
    pub aux: Vec<Bus>,
    /// The one of them that comes out by `Bus::Sent`.
    pub sent: usize,
    pub pips: Vec<Layer>,
    pub titles: Titles,
    pub logo: Mark,
    #[serde(skip)]
    pub position: f32,
    #[serde(skip)]
    pub running: bool,
    #[serde(skip)]
    pub swapping: Option<Swap>,
    #[serde(skip)]
    pub ftb: bool,
    #[serde(skip)]
    pub ftb_level: f32,
}

impl Default for Mixer {
    fn default() -> Mixer {
        Mixer { program: 1, preview: 2, effect: Effect::Mix, ms: 1000, aux: vec![Bus::Program; AUXES], sent: 1, pips: (0..PIPS).map(first).collect(), titles: Titles::default(), logo: Mark::default(), position: 0.0, running: false, swapping: None, ftb: false, ftb_level: 0.0 }
    }
}

/// As it is before anyone touches it: empty, and not one over the other.
fn first(i: usize) -> Layer {
    let mut config = Pip { source: 0, ..Default::default() };
    config.place(if i == 0 { 1.0 } else { 0.0 }, 1.0);
    Layer { config, ..Default::default() }
}

fn input(n: usize) -> Result<usize, String> {
    if (1..=INPUTS).contains(&n) { Ok(n) } else { Err(t!("no existe la entrada {n}", "there is no input {n}")) }
}

impl Mixer {
    /// Puts right what an edited or older settings file may bring.
    pub fn repair(&mut self) {
        self.program = input(self.program).unwrap_or(1);
        self.preview = input(self.preview).unwrap_or(1);
        self.ms = self.ms.min(MAX_MS);
        self.aux.resize(AUXES, Bus::Program);
        for a in &mut self.aux {
            if matches!(a, Bus::Aux(_) | Bus::Sent) {
                *a = Bus::Program;
            }
        }
        if !(1..=AUXES).contains(&self.sent) {
            self.sent = 1;
        }
        self.pips.truncate(PIPS);
        self.pips.extend((self.pips.len()..PIPS).map(first));
        for p in &mut self.pips {
            p.config.repair();
            p.on &= p.config.source != 0;
        }
        self.titles.list.truncate(TITLES);
        self.titles.style.repair();
        self.logo.config.repair();
    }

    pub fn pip(&mut self, n: usize) -> Result<&mut Layer, String> {
        n.checked_sub(1).and_then(|i| self.pips.get_mut(i)).ok_or_else(|| t!("no existe el PiP {n}", "there is no PiP {n}"))
    }

    pub fn remove_pip(&mut self, n: usize) -> Result<(), String> {
        self.pip(n)?.remove();
        Ok(())
    }

    /// The program and what is in that box change places, in what a transition lasts. The box
    /// stays as it is. Asked for again halfway, it goes back from where it is.
    pub fn swap_pip(&mut self, n: usize) -> Result<(), String> {
        self.idle()?;
        if self.swapping.as_ref().is_some_and(|s| s.pip + 1 != n) {
            return Err(tr("el otro PiP todavía se está invirtiendo", "the other PiP is still swapping").into());
        }
        let (program, ms) = (self.program, self.ms);
        let position = self.swapping.as_ref().map_or(0.0, |s| 1.0 - s.position);
        let p = self.pip(n)?;
        if !p.on {
            return Err(tr("ese PiP no está en el aire: ponlo antes de invertirlo", "that PiP is not on air: put it on air before swapping it").into());
        }
        // The cloth would be seen whole, and the other one would lose that color.
        if p.config.key.on {
            return Err(tr("ese PiP lleva croma y no se puede invertir: se vería la tela", "that PiP has chroma key and cannot be swapped: the backdrop would show").into());
        }
        let source = std::mem::replace(&mut p.config.source, program);
        self.program = source;
        self.swapping = (ms > 0 && source != program).then_some(Swap { pip: n - 1, program, source, position });
        Ok(())
    }

    /// What is kept of it: nothing of what is halfway.
    pub fn kept(&self) -> Mixer {
        let mut m = Mixer { position: 0.0, running: false, swapping: None, ftb: false, ftb_level: 0.0, ..self.clone() };
        for (i, p) in m.pips.iter_mut().enumerate() {
            *p = if p.going { first(i) } else { Layer { config: p.config.clone(), on: p.on, ..Default::default() } };
        }
        m.titles = Titles { list: m.titles.list, style: m.titles.style, ..Default::default() };
        m.logo = Mark { config: m.logo.config, on: m.logo.on, ..Default::default() };
        m
    }

    /// Becomes that one; what was seen and is not in it fades out. `scene`: the names stay,
    /// and the program changes with the transition.
    pub fn load(&mut self, kept: &Mixer, scene: bool) -> Result<(), String> {
        self.idle()?;
        let mut new = kept.kept();
        (new.ftb, new.ftb_level) = (self.ftb, self.ftb_level);
        // Presets say what each auxiliary has; which one is sent is only changed by hand.
        new.sent = self.sent;
        for (new, old) in new.pips.iter_mut().zip(&self.pips) {
            if new.config.source == 0 && old.level > 0.0 {
                // To fade out it still has to be something.
                *new = old.clone();
                new.remove();
            }
            new.level = old.level;
        }
        (new.logo.level, new.logo.ready) = (self.logo.level, self.logo.ready);
        if scene {
            new.titles = self.titles.clone();
            if new.program != self.program {
                (new.program, new.preview) = (self.program, new.program);
                new.auto();
            }
        } else {
            (new.titles.shown, new.titles.level, new.titles.ready) = (self.titles.shown.take(), self.titles.level, self.titles.ready);
        }
        *self = new;
        Ok(())
    }

    fn swap(&mut self) {
        std::mem::swap(&mut self.program, &mut self.preview);
        self.position = 0.0;
        self.running = false;
        self.swapping = None;
    }

    /// Both pictures are on air in the middle of a transition: changing either would be
    /// seen as a jump.
    pub fn idle(&self) -> Result<(), String> {
        if self.position > 0.0 || self.running { Err(tr("hay una transición a medias: termínala con AUTO, CUT o la palanca", "there is a transition halfway: finish it with AUTO, CUT or the T-bar").into()) } else { Ok(()) }
    }

    pub fn cut(&mut self) {
        self.swap();
    }

    /// Finishes a transition left halfway with the lever, too. With a picture in picture
    /// changing places, it waits for it.
    pub fn auto(&mut self) {
        if self.ms == 0 { self.swap() } else { self.running = true }
    }

    pub fn tbar(&mut self, position: f32) -> Result<(), String> {
        if !position.is_finite() {
            return Err(tr("posición de la palanca no válida", "invalid T-bar position").into());
        }
        if self.swapping.is_some() && position > 0.0 {
            return Err(tr("el PiP todavía se está invirtiendo", "the PiP is still swapping").into());
        }
        self.running = false;
        self.position = position.clamp(0.0, 1.0);
        if self.position >= 0.999 {
            self.swap();
        }
        Ok(())
    }

    pub fn set_program(&mut self, n: usize) -> Result<(), String> {
        self.idle()?;
        self.program = input(n)?;
        self.swapping = None;
        Ok(())
    }

    pub fn set_preview(&mut self, n: usize) -> Result<(), String> {
        self.idle()?;
        self.preview = input(n)?;
        Ok(())
    }

    pub fn set_aux(&mut self, n: usize, source: Bus) -> Result<(), String> {
        if matches!(source, Bus::Aux(_) | Bus::Sent) {
            return Err(tr("un auxiliar no puede tomar la señal de otro", "an auxiliary cannot take another one's signal").into());
        }
        *n.checked_sub(1).and_then(|i| self.aux.get_mut(i)).ok_or_else(|| t!("no existe el auxiliar {n}", "there is no auxiliary {n}"))? = source;
        Ok(())
    }

    pub fn send_aux(&mut self, n: usize) -> Result<(), String> {
        if !(1..=AUXES).contains(&n) {
            return Err(t!("no existe el auxiliar {n}", "there is no auxiliary {n}"));
        }
        self.sent = n;
        Ok(())
    }

    /// One frame more, `seconds` long.
    pub fn step(&mut self, seconds: f32) {
        if let Some(s) = &mut self.swapping {
            s.position += seconds * 1000.0 / self.ms.max(1) as f32;
            if s.position >= 0.999 {
                self.swapping = None;
            }
        } else if self.running {
            self.position += seconds * 1000.0 / self.ms.max(1) as f32;
            if self.position >= 0.999 {
                self.swap();
            }
        }
        for (i, p) in self.pips.iter_mut().enumerate() {
            let change = seconds * 1000.0 / p.config.ms.max(1) as f32;
            p.level = if p.on { (p.level + change).min(1.0) } else { (p.level - change).max(0.0) };
            if p.going && p.level == 0.0 {
                *p = first(i);
            }
        }
        self.titles.step(seconds * 1000.0);
        let logo = &mut self.logo;
        let change = seconds * 1000.0 / logo.config.ms.max(1) as f32;
        logo.level = if !logo.on { (logo.level - change).max(0.0) } else if logo.ready { (logo.level + change).min(1.0) } else { logo.level };
        let change = seconds / FTB_SECONDS;
        self.ftb_level = if self.ftb { (self.ftb_level + change).min(1.0) } else { (self.ftb_level - change).max(0.0) };
    }

    /// An auxiliary is only another name for what it carries.
    pub fn resolve(&self, bus: Bus) -> Bus {
        match bus {
            Bus::Aux(n) => self.aux.get(n.wrapping_sub(1)).copied().unwrap_or(Bus::Black),
            Bus::Sent => self.resolve(Bus::Aux(self.sent)),
            b => b,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_air(m: &Mixer) -> (usize, usize) {
        (m.program, m.preview)
    }

    #[test]
    fn a_pip_can_be_removed() {
        let mut m = Mixer::default();
        assert!(m.pips[0].put(true).is_err() && m.pips[0].look(true).is_err());
        let config = Pip { source: 3, ms: 100, ..Default::default() };
        m.pips[0].set(config.clone());
        m.pips[0].put(true).unwrap();
        m.step(0.2);
        let before = m.kept();
        m.remove_pip(1).unwrap();
        // It fades out first, but nobody keeps it.
        m.step(0.05);
        assert!(m.pips[0].config.source == 3 && m.pips[0].level > 0.0 && m.kept().pips[0] == first(0));
        m.step(0.1);
        assert_eq!(m.pips[0], first(0));
        // A preset without it takes it off in the same way, and one with it brings it back.
        let empty = m.kept();
        m.load(&before, true).unwrap();
        m.step(0.2);
        assert!(m.pips[0].level == 1.0 && m.pips[0].config == config);
        m.load(&empty, true).unwrap();
        assert!(m.pips[0].level == 1.0 && m.pips[0].config.source == 3 && !m.pips[0].on);
        m.step(0.2);
        assert_eq!(m.pips[0], first(0));
        // Choosing another in the meantime, it stays.
        m.pips[1].set(config.clone());
        m.remove_pip(2).unwrap();
        m.pips[1].set(config.clone());
        m.step(1.0);
        assert_eq!(m.pips[1].config, config);
    }

    #[test]
    fn a_pip_changes_places_with_the_program() {
        let mut m = Mixer::default();
        let config = Pip { source: 3, crop: [0.2, 0.0, 0.2, 0.0], ..Default::default() };
        m.pips[0].set(config.clone());
        assert!(m.swap_pip(1).is_err() && m.swap_pip(2).is_err() && m.swap_pip(3).is_err());
        m.pips[0].put(true).unwrap();
        m.step(1.0);
        m.swap_pip(1).unwrap();
        // Without touching the box nor what comes next.
        assert_eq!((on_air(&m), m.pips[0].level), ((3, 2), 1.0));
        assert_eq!(m.pips[0].config, Pip { source: 1, ..config.clone() });
        // It takes what a transition does, and halfway it can go back without a jump.
        m.step(0.25);
        assert_eq!(m.swapping, Some(Swap { pip: 0, program: 1, source: 3, position: 0.25 }));
        assert!(m.tbar(0.5).is_err() && m.kept().swapping.is_none());
        m.swap_pip(1).unwrap();
        assert_eq!(m.swapping, Some(Swap { pip: 0, program: 3, source: 1, position: 0.75 }));
        assert_eq!((on_air(&m), &m.pips[0].config), ((1, 2), &config));
        // AUTO waits for it.
        m.auto();
        m.step(0.25);
        assert_eq!((&m.swapping, m.position), (&None, 0.0));
        m.step(0.5);
        assert_eq!(m.position, 0.5);
        m.step(0.5);
        m.cut();
        assert_eq!(on_air(&m), (1, 2));
        // What is asked for at once is done at once.
        m.swap_pip(1).unwrap();
        m.set_program(1).unwrap();
        assert!(m.swapping.is_none());
        m.pips[0].set(config.clone());
        m.ms = 0;
        m.swap_pip(1).unwrap();
        assert!(m.swapping.is_none());
        m.swap_pip(1).unwrap();
        m.tbar(0.5).unwrap();
        assert!(m.swap_pip(1).is_err());
        m.tbar(0.0).unwrap();
        m.pips[0].config.key.on = true;
        assert!(m.swap_pip(1).is_err());
        assert_eq!((on_air(&m), m.pips[0].config.source), ((1, 2), 3));
    }

    #[test]
    fn auto_lasts_what_it_says() {
        let mut m = Mixer { ms: 1000, ..Default::default() };
        m.auto();
        for _ in 0..49 {
            m.step(0.02);
        }
        assert_eq!(on_air(&m), (1, 2));
        m.step(0.02);
        assert_eq!(on_air(&m), (2, 1));
        assert!(!m.running && m.position == 0.0);
        m.step(0.02);
        assert_eq!(m.position, 0.0);
    }

    #[test]
    fn lever_then_auto() {
        let mut m = Mixer::default();
        m.tbar(0.5).unwrap();
        assert!(m.set_preview(5).is_err() && m.set_program(5).is_err());
        m.step(0.02);
        assert_eq!(m.position, 0.5);
        m.auto();
        for _ in 0..26 {
            m.step(0.02);
        }
        assert_eq!(on_air(&m), (2, 1));
        assert!(m.tbar(f32::NAN).is_err());
        m.tbar(1.0).unwrap();
        assert_eq!(on_air(&m), (1, 2));
    }

    #[test]
    fn cut_and_no_time() {
        let mut m = Mixer { ms: 0, ..Default::default() };
        m.cut();
        assert_eq!(on_air(&m), (2, 1));
        m.auto();
        assert_eq!(on_air(&m), (1, 2));
    }

    #[test]
    fn pip_comes_and_goes() {
        let mut m = Mixer::default();
        assert!(m.pip(0).is_err() && m.pip(3).is_err());
        let p = m.pip(1).unwrap();
        (p.on, p.config.ms) = (true, 100);
        m.step(0.02);
        assert!((m.pips[0].level - 0.2).abs() < 1e-5 && m.pips[0].seen(true) == 1.0 && m.pips[1].seen(true) == 0.0);
        // A change of program does not touch it.
        m.cut();
        for _ in 0..5 {
            m.step(0.02);
        }
        assert_eq!(m.pips[0].level, 1.0);
        let p = m.pip(1).unwrap();
        (p.on, p.config.ms) = (false, 0);
        m.step(0.02);
        assert_eq!(m.pips[0].level, 0.0);
    }

    #[test]
    fn titles_take_turns() {
        let mut m = Mixer::default();
        let named = |n: &str| Title { name: n.into(), ..Default::default() };
        m.titles.set(vec![named("Ana"), named("Luis\n")]).unwrap();
        assert!(m.titles.put(Some(3)).is_err() && m.titles.put(Some(0)).is_err());
        m.titles.style.ms = 40;
        m.titles.put(Some(1)).unwrap();
        for _ in 0..5 {
            m.step(0.02);
        }
        // It waits to be drawn.
        assert_eq!((m.titles.level, m.titles.shown.clone()), (0.0, Some(named("Ana"))));
        m.titles.ready = true;
        for _ in 0..2 {
            m.step(0.02);
        }
        assert_eq!(m.titles.level, 1.0);
        // Changing the list does not touch what is on air; the other one waits for it to go.
        m.titles.set(vec![named("Eva"), named("Luis")]).unwrap();
        m.titles.put(Some(2)).unwrap();
        m.step(0.02);
        assert_eq!((m.titles.level, m.titles.shown.clone()), (0.5, Some(named("Ana"))));
        m.step(0.02);
        assert_eq!((m.titles.level, m.titles.shown.clone(), m.titles.ready), (0.0, Some(named("Luis")), false));
        m.titles.look(Some(1)).unwrap();
        m.titles.set(vec![named("Eva G."), named("Luis")]).unwrap();
        assert_eq!(m.titles.ahead(), Some(&named("Eva G.")));
        m.titles.put(None).unwrap();
        m.step(1.0);
        assert_eq!((m.titles.shown.clone(), m.titles.ahead()), (None, None));
    }

    #[test]
    fn memories() {
        let mut m = Mixer::default();
        let ana = Title { name: "Ana".into(), ..Default::default() };
        m.titles.set(vec![ana.clone()]).unwrap();
        (m.program, m.preview, m.ms) = (4, 5, 100);
        m.pip(2).unwrap().on = true;
        let kept = m.kept();
        assert_eq!(serde_json::from_str::<Mixer>(&serde_json::to_string(&kept).unwrap()).unwrap(), kept);

        let mut now = Mixer::default();
        now.pip(1).unwrap().on = true;
        now.titles.set(vec![Title { name: "Luis".into(), ..Default::default() }]).unwrap();
        now.titles.ready = true;
        now.titles.put(Some(1)).unwrap();
        now.step(1.0);
        now.titles.ready = true;
        now.step(1.0);
        now.tbar(0.5).unwrap();
        assert!(now.load(&kept, false).is_err());
        now.tbar(0.0).unwrap();
        // The scene: by the transition, and the name stays on air.
        let mut scene = now.clone();
        scene.load(&kept, true).unwrap();
        assert_eq!((on_air(&scene), scene.running, scene.titles.level), ((1, 4), true, 1.0));
        assert_eq!((scene.pips[0].on, scene.pips[0].level, scene.pips[1].on), (false, 1.0, true));
        scene.step(0.2);
        assert_eq!((on_air(&scene), scene.titles.list[0].name.as_str()), ((4, 1), "Luis"));
        // All of it: at once, and the name that was on air goes out by itself.
        now.load(&kept, false).unwrap();
        assert_eq!((on_air(&now), now.running, now.titles.list.clone(), now.titles.level), ((4, 5), false, vec![ana], 1.0));
        now.step(1.0);
        assert_eq!((now.titles.level, now.pips[1].level), (0.0, 1.0));
        assert_eq!(now.kept(), kept);
    }

    #[test]
    fn wrong_numbers() {
        let mut m = Mixer::default();
        assert!(m.set_preview(0).is_err() && m.set_program(9).is_err());
        assert!(m.set_aux(0, Bus::Program).is_err() && m.set_aux(9, Bus::Program).is_err() && m.set_aux(1, Bus::Aux(2)).is_err());
        m.set_aux(2, Bus::Input(4)).unwrap();
        assert_eq!(m.resolve(Bus::Aux(2)), Bus::Input(4));
        assert_eq!(m.resolve(Bus::Sent), Bus::Program);
        m.send_aux(2).unwrap();
        assert_eq!(m.resolve(Bus::Sent), Bus::Input(4));
        assert!(m.send_aux(0).is_err() && m.send_aux(9).is_err() && m.set_aux(1, Bus::Sent).is_err());
        m.load(&Mixer::default(), true).unwrap();
        assert_eq!((m.sent, m.resolve(Bus::Sent)), (2, Bus::Program));
    }

    #[test]
    fn repairs_settings() {
        let mut m: Mixer = serde_json::from_str(r#"{"program":40,"aux":["aux1","aux"],"sent":9}"#).unwrap();
        m.repair();
        assert_eq!((m.program, m.aux, m.sent), (1, vec![Bus::Program; AUXES], 1));
    }

    #[test]
    fn fade_to_black() {
        let mut m = Mixer { ftb: true, ..Default::default() };
        for _ in 0..60 {
            m.step(0.02);
        }
        assert_eq!(m.ftb_level, 1.0);
        m.ftb = false;
        m.step(0.5);
        assert!((m.ftb_level - 0.5).abs() < 0.01);
    }
}
