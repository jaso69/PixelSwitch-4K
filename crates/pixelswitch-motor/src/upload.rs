//! Pictures on their way to the GPU, through the computer's ordinary memory.
//!
//! wgpu would write them straight into the card's, through a window that all programs
//! share and that the NVIDIA driver sometimes leaves at 8 MB/s: a single 1080p input was
//! then enough to bring the mixer down to 2 frames per second.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;

use crate::gpu::Gpu;

/// Copies on their way at once, for each input.
const MOST: usize = 6;

struct Chunk {
    buffer: wgpu::Buffer,
    /// Its memory, for as long as `buffer` lives.
    memory: *mut u8,
    size: usize,
    busy: Arc<AtomicBool>,
}

// SAFETY: the memory belongs to the chunk and is only written through `&mut`.
unsafe impl Send for Chunk {}

/// The ones of an input. They are used again and again.
#[derive(Default)]
pub struct Uploads(Vec<Chunk>);

impl Uploads {
    /// Leaves in `enc` the copy of `data` to `texture`. False: it could not be.
    pub fn put(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, texture: &wgpu::Texture, data: &[u8], stride: usize) -> bool {
        let Some(texel) = texture.format().block_copy_size(None) else { return false };
        let (line, rows) = ((texture.width() * texel) as usize, texture.height() as usize);
        let row = line.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
        let size = row * rows;
        if stride < line || data.len() < stride * (rows - 1) + line {
            return false;
        }
        self.0.retain(|c| c.size >= size || c.busy.load(Ordering::Acquire));
        let free = |c: &Chunk| c.size >= size && !c.busy.load(Ordering::Acquire);
        let n = match self.0.iter().position(free) {
            Some(n) => n,
            None if self.0.len() < MOST => match Chunk::new(gpu, size) {
                Some(c) => {
                    self.0.push(c);
                    self.0.len() - 1
                }
                None => return false,
            },
            None => return false,
        };
        let chunk = &mut self.0[n];
        // SAFETY: `size` bytes, mapped while the buffer lives, that the GPU is not reading.
        let to = unsafe { std::slice::from_raw_parts_mut(chunk.memory, size) };
        for (to, from) in to.chunks_exact_mut(row).zip(data.chunks(stride)) {
            to[..line].copy_from_slice(&from[..line]);
        }
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row as u32), rows_per_image: None };
        enc.copy_buffer_to_texture(wgpu::TexelCopyBufferInfo { buffer: &chunk.buffer, layout }, texture.as_image_copy(), texture.size());
        chunk.busy.store(true, Ordering::Release);
        let busy = chunk.busy.clone();
        enc.on_submitted_work_done(move || busy.store(false, Ordering::Release));
        true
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
            Some(Chunk { buffer, memory: there.cast(), size, busy: Arc::default() })
        }
    }
}
