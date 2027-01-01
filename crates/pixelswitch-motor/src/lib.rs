//! The video mixer's engine (`pixelswitch motor`). This thread owns the windows of the outputs; the
//! mix goes in its own (`engine.rs`).

mod caption;
mod control;
mod decklink;
mod engine;
mod feed;
mod files;
mod film;
mod gpu;
mod input;
mod log;
mod mixer;
mod ndi;
mod output;
mod pdf;
mod ring;
mod show;
mod sound;
mod take;
mod upload;

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use anyhow::Context;
use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::{Bus, OutputState};
use tracing::{error, info, warn};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::monitor::MonitorHandle;
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Fullscreen, Window, WindowId};

use control::{Control, Msg};
use engine::Engine;
use gpu::Gpu;
use output::{Output, Stage};

/// How often monitors plugged in or out are looked for.
const LOOK: Duration = Duration::from_secs(1);

#[derive(clap::Args)]
pub struct Args {
    /// Fichero de configuración (por defecto, ~/.config/pixelswitch/pixelswitch.json)
    #[arg(long)]
    config: Option<PathBuf>,
    /// Dirección y puerto de control, fijos. Por defecto, el 7410 de este equipo, o de toda la
    /// red si se abre desde la interfaz o con «pixelswitch red abrir». Desde otro equipo hace
    /// falta la contraseña
    #[arg(long, alias = "listen")]
    escuchar: Option<SocketAddr>,
    /// GPU que mezcla (parte de su nombre); por defecto, la más potente
    #[arg(long)]
    gpu: Option<String>,
    /// Sin salidas a monitores
    #[arg(long, alias = "no-outputs")]
    sin_salidas: bool,
    /// Enseña además una señal en una ventana, para pruebas: program, multiview, aux1…
    #[arg(long, alias = "window")]
    ventana: Vec<Bus>,
    /// The file its output goes to, for it not to grow without end.
    #[arg(long, hide = true)]
    registro: Option<PathBuf>,
}

/// For the thread of the windows.
enum Wake {
    Outputs(BTreeMap<String, Bus>),
    /// The engine has ended.
    Quit,
}

/// Name of the test windows among the outputs.
fn window_name(bus: Bus) -> String {
    format!("{}{bus}", show::TEST_WINDOW)
}

struct App {
    instance: wgpu::Instance,
    gpu: Arc<Gpu>,
    stage: Arc<Stage>,
    engine: Sender<Msg>,
    /// What each output should show; its presence is what matters here.
    wanted: BTreeMap<String, Bus>,
    windows: HashMap<String, Output>,
    monitors: Vec<OutputState>,
    look: Instant,
    test: Vec<Bus>,
}

impl App {
    fn monitors(event_loop: &ActiveEventLoop) -> Vec<(OutputState, MonitorHandle)> {
        let mut all: Vec<_> = event_loop
            .available_monitors()
            .enumerate()
            .map(|(i, m)| {
                let size = m.size();
                let hz = m.refresh_rate_millihertz().unwrap_or(0) as f64 / 1000.0;
                (OutputState { monitor: m.name().unwrap_or_else(|| format!("monitor {}", i + 1)), width: size.width, height: size.height, hz, connected: true, bus: None, name: None, trouble: None }, m)
            })
            .collect();
        all.sort_by(|a, b| a.0.monitor.cmp(&b.0.monitor));
        all
    }

    /// A window for each output with a monitor, and none for the rest.
    fn arrange(&mut self, event_loop: &ActiveEventLoop) {
        let found = App::monitors(event_loop);
        let states: Vec<_> = found.iter().map(|m| m.0.clone()).collect();
        if states != self.monitors {
            for m in &states {
                info!("monitor {}: {}x{} a {} Hz", m.monitor, m.width, m.height, m.hz);
            }
            self.monitors = states.clone();
            let _ = self.engine.send(Msg::Monitors(states));
        }
        let test: Vec<String> = self.test.iter().map(|b| window_name(*b)).collect();
        let wanted = &self.wanted;
        self.windows.retain(|name, _| test.contains(name) || (wanted.contains_key(name) && found.iter().any(|m| &m.0.monitor == name)));
        for (state, monitor) in found {
            if self.wanted.contains_key(&state.monitor) && !self.windows.contains_key(&state.monitor) {
                let attrs = Window::default_attributes().with_title(format!("PixelSwitch 4K · {}", state.monitor)).with_fullscreen(Some(Fullscreen::Borderless(Some(monitor))));
                self.open(event_loop, attrs, state.monitor, false);
            }
        }
        for name in test {
            if !self.windows.contains_key(&name) {
                let attrs = Window::default_attributes().with_title(format!("PixelSwitch 4K · {name}")).with_inner_size(winit::dpi::LogicalSize::new(960, 540));
                self.open(event_loop, attrs, name, true);
            }
        }
    }

    fn open(&mut self, event_loop: &ActiveEventLoop, attrs: winit::window::WindowAttributes, name: String, cursor: bool) {
        // The name of its .desktop file, where the desktop takes the icon from.
        let attrs = attrs.with_name("pixelswitch", "");
        let opened = event_loop.create_window(attrs).context(tr("no se puede abrir la ventana", "cannot open the window")).and_then(|w| {
            w.set_cursor_visible(cursor);
            Output::start(&self.instance, self.gpu.clone(), self.stage.clone(), Arc::new(w), name.clone())
        });
        match opened {
            Ok(o) => {
                self.windows.insert(name, o);
            }
            Err(e) => error!("salida {name}: {e:#}"),
        }
    }
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.arrange(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, wake: Wake) {
        match wake {
            Wake::Outputs(wanted) => {
                self.wanted = wanted;
                self.arrange(event_loop);
            }
            Wake::Quit => event_loop.exit(),
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::Resized(size) => {
                if let Some(o) = self.windows.values().find(|o| o.window.id() == id) {
                    o.resized(size.width, size.height);
                }
            }
            // By hand (Alt+F4): with the interface closed there is no other way at hand.
            WindowEvent::CloseRequested => {
                if let Some(name) = self.windows.iter().find(|(_, o)| o.window.id() == id).map(|(n, _)| n.clone()) {
                    let test = self.test.len();
                    self.test.retain(|b| window_name(*b) != name);
                    if self.test.len() != test {
                        self.windows.remove(&name);
                    } else {
                        info!("salida {name}: cerrada en su monitor");
                        let _ = self.engine.send(Msg::Closed(name));
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.look.elapsed() >= LOOK {
            self.look = Instant::now();
            self.arrange(event_loop);
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.look + LOOK));
    }
}

/// The engine, until it is turned off or fails. The process ends here, and at once: on
/// ending in the usual way, NVIDIA's decoder waits for a thread of its own that is no
/// longer there, and an engine that never ends is neither off nor started again.
pub fn run(args: Args) -> ! {
    let code = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(args))) {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            eprintln!("Error: {e:?}");
            1
        }
        Err(_) => 101,
    };
    // SAFETY: nothing is left to do: the settings are saved, and output is not kept waiting.
    unsafe { libc::_exit(code) }
}

fn work(args: Args) -> anyhow::Result<()> {
    log::start(args.registro);
    ndi::prepare();
    gstreamer::init()?;
    let path = args.config.map_or_else(show::default_path, Ok)?;
    let mut show = show::Show::load(&path)?;
    let (tx, rx) = channel();
    let control = Control::start(args.escuchar, &show.remote, tx.clone())?;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let gpu = Arc::new(Gpu::new(&instance, args.gpu.as_deref())?);
    let stage = Arc::new(Stage::default());

    let event_loop = if args.sin_salidas {
        None
    } else {
        EventLoop::<Wake>::with_user_event().build().inspect_err(|e| warn!("sin escritorio Wayland no hay salidas a monitores: {e}")).ok()
    };
    let Some(event_loop) = event_loop else {
        Engine::new(gpu, stage, show, path, control, Box::new(|_| {})).run(&rx);
        return Ok(());
    };
    for bus in &args.ventana {
        show.outputs.insert(window_name(*bus), *bus);
    }
    let proxy = event_loop.create_proxy();
    let engine = {
        let (gpu, stage) = (gpu.clone(), stage.clone());
        std::thread::spawn(move || {
            // However it ends, a crash included: windows without an engine are of no use.
            struct End(EventLoopProxy<Wake>);
            impl Drop for End {
                fn drop(&mut self) {
                    let _ = self.0.send_event(Wake::Quit);
                }
            }
            let _end = End(proxy.clone());
            Engine::new(gpu, stage, show, path, control, Box::new(move |o| drop(proxy.send_event(Wake::Outputs(o))))).run(&rx);
        })
    };
    let mut app = App { instance, gpu, stage, engine: tx.clone(), wanted: BTreeMap::new(), windows: HashMap::new(), monitors: Vec::new(), look: Instant::now(), test: args.ventana };
    event_loop.run_app(&mut app)?;
    let _ = tx.send(Msg::Quit);
    // Its windows first: they draw with what is about to go.
    app.windows.clear();
    engine.join().map_err(|_| anyhow::anyhow!(tr("el motor ha fallado", "the engine has failed")))
}
