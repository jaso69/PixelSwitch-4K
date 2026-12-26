//! Pictures brought back from the GPU without the engine waiting for them: a few buffers
//! that go to another thread full and come back empty.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use crate::gpu::Gpu;
use crate::input::lock;

/// Frames on their way at the same time.
const BUFFERS: usize = 4;

/// The engine's end.
pub struct Ring {
    free: Receiver<wgpu::Buffer>,
    /// None once mapped and handed over.
    copied: Option<wgpu::Buffer>,
    full: Arc<Mutex<Sender<wgpu::Buffer>>>,
}

/// The other thread's. Without more to come from `full`, it is over.
pub struct Far {
    pub full: Receiver<wgpu::Buffer>,
    free: Sender<wgpu::Buffer>,
}

impl Far {
    /// What there is in it, and lets it go. None: it cannot be read.
    pub fn read<T>(&self, buffer: wgpu::Buffer, take: impl FnOnce(&[u8]) -> T) -> Option<T> {
        let taken = buffer.get_mapped_range(..).ok().map(|d| take(&d));
        self.give_back(buffer);
        taken
    }

    pub fn give_back(&self, buffer: wgpu::Buffer) {
        buffer.unmap();
        let _ = self.free.send(buffer);
    }
}

/// Bytes per row in a buffer: wgpu wants a multiple of 256.
pub fn stride(width: u32) -> u32 {
    (width * 4).next_multiple_of(256)
}

/// For pictures of that size, of 4 bytes per pixel.
pub fn ring(gpu: &Gpu, width: u32, height: u32) -> (Ring, Far) {
    let (free_tx, free) = channel();
    let (full, full_rx) = channel();
    for _ in 0..BUFFERS {
        let _ = free_tx.send(gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: stride(width) as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        }));
    }
    (Ring { free, copied: None, full: Arc::new(Mutex::new(full)) }, Far { full: full_rx, free: free_tx })
}

impl Ring {
    /// Without a free buffer, this frame does not go.
    pub fn copy(&mut self, enc: &mut wgpu::CommandEncoder, picture: &wgpu::Texture) {
        let Ok(buffer) = self.free.try_recv() else { return };
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride(picture.width())), rows_per_image: None };
        enc.copy_texture_to_buffer(picture.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buffer, layout }, picture.size());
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
