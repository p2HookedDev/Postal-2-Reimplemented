use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

const SLOTS: usize = 3;
const FREE: u8 = 0;
const WAITING: u8 = 1;
const MAPPED: u8 = 2;

struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    copy: u64,
    copied: Instant,
}

/// Mappable copies of one GPU buffer, so reading a frame's copy never stalls the frames after it.
pub(crate) struct ReadbackRing {
    slots: [Slot; SLOTS],
    writing: Option<usize>,
    copies: u64,
}

impl ReadbackRing {
    pub(crate) fn new(device: &wgpu::Device, label: &'static str, bytes: u64) -> Self {
        let slot = || Slot {
            buffer: device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false }),
            state: Arc::default(),
            copy: 0,
            copied: Instant::now(),
        };
        Self { slots: std::array::from_fn(|_| slot()), writing: None, copies: 0 }
    }

    /// The copies made so far; the newest copy's number.
    pub(crate) fn copies(&self) -> u64 {
        self.copies
    }

    fn free(&self) -> Option<usize> {
        self.slots.iter().position(|slot| slot.state.load(Ordering::Acquire) == FREE)
    }

    pub(crate) fn has_free(&self) -> bool {
        self.free().is_some()
    }

    pub(crate) fn copy_in(&mut self, encoder: &mut wgpu::CommandEncoder, source: &wgpu::Buffer, bytes: u64) {
        if self.writing.is_some() {
            return;
        }
        let Some(index) = self.free() else { return };
        self.copies += 1;
        let slot = &mut self.slots[index];
        encoder.copy_buffer_to_buffer(source, 0, &slot.buffer, 0, bytes);
        (slot.copy, slot.copied) = (self.copies, Instant::now());
        slot.state.store(WAITING, Ordering::Release);
        self.writing = Some(index);
    }

    /// Runs after the frame's commands are submitted, so the map waits on this frame's copy.
    pub(crate) fn map_written(&mut self) {
        let Some(index) = self.writing.take() else { return };
        let slot = &self.slots[index];
        if slot.state.load(Ordering::Acquire) != WAITING {
            return;
        }
        let state = slot.state.clone();
        slot.buffer.map_async(wgpu::MapMode::Read, .., move |result| state.store(if result.is_ok() { MAPPED } else { FREE }, Ordering::Release));
    }

    pub(crate) fn drain(&self, mut read: impl FnMut(&[u8], u64, Instant) -> ControlFlow<()>) {
        let mut order: [usize; SLOTS] = std::array::from_fn(|index| index);
        order.sort_unstable_by_key(|&index| std::cmp::Reverse(self.slots[index].copy));
        let mut reading = true;
        for slot in order.iter().map(|&index| &self.slots[index]).filter(|slot| slot.state.load(Ordering::Acquire) == MAPPED) {
            if reading && let Ok(view) = slot.buffer.get_mapped_range(..) {
                reading = read(&view, slot.copy, slot.copied).is_continue();
            }
            slot.buffer.unmap();
            slot.state.store(FREE, Ordering::Release);
        }
    }
}
