use bevy::app::{App, Plugin};
use bevy::asset::Handle;
use bevy::ecs::prelude::{Commands, Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::render::diagnostic::{DiagnosticsRecorder, RecordDiagnostics};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::encase::internal::WriteInto;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor, BufferId, BufferUsages, CachedComputePipelineId,
    ComputePassDescriptor, ComputePipelineDescriptor, PipelineCache, ShaderStages, ShaderType, StorageTextureAccess,
    TextureFormat, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::texture::GpuImage;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use super::kicks::Kick;
use super::drops::GRAVITY;
use super::layer::{ADDS, FILM, LayerFrame, LayerSlot, LayerSource, REACH_WORDS, SIDE, SLOT_SIDE, STEP, TEXEL, TEXELS, WALL};
use crate::gpu::screen_pass::shader_bytes;
use crate::gpu::shaders::{add_libraries, add_shaders};
use crate::gpu::stage_encoder::{Prepared, StageEncoder};

const FILE: &str = "liquid_layer.wesl";
const LABEL: &str = "liquid layer";
const SLOTS_LABEL: &str = "liquid slots";
const ACTIVE_LABEL: &str = "liquid active";
const SOURCES_LABEL: &str = "liquid sources";
const KICKS_LABEL: &str = "liquid kicks";
const LAYER_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
/// Must match `@workgroup_size` in `liquid_layer.wesl`.
const WORKGROUP: u32 = 8;
const DAMPING: f32 = 0.9;
const WATER_BYTES: u64 = 8;
const FLUX_BYTES: u64 = 8;
const FLOOR_BYTES: u64 = 4;
const HELD_BYTES: u64 = 4;
const REACH_BYTES: u64 = 4;

/// Must match `Step` in `liquid_layer.wesl`.
#[derive(ShaderType)]
struct LayerStep {
    seconds: f32,
    film: f32,
    drying: f32,
    pull: f32,
    damping: f32,
    seed: u32,
    elapsed: f32,
    pad: f32,
}

pub struct LayerGpuPlugin;

impl Plugin for LayerGpuPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        crate::gpu::stage_encoder::build(app);
        add_libraries(app);
        add_shaders(app, [FILE]);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app.init_resource::<LayerState>().add_systems(RenderStartup, init_layer).add_systems(Render, step_layer.in_set(RenderSystems::PrepareResources));
    }
}

#[derive(Resource)]
struct LayerPipelines {
    layout: BindGroupLayoutDescriptor,
    entries: Option<[CachedComputePipelineId; 6]>,
}

struct LayerBuffers {
    capacity: u32,
    level: u32,
    water: [Buffer; 2],
    flux: Buffer,
    floors: Buffer,
    held: Buffer,
    step: Buffer,
    slots: Buffer,
    active: Buffer,
    sources: Buffer,
    kicks: Buffer,
    spare_reach: Buffer,
    current: usize,
    frames: u32,
    groups: Option<([BindGroup; 2], [BufferId; 5], TextureViewId)>,
    sent: Sent,
    ran_with: Option<(BufferId, TextureViewId)>,
}

#[derive(Default)]
struct Sent {
    slots: Vec<LayerSlot>,
    active: Vec<u32>,
    sources: Vec<LayerSource>,
    kicks: Vec<Kick>,
}

#[derive(Resource, Default)]
struct LayerState(Option<LayerBuffers>);

fn init_layer(mut commands: Commands) {
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                binding_types::uniform_buffer::<LayerStep>(false),
                binding_types::storage_buffer_read_only_sized(false, None),
                binding_types::storage_buffer_read_only_sized(false, None),
                binding_types::storage_buffer_read_only_sized(false, None),
                binding_types::storage_buffer_read_only_sized(false, None),
                binding_types::storage_buffer_sized(false, None),
                binding_types::storage_buffer_sized(false, None),
                binding_types::storage_buffer_read_only_sized(false, None),
                binding_types::texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
                binding_types::storage_buffer_sized(false, None),
                binding_types::storage_buffer_read_only_sized(false, None),
                binding_types::storage_buffer_sized(false, None),
            ),
        ),
    );
    commands.insert_resource(LayerPipelines { layout, entries: None });
}

fn buffer(device: &RenderDevice, label: &'static str, size: u64, usage: BufferUsages) -> Buffer {
    device.create_buffer(&BufferDescriptor { label: Some(label), size: size.max(16), usage: usage | BufferUsages::COPY_DST, mapped_at_creation: false })
}

fn new_buffers(device: &RenderDevice, capacity: u32, level: u32, frames: u32) -> LayerBuffers {
    let texels = u64::from(capacity) * TEXELS as u64;
    let storage = BufferUsages::STORAGE;
    LayerBuffers {
        capacity,
        level,
        water: [buffer(device, "liquid water a", texels * WATER_BYTES, storage), buffer(device, "liquid water b", texels * WATER_BYTES, storage)],
        flux: buffer(device, "liquid flux", texels * FLUX_BYTES, storage),
        floors: buffer(device, "liquid floors", texels * FLOOR_BYTES, storage),
        held: buffer(device, "liquid held", texels * HELD_BYTES, storage),
        step: buffer(device, "liquid step", LayerStep::min_size().get(), BufferUsages::UNIFORM),
        slots: buffer(device, SLOTS_LABEL, 0, storage),
        active: buffer(device, ACTIVE_LABEL, 0, storage),
        // A bound array must still hold one element, or validation stops the frame.
        sources: buffer(device, SOURCES_LABEL, LayerSource::min_size().get(), storage),
        kicks: buffer(device, KICKS_LABEL, Kick::min_size().get(), storage),
        spare_reach: buffer(device, "liquid reach", u64::from(REACH_WORDS) * REACH_BYTES, storage),
        current: 0,
        frames,
        groups: None,
        sent: Sent::default(),
        ran_with: None,
    }
}

fn fill<T: Clone + PartialEq>(device: &RenderDevice, queue: &RenderQueue, buffer: &mut Buffer, label: &'static str, sent: &mut Vec<T>, now: &[T])
where
    [T]: ShaderType + WriteInto,
{
    if now.is_empty() || sent.as_slice() == now {
        return;
    }
    let bytes = shader_bytes(now);
    if bytes.len() as u64 > buffer.size() {
        *buffer = self::buffer(device, label, (bytes.len() as u64).next_power_of_two(), BufferUsages::STORAGE);
    }
    queue.write_buffer(buffer, 0, &bytes);
    sent.clear();
    sent.extend_from_slice(now);
}

fn source_span(sent: &[LayerSource], now: &[LayerSource]) -> std::ops::Range<usize> {
    let first = sent.iter().zip(now).take_while(|(a, b)| a == b).count();
    let mut end = now.len();
    if sent.len() == end {
        while end > first && sent[end - 1] == now[end - 1] {
            end -= 1;
        }
    }
    first..end
}

fn fill_sources(device: &RenderDevice, queue: &RenderQueue, gpu: &mut Buffer, sent: &mut Vec<LayerSource>, now: &[LayerSource]) {
    let size = size_of_val(now) as u64;
    let span = if size > gpu.size() {
        *gpu = buffer(device, SOURCES_LABEL, size.next_power_of_two(), BufferUsages::STORAGE);
        0..now.len()
    } else {
        source_span(sent, now)
    };
    sent.truncate(now.len());
    if !span.is_empty() {
        let offset = (span.start * size_of::<LayerSource>()) as u64;
        p2_host::frame_stats::add(p2_host::frame_stats::Stat::LiquidSourceBytes, size_of_val(&now[span.clone()]) as u64);
        queue.write_buffer(gpu, offset, bytemuck::cast_slice(&now[span.clone()]));
        if now.len() > sent.len() {
            sent.truncate(span.start);
            sent.extend_from_slice(&now[span]);
        } else {
            sent[span.clone()].copy_from_slice(&now[span]);
        }
    }
}

fn settled(frame: &LayerFrame, sent: &Sent) -> bool {
    frame.steps == 0
        && frame.cleared.is_empty()
        && frame.floors.is_empty()
        && frame.sources.iter().all(|source| source.adds & ADDS == 0)
        && frame.kicks.iter().all(|kick| kick.wave == 0)
        && sent.active == frame.active
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn step_layer(
    frame: Option<Res<LayerFrame>>,
    mut pipelines: ResMut<LayerPipelines>,
    mut state: ResMut<LayerState>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    images: Res<RenderAssets<GpuImage>>,
    storage: Res<RenderAssets<GpuShaderBuffer>>,
    mut stage: ResMut<StageEncoder<Prepared>>,
    recorder: Option<Res<DiagnosticsRecorder>>,
) {
    if pipelines.entries.is_none() {
        let layout = pipelines.layout.clone();
        pipelines.entries = Some(["hold", "pipes", "level", "publish", "kick", "emit"].map(|entry| {
            cache.queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some(format!("liquid layer {entry}").into()),
                layout: vec![layout.clone()],
                shader: LAYER_SHADER,
                entry_point: Some(entry.into()),
                ..Default::default()
            })
        }));
    }
    let Some(frame) = frame.filter(|frame| frame.capacity > 0 && !frame.active.is_empty()) else { return };
    let frames = state.0.as_ref().map_or(0, |buffers| buffers.frames);
    let buffers = match &mut state.0 {
        Some(buffers) if buffers.capacity == frame.capacity && buffers.level == frame.level => buffers,
        stale => stale.insert(new_buffers(&device, frame.capacity, frame.level, frames)),
    };
    buffers.frames = buffers.frames.wrapping_add(1);
    let reach = frame.reach.and_then(|id| storage.get(id)).map_or_else(|| buffers.spare_reach.clone(), |gpu| gpu.buffer.clone());
    let atlas = frame.atlas.and_then(|id| images.get(id));
    let ran_with = atlas.map(|atlas| (reach.id(), atlas.texture_view.id()));
    if ran_with.is_some() && buffers.ran_with == ran_with && settled(&frame, &buffers.sent) {
        return;
    }
    buffers.ran_with = None;
    let encoder = stage.encoder(&device);
    if !frame.cleared.is_empty() {
        let walls = vec![WALL; TEXELS];
        for &slot in &frame.cleared {
            let at = u64::from(slot) * TEXELS as u64;
            for water in &buffers.water {
                encoder.clear_buffer(water, at * WATER_BYTES, Some(TEXELS as u64 * WATER_BYTES));
            }
            encoder.clear_buffer(&buffers.flux, at * FLUX_BYTES, Some(TEXELS as u64 * FLUX_BYTES));
            queue.write_buffer(&buffers.floors, at * FLOOR_BYTES, bytemuck::cast_slice(&walls));
        }
    }
    for (slot, floors) in &frame.floors {
        queue.write_buffer(&buffers.floors, u64::from(*slot) * TEXELS as u64 * FLOOR_BYTES, bytemuck::cast_slice(floors));
    }
    let step = LayerStep { seconds: STEP, film: FILM, drying: FILM / frame.film_life, pull: GRAVITY * TEXEL, damping: DAMPING, seed: buffers.frames, elapsed: frame.steps as f32 * STEP, pad: 0.0 };
    queue.write_buffer(&buffers.step, 0, &shader_bytes(&step));
    fill(&device, &queue, &mut buffers.slots, SLOTS_LABEL, &mut buffers.sent.slots, &frame.slots);
    fill(&device, &queue, &mut buffers.active, ACTIVE_LABEL, &mut buffers.sent.active, &frame.active);
    fill_sources(&device, &queue, &mut buffers.sources, &mut buffers.sent.sources, &frame.sources);
    fill(&device, &queue, &mut buffers.kicks, KICKS_LABEL, &mut buffers.sent.kicks, &frame.kicks);
    let ready = pipelines.entries.and_then(|entries| {
        let [hold, pipes, level, publish, kick, emit] = entries.map(|id| cache.get_compute_pipeline(id));
        Some([hold?, pipes?, level?, publish?, kick?, emit?])
    });
    let (Some(atlas), Some([hold, pipes, level, publish, kick, emit])) = (atlas, ready) else {
        return;
    };
    let made_with = [buffers.slots.id(), buffers.active.id(), buffers.sources.id(), reach.id(), buffers.kicks.id()];
    if buffers.groups.as_ref().is_none_or(|(_, with, view)| *with != made_with || *view != atlas.texture_view.id()) {
        let layout = cache.get_bind_group_layout(&pipelines.layout);
        let group = |read: usize| {
            device.create_bind_group(
                LABEL,
                &layout,
                &BindGroupEntries::sequential((
                    buffers.step.as_entire_binding(),
                    buffers.slots.as_entire_binding(),
                    buffers.active.as_entire_binding(),
                    buffers.sources.as_entire_binding(),
                    buffers.water[read].as_entire_binding(),
                    buffers.water[1 - read].as_entire_binding(),
                    buffers.flux.as_entire_binding(),
                    buffers.floors.as_entire_binding(),
                    &atlas.texture_view,
                    reach.as_entire_binding(),
                    buffers.kicks.as_entire_binding(),
                    buffers.held.as_entire_binding(),
                )),
            )
        };
        buffers.groups = Some(([group(0), group(1)], made_with, atlas.texture_view.id()));
    }
    let Some((groups, ..)) = &buffers.groups else { return };
    let tiles = frame.active.len() as u32;
    let (texels, apron) = (SIDE.div_ceil(WORKGROUP), SLOT_SIDE.div_ceil(WORKGROUP));
    let recorder = recorder.as_deref();
    let span = recorder.time_span(encoder, "liquid_layer");
    encoder.clear_buffer(&reach, 0, None);
    let mut current = buffers.current;
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(LABEL), timestamp_writes: None });
        if frame.kicks.iter().any(|blast| blast.wave != 0) {
            pass.set_bind_group(0, &groups[current], &[]);
            pass.set_pipeline(kick);
            pass.dispatch_workgroups(texels, texels, tiles);
            current = 1 - current;
        }
        pass.set_bind_group(0, &groups[1 - current], &[]);
        pass.set_pipeline(hold);
        pass.dispatch_workgroups(texels, texels, tiles);
        for _ in 0..frame.steps {
            pass.set_bind_group(0, &groups[current], &[]);
            pass.set_pipeline(pipes);
            pass.dispatch_workgroups(texels, texels, tiles);
            pass.set_pipeline(level);
            pass.dispatch_workgroups(texels, texels, tiles);
            current = 1 - current;
        }
        pass.set_bind_group(0, &groups[1 - current], &[]);
        pass.set_pipeline(emit);
        pass.dispatch_workgroups(texels, texels, tiles);
        pass.set_bind_group(0, &groups[current], &[]);
        pass.set_pipeline(publish);
        pass.dispatch_workgroups(apron, apron, tiles);
    }
    span.end(encoder);
    buffers.current = current;
    buffers.ran_with = ran_with;
}

#[cfg(test)]
mod tests {
    use crate::effects::liquids::layer::{EMIT_FROM, EMIT_WORDS, MOST_EMITS};
    use crate::gpu::shaders::shader_const;

    #[test]
    fn source_writes_match_shader_layout_and_keep_unchanged_ends() {
        use super::{LayerSource, shader_bytes, source_span};
        let a = LayerSource { x: 1.0, y: 2.0, radius: 3.0, amount: 4.0, kind: 5.0, adds: 6, seed: 7, z: 8.0, grade_x: 9.0, grade_y: 10.0 };
        let b = LayerSource::default();
        let old = [a, b, a];
        assert_eq!(bytemuck::cast_slice::<_, u8>(&old), shader_bytes(&old[..]));
        assert_eq!(source_span(&old, &[a, a, a]), 1..2);
        assert!(source_span(&old, &old).is_empty());
        assert_eq!(source_span(&old[..1], &old), 1..3);
        assert!(source_span(&old, &old[..1]).is_empty());
        assert_eq!(source_span(&old, &[b, a]), 0..2);
    }

    #[test]
    fn the_shader_knows_the_emit_ring() {
        let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
        assert_eq!(["EMIT_FROM", "MOST_EMITS", "EMIT_WORDS"].map(|name| shader_const(layer, name) as u32), [EMIT_FROM, MOST_EMITS, EMIT_WORDS]);
    }

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(super::LayerStep as "Step" in super::FILE, { seconds, film, drying, pull, damping, seed, elapsed, pad });
        shader_layout!(super::super::layer::LayerSlot as "Slot" in super::FILE, { around, first_source, sources, atlas_x, atlas_y, mid, first_kick, kicks, plane, down });
        shader_layout!(super::super::layer::LayerSource as "Source" in super::FILE, { x, y, radius, amount, kind, adds, seed, z, grade_x, grade_y });
        shader_layout!(super::super::kicks::Kick as "Kick" in super::FILE, { x, y, z, reach, crater, push, way_x, way_y, age, wave, probe, kind });
    }
}
