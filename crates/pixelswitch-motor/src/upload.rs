//! Pictures on their way to the GPU, through the computer's ordinary memory.
//!
//! wgpu would write them straight into the card's, through a window that all programs
//! share and that the NVIDIA driver sometimes leaves at 8 MB/s: a single 1080p input was
//! then enough to bring the mixer down to 2 frames per second.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;

use crate::gpu::Gpu;

/// Pictures of an input at once: being filled, waiting for the engine, and on the GPU.
const MOST: usize = 6;

struct Chunk {
    buffer: wgpu::Buffer,
    /// Its memory, for as long as `buffer` lives.
    memory: *mut u8,
    size: usize,
    busy: AtomicBool,
}

// SAFETY: the memory belongs to the chunk and only who has made it busy touches it.
unsafe impl Send for Chunk {}
unsafe impl Sync for Chunk {}

/// The ones of an input. They are used again and again.
#[derive(Default)]
pub struct Uploads(Vec<Arc<Chunk>>);

/// A chunk in use: free again when it is dropped.
struct Lease(Arc<Chunk>);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::Release);
    }
}

/// A plane of a picture, where it is and what it is like.
pub struct Plane<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    /// Bytes of each line that are picture.
    pub line: usize,
    pub rows: usize,
}

/// A picture in memory that the GPU can read.
pub struct Load {
    lease: Lease,
    /// Where each plane begins, and its bytes per row.
    planes: Vec<(u64, u32)>,
}

pub enum Put {
    Done(Load),
    /// All in use: the GPU is behind.
    Full,
    /// Not with this GPU or driver, or it is not a picture that can be copied.
    Never,
}

impl Uploads {
    /// Copies a picture. It takes milliseconds: never in the engine's thread.
    pub fn put(&mut self, gpu: &Gpu, planes: &[Plane]) -> Put {
        let mut size = 0;
        let mut places = Vec::with_capacity(planes.len());
        for p in planes {
            if p.rows == 0 || p.stride < p.line || p.data.len() < p.stride * (p.rows - 1) + p.line {
                return Put::Never;
            }
            let row = p.line.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
            places.push((size as u64, row as u32));
            size += row * p.rows;
        }
        // Those of another size go; the GPU keeps what it is still reading.
        self.0.retain(|c| c.size == size);
        let free = self.0.iter().find(|c| !c.busy.load(Ordering::Acquire)).cloned();
        let chunk = match free {
            Some(c) => c,
            None if self.0.len() < MOST => match Chunk::new(gpu, size) {
                Some(c) => {
                    let c = Arc::new(c);
                    self.0.push(c.clone());
                    c
                }
                None => return Put::Never,
            },
            None => return Put::Full,
        };
        chunk.busy.store(true, Ordering::Release);
        // SAFETY: `size` bytes, mapped while the buffer lives, that nobody else is using:
        // chunks are only taken here, through `&mut self`.
        let to = unsafe { std::slice::from_raw_parts_mut(chunk.memory, size) };
        for (p, (start, row)) in planes.iter().zip(&places) {
            let to = &mut to[*start as usize..][..*row as usize * p.rows];
            for (to, from) in to.chunks_exact_mut(*row as usize).zip(p.data.chunks(p.stride)) {
                to[..p.line].copy_from_slice(&from[..p.line]);
            }
        }
        Put::Done(Load { lease: Lease(chunk), planes: places })
    }
}

impl Load {
    /// Leaves in `enc` the copy to a texture for each plane.
    pub fn copy(self, enc: &mut wgpu::CommandEncoder, textures: &[wgpu::Texture]) {
        for (texture, (offset, row)) in textures.iter().zip(&self.planes) {
            let layout = wgpu::TexelCopyBufferLayout { offset: *offset, bytes_per_row: Some(*row), rows_per_image: None };
            enc.copy_buffer_to_texture(wgpu::TexelCopyBufferInfo { buffer: &self.lease.0.buffer, layout }, texture.as_image_copy(), texture.size());
        }
        let lease = self.lease;
        enc.on_submitted_work_done(move || drop(lease));
    }
}

impl Chunk {
    /// None: not with this GPU or driver.
    fn new(gpu: &Gpu, size: usize) -> Option<Chunk> {
        use vk::MemoryPropertyFlags as P;
        // SAFETY: the handles are this device's own, and whatever fails undoes the rest.
        unsafe {
            let hal = gpu.device.as_hal::<wgpu::hal::api::Vulkan>()?;
            let device = hal.raw_device();
            let raw = device.create_buffer(&vk::BufferCreateInfo::default().size(size as u64).usage(vk::BufferUsageFlags::TRANSFER_SRC), None).ok()?;
            let needs = device.get_buffer_memory_requirements(raw);
            let types = hal.shared_instance().raw_instance().get_physical_device_memory_properties(hal.raw_physical_device());
            let find = |flags: P| types.memory_types_as_slice().iter().enumerate().position(|(i, t)| needs.memory_type_bits & (1 << i) != 0 && t.property_flags.contains(flags));
            // Cached memory is always the computer's.
            let kind = find(P::HOST_VISIBLE | P::HOST_COHERENT | P::HOST_CACHED);
            let memory = kind.and_then(|k| device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(k as u32), None).ok());
            let Some(memory) = memory else {
                device.destroy_buffer(raw, None);
                return None;
            };
            let there = device.bind_buffer_memory(raw, memory, 0).and_then(|()| device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()));
            let Ok(there) = there else {
                device.destroy_buffer(raw, None);
                device.free_memory(memory, None);
                return None;
            };
            std::ptr::write_bytes(there.cast::<u8>(), 0, size);
            let own = wgpu::hal::vulkan::Buffer::from_raw_managed(raw, memory, 0, needs.size);
            drop(hal);
            let desc = wgpu::BufferDescriptor { label: None, size: size as u64, usage: wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false };
            let buffer = gpu.device.create_buffer_from_hal::<wgpu::hal::api::Vulkan>(own, &desc);
            Some(Chunk { buffer, memory: there.cast(), size, busy: AtomicBool::new(false) })
        }
    }
}
