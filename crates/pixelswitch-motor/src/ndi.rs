//! NDI, if its library is on the computer: it is proprietary and does not come with the
//! mixer. Here, which sources there are and the sending of buses; receiving is one more
//! kind of input.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use pixelswitch_proto::{Bus, Format};
use tracing::{info, warn};

use crate::gpu::{Gpu, Target};
use crate::input::{Running, lock};
use crate::sound::{self, Tap};

const LIBRARY: &str = "libndi.so.6";
const PLACE: &str = "NDI_RUNTIME_DIR_V6";
/// Frames of an output on their way at the same time.
const BUFFERS: usize = 4;

/// Where the SDK leaves the library when it is unpacked and not installed.
fn unpacked() -> Option<PathBuf> {
    let folder = PathBuf::from(format!("NDI SDK for Linux/lib/{}-linux-gnu", std::env::consts::ARCH));
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let places = [home.as_ref().map(|h| h.join("ndi")), home, Some("/opt/ndi".into()), Some("/opt".into())];
    places.into_iter().flatten().map(|p| p.join(&folder)).find(|p| p.join(LIBRARY).exists())
}

/// Call first of all, before there are other threads.
pub fn prepare() {
    let system = ["/usr/local/lib", "/usr/lib", "/usr/lib64", "/usr/lib/x86_64-linux-gnu"].iter().any(|d| PathBuf::from(d).join(LIBRARY).exists());
    if std::env::var_os(PLACE).is_none() && !system && let Some(dir) = unpacked() {
        // SAFETY: there is only this thread yet.
        unsafe { std::env::set_var(PLACE, dir) };
    }
}

/// Looks for sources on the network, all the time.
pub struct Finder(gst::DeviceProvider);

impl Finder {
    /// None: there is no NDI on this computer.
    pub fn start() -> Option<Finder> {
        if let Err(e) = gstndi::plugin_register_static() {
            warn!("NDI: {e}");
            return None;
        }
        let provider = gst::DeviceProviderFactory::by_name("ndideviceprovider")?;
        match provider.start() {
            Ok(()) => {
                info!("NDI disponible");
                Some(Finder(provider))
            }
            Err(_) => {
                info!("sin NDI: no está su librería ({LIBRARY}), o le falta libavahi-client");
                None
            }
        }
    }

    pub fn sources(&self) -> Vec<String> {
        let mut all: Vec<String> = self.0.devices().iter().map(|d| d.display_name().to_string()).collect();
        all.sort();
        all.dedup();
        all
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// How the others see it, after the name of the computer.
fn name(bus: Bus) -> String {
    match bus {
        Bus::Program => "PixelSwitch Programa".into(),
        Bus::Preview => "PixelSwitch Previo".into(),
        Bus::Multiview => "PixelSwitch Multiview".into(),
        Bus::Aux(n) => format!("PixelSwitch AUX {n}"),
        Bus::Input(n) => format!("PixelSwitch Entrada {n}"),
        Bus::Black => "PixelSwitch Negro".into(),
    }
}

/// A bus being sent. The engine copies its picture to a buffer; a thread of its own takes
/// it from there, so that a slow network never holds up the mix.
pub struct Outgoing {
    pub bus: Bus,
    free: Receiver<wgpu::Buffer>,
    /// None once mapped and handed over.
    copied: Option<wgpu::Buffer>,
    full: Arc<Mutex<Sender<wgpu::Buffer>>>,
}

impl Outgoing {
    pub fn start(gpu: &Gpu, bus: Bus, format: Format, tap: Tap) -> Outgoing {
        let (free_tx, free) = channel();
        let (full, full_rx) = channel();
        for _ in 0..BUFFERS {
            let _ = free_tx.send(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: stride(format.width) as u64 * format.height as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }));
        }
        std::thread::spawn(move || send(bus, format, &tap, &full_rx, &free_tx));
        Outgoing { bus, free, copied: None, full: Arc::new(Mutex::new(full)) }
    }

    /// Without a free buffer, this frame is not sent.
    pub fn copy(&mut self, enc: &mut wgpu::CommandEncoder, target: &Target) {
        let Ok(buffer) = self.free.try_recv() else { return };
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride(target.texture.width())), rows_per_image: None };
        enc.copy_texture_to_buffer(target.texture.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buffer, layout }, target.texture.size());
        self.copied = Some(buffer);
    }

    /// After handing the copy to the GPU.
    pub fn submitted(&mut self) {
        let Some(buffer) = self.copied.take() else { return };
        let (full, mapped) = (self.full.clone(), buffer.clone());
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            if r.is_ok() {
                let _ = lock(&full).send(mapped);
            }
        });
    }
}

/// Bytes per row in a buffer: wgpu wants a multiple of 256.
fn stride(width: u32) -> u32 {
    (width * 4).next_multiple_of(256)
}

fn send(bus: Bus, format: Format, tap: &Tap, full: &Receiver<wgpu::Buffer>, free: &Sender<wgpu::Buffer>) {
    let name = name(bus);
    loop {
        match transmit(&name, format, tap, full, free) {
            Ok(()) => return,
            Err(e) => warn!("NDI «{name}»: {e:#}"),
        }
        // What comes meanwhile is let go; without more to come, it is over.
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < until {
            match full.recv_timeout(Duration::from_millis(100)) {
                Ok(b) => {
                    b.unmap();
                    let _ = free.send(b);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
        }
    }
}

/// Ok: the output has been closed.
fn transmit(name: &str, format: Format, tap: &Tap, full: &Receiver<wgpu::Buffer>, free: &Sender<wgpu::Buffer>) -> anyhow::Result<()> {
    let fps = gst::Fraction::new(format.fps.0 as i32, format.fps.1 as i32);
    let info = gst_video::VideoInfo::builder(gst_video::VideoFormat::Rgbx, format.width, format.height).fps(fps).build()?;
    let src = gst_app::AppSrc::builder()
        .caps(&info.to_caps()?)
        .format(gst::Format::Time)
        .is_live(true)
        .do_timestamp(true)
        .max_buffers(2)
        .leaky_type(gst_app::AppLeakyType::Downstream)
        .build();
    let sink = gst::ElementFactory::make("ndisink").property("ndi-name", name).property("sync", false).build()?;
    let pipeline = Running(gst::Pipeline::new());
    // It puts with each picture the sound that goes with it.
    let combiner = gst::ElementFactory::make("ndisinkcombiner").build()?;
    let heard = sound::sender();
    pipeline.0.add_many([src.upcast_ref(), heard.upcast_ref(), &combiner, &sink])?;
    src.link_pads(None, &combiner, Some("video"))?;
    heard.link_pads(None, &combiner, Some("audio"))?;
    combiner.link(&sink)?;
    pipeline.0.set_state(gst::State::Playing).context("no arranca")?;
    info!("NDI: se envía «{name}»");
    let blocks = tap.open();
    // It ends with the pipeline, which then takes nothing more.
    std::thread::spawn(move || {
        while let Ok((_, b)) = blocks.recv() {
            if heard.push_buffer(sound::buffer(&b)).is_err() {
                return;
            }
        }
    });
    let messages = pipeline.0.bus().context("sin bus")?;
    let row = format.width as usize * 4;
    while let Ok(b) = full.recv() {
        let picture = b.get_mapped_range(..).map(|data| {
            let mut tight = Vec::with_capacity(row * format.height as usize);
            for line in data.chunks_exact(stride(format.width) as usize) {
                tight.extend_from_slice(&line[..row]);
            }
            tight
        });
        b.unmap();
        let _ = free.send(b);
        if let Some(m) = messages.pop_filtered(&[gst::MessageType::Error])
            && let gst::MessageView::Error(e) = m.view()
        {
            anyhow::bail!("{}", e.error());
        }
        src.push_buffer(gst::Buffer::from_mut_slice(picture?)).context("no se puede enviar")?;
    }
    Ok(())
}
