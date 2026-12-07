use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use bevy::app::{App, Plugin};
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::render::render_resource::CommandEncoderDescriptor;
use bevy::render::renderer::{PendingCommandBuffers, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue};
use bevy::render::{Render, RenderApp, RenderSystems};

const LABEL: &str = "whole frame timestamps";
const TIMESTAMPS: u32 = 2;
const STAMPS_BYTES: u64 = TIMESTAMPS as u64 * 8;
const SLOTS: usize = 3;
const FREE: u8 = 0;
const WAITING: u8 = 1;
const MAPPED: u8 = 2;

#[derive(Clone, Copy, Default)]
pub struct GpuFrameTimes {
    pub milliseconds: f64,
    pub frames: u32,
}

#[derive(Resource, Clone, Default)]
pub struct GpuFrameClock(Arc<Mutex<GpuFrameTimes>>);

impl GpuFrameClock {
    pub fn take(&self) -> GpuFrameTimes {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn add(&self, milliseconds: f64) {
        let mut times = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        times.milliseconds += milliseconds;
        times.frames += 1;
    }
}

struct ReadSlot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
}

#[derive(Resource)]
struct FrameTimer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    slots: [ReadSlot; SLOTS],
    writing: Option<usize>,
    tick_milliseconds: f64,
}

impl FrameTimer {
    fn new(device: &RenderDevice, queue: &RenderQueue) -> Self {
        let device = device.wgpu_device();
        let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(LABEL), size: STAMPS_BYTES, usage, mapped_at_creation: false });
        Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some(LABEL), ty: wgpu::QueryType::Timestamp, count: TIMESTAMPS }),
            resolve: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            slots: std::array::from_fn(|_| ReadSlot { buffer: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ), state: Arc::default() }),
            writing: None,
            tick_milliseconds: f64::from(queue.get_timestamp_period()) / 1e6,
        }
    }

    fn stamp(&self, encoder: &mut wgpu::CommandEncoder, index: u32) {
        let writes = wgpu::ComputePassTimestampWrites { query_set: &self.queries, beginning_of_pass_write_index: Some(index), end_of_pass_write_index: None };
        encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(LABEL), timestamp_writes: Some(writes) });
    }
}

pub struct FrameTimerPlugin;

impl Plugin for FrameTimerPlugin {
    fn build(&self, app: &mut App) {
        let clock = GpuFrameClock::default();
        app.insert_resource(clock.clone());
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .insert_resource(clock)
            .add_systems(Render, (read_finished, stamp_start).chain().in_set(RenderSystems::PrepareResources))
            .add_systems(RenderGraph, (stamp_end.after(RenderGraphSystems::Render).before(RenderGraphSystems::Submit), map_written.in_set(RenderGraphSystems::Finish)));
    }

    fn finish(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        let world = render.world();
        let (Some(device), Some(queue)) = (world.get_resource::<RenderDevice>(), world.get_resource::<RenderQueue>()) else { return };
        if device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            let timer = FrameTimer::new(device, queue);
            render.insert_resource(timer);
        }
    }
}

fn read_finished(timer: Option<Res<FrameTimer>>, clock: Res<GpuFrameClock>) {
    let Some(timer) = timer else { return };
    for slot in timer.slots.iter().filter(|slot| slot.state.load(Ordering::Acquire) == MAPPED) {
        let ticks = slot.buffer.get_mapped_range(..).ok().and_then(|view| match view.as_chunks::<8>().0 {
            [start, end] => u64::from_le_bytes(*end).checked_sub(u64::from_le_bytes(*start)),
            _ => None,
        });
        if let Some(ticks) = ticks.filter(|&ticks| ticks > 0) {
            clock.add(ticks as f64 * timer.tick_milliseconds);
        }
        slot.buffer.unmap();
        slot.state.store(FREE, Ordering::Release);
    }
}

fn stamp_start(timer: Option<ResMut<FrameTimer>>, device: Res<RenderDevice>, mut pending: ResMut<PendingCommandBuffers>) {
    let Some(mut timer) = timer else { return };
    timer.writing = timer.slots.iter().position(|slot| slot.state.load(Ordering::Acquire) == FREE);
    if timer.writing.is_some() {
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor { label: Some(LABEL) });
        timer.stamp(&mut encoder, 0);
        pending.push_encoder(encoder, LABEL);
    }
}

fn stamp_end(timer: Option<Res<FrameTimer>>, device: Res<RenderDevice>, mut pending: ResMut<PendingCommandBuffers>) {
    let Some(timer) = timer else { return };
    let Some(slot) = timer.writing.map(|index| &timer.slots[index]) else { return };
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor { label: Some(LABEL) });
    timer.stamp(&mut encoder, 1);
    encoder.resolve_query_set(&timer.queries, 0..TIMESTAMPS, &timer.resolve, 0);
    encoder.copy_buffer_to_buffer(&timer.resolve, 0, &slot.buffer, 0, STAMPS_BYTES);
    slot.state.store(WAITING, Ordering::Release);
    pending.push_encoder(encoder, LABEL);
}

fn map_written(timer: Option<ResMut<FrameTimer>>) {
    let Some(mut timer) = timer else { return };
    let Some(index) = timer.writing.take() else { return };
    let slot = &timer.slots[index];
    if slot.state.load(Ordering::Acquire) != WAITING {
        return;
    }
    let state = slot.state.clone();
    slot.buffer.map_async(wgpu::MapMode::Read, .., move |result| state.store(if result.is_ok() { MAPPED } else { FREE }, Ordering::Release));
}
