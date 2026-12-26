//! What is on air and what comes next: only the logic, without pictures.

use pixelswitch_proto::{AUXES, Bus, Effect, INPUTS, MAX_MS};
use serde::{Deserialize, Serialize};

/// How long the fade to black takes.
const FTB_SECONDS: f32 = 1.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mixer {
    pub program: usize,
    pub preview: usize,
    pub effect: Effect,
    pub ms: u32,
    pub aux: Vec<Bus>,
    #[serde(skip)]
    pub position: f32,
    #[serde(skip)]
    pub running: bool,
    #[serde(skip)]
    pub ftb: bool,
    #[serde(skip)]
    pub ftb_level: f32,
}

impl Default for Mixer {
    fn default() -> Mixer {
        Mixer { program: 1, preview: 2, effect: Effect::Mix, ms: 1000, aux: vec![Bus::Program; AUXES], position: 0.0, running: false, ftb: false, ftb_level: 0.0 }
    }
}

fn input(n: usize) -> Result<usize, String> {
    if (1..=INPUTS).contains(&n) { Ok(n) } else { Err(format!("no existe la entrada {n}")) }
}

impl Mixer {
    /// Puts right what an edited or older settings file may bring.
    pub fn repair(&mut self) {
        self.program = input(self.program).unwrap_or(1);
        self.preview = input(self.preview).unwrap_or(1);
        self.ms = self.ms.min(MAX_MS);
        self.aux.resize(AUXES, Bus::Program);
        for a in &mut self.aux {
            if matches!(a, Bus::Aux(_)) {
                *a = Bus::Program;
            }
        }
    }

    fn swap(&mut self) {
        std::mem::swap(&mut self.program, &mut self.preview);
        self.position = 0.0;
        self.running = false;
    }

    /// Both pictures are on air in the middle of a transition: changing either would be
    /// seen as a jump.
    fn idle(&self) -> Result<(), String> {
        if self.position > 0.0 || self.running { Err("hay una transición a medias: termínala con AUTO, CUT o la palanca".into()) } else { Ok(()) }
    }

    pub fn cut(&mut self) {
        self.swap();
    }

    /// Finishes a transition left halfway with the lever, too.
    pub fn auto(&mut self) {
        if self.ms == 0 { self.swap() } else { self.running = true }
    }

    pub fn tbar(&mut self, position: f32) -> Result<(), String> {
        if !position.is_finite() {
            return Err("posición de la palanca no válida".into());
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
        Ok(())
    }

    pub fn set_preview(&mut self, n: usize) -> Result<(), String> {
        self.idle()?;
        self.preview = input(n)?;
        Ok(())
    }

    pub fn set_aux(&mut self, n: usize, source: Bus) -> Result<(), String> {
        if matches!(source, Bus::Aux(_)) {
            return Err("un auxiliar no puede tomar la señal de otro".into());
        }
        *n.checked_sub(1).and_then(|i| self.aux.get_mut(i)).ok_or_else(|| format!("no existe el auxiliar {n}"))? = source;
        Ok(())
    }

    /// One frame more, `seconds` long.
    pub fn step(&mut self, seconds: f32) {
        if self.running {
            self.position += seconds * 1000.0 / self.ms.max(1) as f32;
            if self.position >= 0.999 {
                self.swap();
            }
        }
        let change = seconds / FTB_SECONDS;
        self.ftb_level = if self.ftb { (self.ftb_level + change).min(1.0) } else { (self.ftb_level - change).max(0.0) };
    }

    /// An auxiliary is only another name for what it carries.
    pub fn resolve(&self, bus: Bus) -> Bus {
        match bus {
            Bus::Aux(n) => self.aux.get(n.wrapping_sub(1)).copied().unwrap_or(Bus::Black),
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
    fn wrong_numbers() {
        let mut m = Mixer::default();
        assert!(m.set_preview(0).is_err() && m.set_program(9).is_err());
        assert!(m.set_aux(0, Bus::Program).is_err() && m.set_aux(5, Bus::Program).is_err() && m.set_aux(1, Bus::Aux(2)).is_err());
        m.set_aux(2, Bus::Input(4)).unwrap();
        assert_eq!(m.resolve(Bus::Aux(2)), Bus::Input(4));
    }

    #[test]
    fn repairs_settings() {
        let mut m: Mixer = serde_json::from_str(r#"{"program":40,"aux":["aux1"]}"#).unwrap();
        m.repair();
        assert_eq!((m.program, m.aux), (1, vec![Bus::Program; AUXES]));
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
