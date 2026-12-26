//! The program's picture, frame by frame, for whoever compresses it. The GPU itself turns
//! it into what the encoders take (NV12), which is less than half to bring back from it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gstreamer as gst;
use gstreamer_video as gst_video;
use pixelswitch_proto::Format;

use crate::gpu::{Gpu, Planes, Target};
use crate::input::lock;

const BUFFERS: usize = 5;
/// Frames waiting for someone who does not take them.
const WAITING: usize = 6;

/// A frame and when it was due.
pub type Shot = (Instant, gst::Buffer);

/// Each with the frames it has missed.
#[derive(Default)]
struct Viewers(Mutex<Vec<(SyncSender<Shot>, Arc<AtomicU64>)>>);

/// To get the frames, while there is a film.
#[derive(Clone)]
pub struct Reel(Arc<Viewers>);

impl Reel {
    /// The frames, and how many have been missed.
    pub fn open(&self) -> (Receiver<Shot>, Arc<AtomicU64>) {
        let (tx, rx) = sync_channel(WAITING);
        let missed = Arc::new(AtomicU64::new(0));
        lock(&self.0.0).push((tx, missed.clone()));
        (rx, missed)
    }
}

pub struct Film {
    planes: Planes,
    free: Receiver<wgpu::Buffer>,
    copied: Option<(wgpu::Buffer, Instant)>,
    full: Arc<Mutex<Sender<(wgpu::Buffer, Instant)>>>,
    viewers: Arc<Viewers>,
}

fn stride(width: u32) -> u32 {
    width.next_multiple_of(256)
}

impl Film {
    pub fn start(gpu: &Gpu, program: &Target, format: Format) -> Film {
        let (free_tx, free) = channel();
        let (full, full_rx) = channel::<(wgpu::Buffer, Instant)>();
        let Format { width, height, .. } = format;
        let row = stride(width);
        for _ in 0..BUFFERS {
            let _ = free_tx.send(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: row as u64 * height as u64 * 3 / 2,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }));
        }
        let viewers = Arc::new(Viewers::default());
        let all = viewers.clone();
        std::thread::spawn(move || {
            while let Ok((b, at)) = full_rx.recv() {
                let data = b.get_mapped_range(..).map(|d| d.to_vec());
                b.unmap();
                let _ = free_tx.send(b);
                let Ok(data) = data else { continue };
                let mut frame = gst::Buffer::from_mut_slice(data);
                if let Some(f) = frame.get_mut() {
                    let (offsets, strides) = ([0, row as usize * height as usize], [row as i32; 2]);
                    if gst_video::VideoMeta::add_full(f, gst_video::VideoFrameFlags::empty(), gst_video::VideoFormat::Nv12, width, height, &offsets, &strides).is_err() {
                        continue;
                    }
                }
                lock(&all.0).retain(|(v, missed)| match v.try_send((at, frame.clone())) {
                    Ok(()) => true,
                    Err(TrySendError::Full(_)) => {
                        missed.fetch_add(1, Ordering::Relaxed);
                        true
                    }
                    Err(TrySendError::Disconnected(_)) => false,
                });
            }
        });
        Film { planes: gpu.planes(program), free, copied: None, full: Arc::new(Mutex::new(full)), viewers }
    }

    pub fn reel(&self) -> Reel {
        Reel(self.viewers.clone())
    }

    pub fn copy(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, at: Instant) {
        let Ok(buffer) = self.free.try_recv() else {
            for (_, missed) in lock(&self.viewers.0).iter() {
                missed.fetch_add(1, Ordering::Relaxed);
            }
            return;
        };
        self.planes.draw(gpu, enc);
        let row = stride(self.planes.luma.width());
        for (plane, offset) in [(&self.planes.luma, 0), (&self.planes.chroma, row as u64 * self.planes.luma.height() as u64)] {
            let layout = wgpu::TexelCopyBufferLayout { offset, bytes_per_row: Some(row), rows_per_image: None };
            enc.copy_texture_to_buffer(plane.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buffer, layout }, plane.size());
        }
        self.copied = Some((buffer, at));
    }

    /// After handing the copy to the GPU.
    pub fn submitted(&mut self) {
        let Some((buffer, at)) = self.copied.take() else { return };
        let (full, mapped) = (self.full.clone(), buffer.clone());
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            if r.is_ok() {
                let _ = lock(&full).send((mapped, at));
            }
        });
    }
}
