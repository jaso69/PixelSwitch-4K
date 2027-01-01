//! The outputs: a thread for each one shows its bus on its monitor, at the monitor's
//! pace, so that none holds up the others or the mix.

use pixelswitch_proto::idioma::tr;
use pixelswitch_proto::t;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::Context;
use tracing::{info, warn};
use winit::window::Window;

use crate::gpu::{Gpu, Quad, fit, WHOLE};
use crate::input::lock;

/// What each output has to show, left by the engine on every frame.
#[derive(Default)]
pub struct Stage {
    state: Mutex<Shown>,
    wake: Condvar,
}

#[derive(Default)]
struct Shown {
    frame: u64,
    aspect: f64,
    pictures: HashMap<String, wgpu::BindGroup>,
}

impl Stage {
    pub fn show(&self, aspect: f64, pictures: HashMap<String, wgpu::BindGroup>) {
        let mut s = lock(&self.state);
        s.frame += 1;
        s.aspect = aspect;
        s.pictures = pictures;
        self.wake.notify_all();
    }

    /// Waits for a frame other than `seen`; None after a while without any.
    fn next(&self, seen: u64, name: &str) -> Option<(u64, f64, Option<wgpu::BindGroup>)> {
        let guard = lock(&self.state);
        let (s, _) = self.wake.wait_timeout_while(guard, Duration::from_millis(200), |s| s.frame == seen).unwrap_or_else(|p| p.into_inner());
        (s.frame != seen).then(|| (s.frame, s.aspect, s.pictures.get(name).cloned()))
    }
}

pub struct Output {
    pub window: Arc<Window>,
    size: Arc<[AtomicU32; 2]>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Output {
    pub fn start(instance: &wgpu::Instance, gpu: Arc<Gpu>, stage: Arc<Stage>, window: Arc<Window>, name: String) -> anyhow::Result<Output> {
        let surface = instance.create_surface(window.clone())?;
        let caps = surface.get_capabilities(&gpu.adapter);
        // Not sRGB: the values of the video go to the monitor as they are.
        let format = caps.formats.iter().copied().find(|f| !f.is_srgb()).or(caps.formats.first().copied()).with_context(|| t!("la GPU «{}» no puede mostrar en esta pantalla", "the GPU “{}” cannot draw on this screen", gpu.name))?;
        let first = window.inner_size();
        let size = Arc::new([AtomicU32::new(first.width.max(1)), AtomicU32::new(first.height.max(1))]);
        let mut config = surface.get_default_config(&gpu.adapter, first.width.max(1), first.height.max(1)).context(tr("pantalla sin configuración", "screen with no configuration"))?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        config.desired_maximum_frame_latency = 1;
        gpu.configure(&surface, &config);
        info!("salida {name}: {}x{}, {format:?}", first.width, first.height);
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (window, size, stop) = (window.clone(), size.clone(), stop.clone());
            std::thread::spawn(move || run(&gpu, &stage, &window, &surface, config, &size, &stop, &name))
        };
        Ok(Output { window, size, stop, thread: Some(thread) })
    }

    pub fn resized(&self, width: u32, height: u32) {
        self.size[0].store(width.max(1), Ordering::Relaxed);
        self.size[1].store(height.max(1), Ordering::Relaxed);
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run(gpu: &Gpu, stage: &Stage, window: &Window, surface: &wgpu::Surface, mut config: wgpu::SurfaceConfiguration, size: &[AtomicU32; 2], stop: &AtomicBool, name: &str) {
    let mut seen = 0;
    while !stop.load(Ordering::Relaxed) {
        // Waited for before taking the newest frame, not after: it is the latest one
        // that goes on screen.
        let now = (size[0].load(Ordering::Relaxed), size[1].load(Ordering::Relaxed));
        if now != (config.width, config.height) {
            (config.width, config.height) = now;
            gpu.configure(surface, &config);
        }
        let (frame, stale) = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => (f, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => (f, true),
            other => {
                if !matches!(other, wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded) {
                    warn!("salida {name}: {other:?}");
                    gpu.configure(surface, &config);
                }
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
        };
        let (aspect, picture) = loop {
            if let Some((n, aspect, picture)) = stage.next(seen, name) {
                seen = n;
                break (aspect, picture);
            }
            if stop.load(Ordering::Relaxed) {
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let quad = picture.as_ref().map(|p| Quad { rect: [0.0, 0.0, 1.0, 1.0], color: [1.0; 4], picture: Some(p), part: WHOLE, key: None });
        let area = fit(aspect.max(0.1), config.width as f64, config.height as f64);
        gpu.paint(&mut enc, &view, config.format, Some(area), quad.as_slice());
        gpu.submit(enc);
        window.pre_present_notify();
        gpu.queue.present(frame);
        if stale {
            gpu.configure(surface, &config);
        }
    }
}
