use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::render::storage::ShaderBuffer;

pub(crate) struct SlotBuffer<T> {
    handle: Handle<ShaderBuffer>,
    records: Vec<T>,
    free: Vec<u32>,
    used: u32,
    dirty: bool,
}

impl<T: bytemuck::NoUninit + Default + PartialEq> SlotBuffer<T> {
    pub(crate) fn new(handle: Handle<ShaderBuffer>, slots: usize) -> Self {
        Self { handle, records: vec![T::default(); slots], free: Vec::new(), used: 0, dirty: true }
    }

    pub(crate) fn take(&mut self) -> u32 {
        self.free.pop().unwrap_or_else(|| {
            self.used += 1;
            if self.used as usize > self.records.len() {
                self.records.resize((self.records.len() * 2).max(self.used as usize), T::default());
                self.dirty = true;
            }
            self.used - 1
        })
    }

    pub(crate) fn free(&mut self, slot: u32) {
        self.free.push(slot);
    }

    pub(crate) fn set(&mut self, slot: u32, record: T) {
        if let Some(held) = self.records.get_mut(slot as usize)
            && *held != record
        {
            *held = record;
            self.dirty = true;
        }
    }

    pub(crate) fn upload(&mut self, buffers: &mut Assets<ShaderBuffer>) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let id = self.handle.id();
        if !buffers.contains(id) {
            if let Err(error) = buffers.insert(id, ShaderBuffer::new(self.records.clone(), RenderAssetUsages::default())) {
                bevy::log::error!("slot buffer: {error}");
            }
        } else if let Some(mut buffer) = buffers.get_mut(id) {
            buffer.clear();
            buffer.extend_from_slice(&self.records);
        }
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/gpu/slot_buffer.rs"]
mod tests;

#[cfg(test)]
include!("../../../p2-tests/unit/p2-render/gpu/slot_buffer/support.rs");
