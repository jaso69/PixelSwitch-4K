//! The language of the window, of the engine it starts and of the terminal's help: the system's,
//! or the one chosen with the button.

use std::path::PathBuf;

use clap::Command;
use pixelswitch_proto::idioma;

/// The chosen one, if any: `es` or `en`.
fn file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("pixelswitch/idioma"))
}

/// Whether it is English.
pub fn load() -> bool {
    match file().and_then(|f| std::fs::read_to_string(f).ok()).as_deref().map(str::trim) {
        Some("en") => true,
        Some("es") => false,
        _ => idioma::system_is_english(),
    }
}

/// If it cannot be saved, it lasts until the window is closed.
pub fn choose(english: bool) {
    idioma::set_english(english);
    if let Some(f) = file() {
        let _ = f.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(f, if english { "en\n" } else { "es\n" });
    }
}

/// The help of `--help`. In Spanish it is already in `Cli`.
pub fn command(cli: Command) -> Command {
    if idioma::english() { in_english(cli) } else { cli }
}

fn in_english(cli: Command) -> Command {
    cli.about("PixelSwitch 4K: video switcher. With no arguments, it opens the interface and starts the engine if it is not running yet.")
        .mut_arg("conectar", |a| a.long("connect").alias("conectar").value_name("HOST").help("Control another computer's mixer (HOST or HOST:PORT), without starting one here"))
        .mut_subcommand("motor", |c| {
            c.about("Only the engine, with no interface: for dedicated computers")
                .mut_arg("config", |a| a.help("Settings file (by default, ~/.config/pixelswitch/pixelswitch.json)"))
                .mut_arg("escuchar", |a| {
                    a.long("listen").alias("escuchar").help("Fixed control address and port. By default, 7410 on this computer, or on the whole network if it is opened from the interface or with “pixelswitch network open”. From another computer the password is needed")
                })
                .mut_arg("gpu", |a| a.help("GPU that does the mixing (part of its name); by default, the most powerful one"))
                .mut_arg("sin_salidas", |a| a.long("no-outputs").alias("sin-salidas").help("No outputs to monitors"))
                .mut_arg("ventana", |a| a.long("window").alias("ventana").value_name("SIGNAL").help("Also show a signal in a window, for tests: program, multiview, aux1…"))
        })
        .mut_subcommand("red", |c| {
            c.about("Open or close the control from other computers (the mixer has to be running)")
                .mut_subcommand("abrir", |c| c.about("Let other computers control the mixer. Asks for the password they will have to enter"))
                .mut_subcommand("cerrar", |c| c.about("Only from this computer. Disconnects those who are connected"))
        })
        .mut_subcommand("mandos", |c| c.about("Only the controllers (Stream Deck and MIDI) for this computer's mixer, with no interface"))
        .mut_subcommand("apagar", |c| c.about("Turn off this computer's mixer, even if the interface is closed"))
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, FromArgMatches};

    use crate::{Cli, Only, remote::Red};

    #[test]
    fn help_in_both_languages() {
        Cli::command().debug_assert();
        let mut english = super::in_english(Cli::command());
        english.clone().debug_assert();
        let help = english.render_long_help().to_string();
        assert!(help.contains("video switcher") && help.contains("network") && !help.contains("mesa"), "{help}");
    }

    /// Whatever the language of the help.
    #[test]
    fn orders_work_in_both_languages() {
        let read = |args: &[&str]| Cli::from_arg_matches(&Cli::command().try_get_matches_from(args).unwrap()).unwrap();
        for args in [["pixelswitch", "--conectar", "sala"], ["pixelswitch", "--connect", "sala"]] {
            assert_eq!(read(&args).conectar.as_deref(), Some("sala"));
        }
        for args in [["pixelswitch", "red", "abrir"], ["pixelswitch", "network", "open"]] {
            assert!(matches!(read(&args).only, Some(Only::Red { what: Red::Abrir })));
        }
        for args in [["pixelswitch", "motor", "--sin-salidas", "--escuchar", "0.0.0.0:1"], ["pixelswitch", "engine", "--no-outputs", "--listen", "0.0.0.0:1"]] {
            assert!(matches!(read(&args).only, Some(Only::Motor(_))));
        }
        assert!(matches!(read(&["pixelswitch", "off"]).only, Some(Only::Apagar)));
        assert!(matches!(read(&["pixelswitch", "controllers"]).only, Some(Only::Mandos)));
    }
}
