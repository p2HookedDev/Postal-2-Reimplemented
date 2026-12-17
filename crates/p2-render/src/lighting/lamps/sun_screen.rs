use bevy::app::{App, Plugin};
use p2_host::frame_stats::{self, Stat};
use bevy::asset::Handle;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::prelude::{Commands, Has, Local, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor, BufferId, BufferUsages, CachedComputePipelineId, ComputePassDescriptor,
    ComputePipelineDescriptor, Extent3d, PipelineCache, SamplerBindingType, ShaderStages, StorageTextureAccess, Texture, TextureDescriptor, TextureDimension, TextureFormat, TextureId,
    TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{ExtractSchedule, RenderApp, RenderStartup};
use bevy::shader::Shader;

use super::LampAtlas;
use super::book::SMALLEST_BUFFER;
use super::screen_texture::{PASS_BINDINGS_DEF, ScreenTexture, sized_screen_texture};
use super::sun_leaves::SunLeafBuffer;
use super::sun_squares::{SunLight, extract_sun};
use crate::gpu::shaders::add_shaders;
use crate::FrameSteps;
use crate::gpu::stage_encoder::{BeforeMain, StageEncoder};
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;

const FILE: &str = "sun_screen.wesl";
const SUN_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "sun screen";
const BOOK_LABEL: &str = "sun screen book";
const SPAN: &str = "sun_screen";
const ENTRY: &str = "sun";
const GROUP_SIDE: u32 = 8;

#[derive(Resource)]
struct SunPipeline {
    no_normals: (Texture, TextureView),
    layout: BindGroupLayoutDescriptor,
    book: BindGroupLayoutDescriptor,
    sun: CachedComputePipelineId,
    no_states: Buffer,
}

#[derive(Default)]
struct SunGroups {
    view: Option<((TextureId, TextureId, BufferId, TextureId, BufferId), BindGroup)>,
    book: Option<((BufferId, TextureViewId), BindGroup)>,
}

pub(super) struct SunScreenPlugin;

impl Plugin for SunScreenPlugin {
    fn build(&self, app: &mut App) {
        add_shaders(app, [FILE]);
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_resource::<SunLight>()
            .add_systems(ExtractSchedule, extract_sun)
            .add_systems(RenderStartup, init_sun_screen)
            .add_systems(Core3d, run_sun_screen.in_set(FrameSteps::SunScreen));
        crate::gpu::stage_encoder::build(app);
    }
}

fn init_sun_screen(mut commands: Commands, cache: Res<PipelineCache>, device: Res<RenderDevice>) {
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, binding_types::texture_2d(TextureSampleType::Depth)),
                (1, binding_types::uniform_buffer::<ViewUniform>(true)),
                (4, binding_types::texture_2d(TextureSampleType::Float { filterable: false })),
                (5, binding_types::texture_storage_2d(TextureFormat::Rgba32Float, StorageTextureAccess::WriteOnly)),
                (6, binding_types::storage_buffer_read_only_sized(false, None)),
            ),
        ),
    );
    let book = BindGroupLayoutDescriptor::new(
        BOOK_LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (4, binding_types::texture_2d(TextureSampleType::Float { filterable: true })),
                (5, binding_types::sampler(SamplerBindingType::Filtering)),
                (13, binding_types::storage_buffer_read_only_sized(false, None)),
            ),
        ),
    );
    let sun = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some(LABEL.into()),
        layout: vec![layout.clone(), book.clone()],
        shader: SUN_SHADER,
        shader_defs: vec![PASS_BINDINGS_DEF.into()],
        entry_point: Some(ENTRY.into()),
        ..Default::default()
    });
    let no_states = device.create_buffer(&BufferDescriptor { label: Some(BOOK_LABEL), size: SMALLEST_BUFFER as u64, usage: BufferUsages::STORAGE, mapped_at_creation: false });
    let texture = device.create_texture(&TextureDescriptor {
        label: Some(LABEL),
        size: Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let normals_view = texture.create_view(&TextureViewDescriptor::default());
    commands.insert_resource(SunPipeline { no_normals: (texture, normals_view), layout, book, sun, no_states });
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn run_sun_screen(
    view: ViewQuery<(&ViewPrepassTextures, &ViewUniformOffset, Has<ChildCamera>), With<WorldCamera>>,
    cache: Res<PipelineCache>,
    pipeline: Res<SunPipeline>,
    (atlas, storage, images, view_uniforms): (Res<LampAtlas>, Res<RenderAssets<GpuShaderBuffer>>, Res<RenderAssets<GpuImage>>, Res<ViewUniforms>),
    (mask, leaves, fallback): (Res<ScreenTexture>, Option<Res<SunLeafBuffer>>, Res<FallbackImage>),
    mut groups: Local<SunGroups>,
    mut stage: ResMut<StageEncoder<BeforeMain>>,
    ctx: RenderContext,
) {
    let (prepass, offset, child) = view.into_inner();
    if child {
        return;
    }
    let Some(leaves) = leaves else { return };
    let size = prepass.size;
    let Some(target) = sized_screen_texture(&mask, &images, size) else { return };
    let states = atlas.book.as_ref().and_then(|book| storage.get(&book.states)).map_or(&pipeline.no_states, |gpu| &gpu.buffer);
    let shadows = atlas.image.as_ref().and_then(|image| images.get(image)).unwrap_or(&fallback.d2);
    let (normal_texture, normals) = prepass.normal.as_ref().map_or((&pipeline.no_normals.0, &pipeline.no_normals.1), |normal| (&normal.texture.texture, &normal.texture.default_view));
    let (Some(sun), Some(depth), Some(depth_texture), Some(uniform), Some(uniforms)) = (
        cache.get_compute_pipeline(pipeline.sun),
        prepass.depth_only_view(),
        prepass.depth.as_ref().map(|depth| &depth.texture.texture),
        view_uniforms.uniforms.binding(),
        view_uniforms.uniforms.buffer(),
    ) else {
        return;
    };
    if depth_texture.sample_count() > 1 {
        return;
    }
    let device = ctx.render_device();
    let groups = &mut *groups;
    let view_key = (depth_texture.id(), normal_texture.id(), uniforms.id(), target.texture.id(), leaves.buffer.id());
    groups.view.take_if(|(held, _)| *held != view_key);
    let (_, view_group) = &*groups.view.get_or_insert_with(|| {
        let entries = BindGroupEntries::with_indices(((0, depth), (1, uniform), (4, normals), (5, &target.texture_view), (6, leaves.buffer.as_entire_binding())));
        (view_key, device.create_bind_group(LABEL, &cache.get_bind_group_layout(&pipeline.layout), &entries))
    });
    let book_key = (states.id(), shadows.texture_view.id());
    groups.book.take_if(|(held, _)| *held != book_key);
    let (_, book_group) = &*groups.book.get_or_insert_with(|| {
        let entries = BindGroupEntries::with_indices(((4, &shadows.texture_view), (5, &shadows.sampler), (13, states.as_entire_binding())));
        (book_key, device.create_bind_group(BOOK_LABEL, &cache.get_bind_group_layout(&pipeline.book), &entries))
    });
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = stage.encoder(device);
    let span = diagnostics.time_span(encoder, SPAN);
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(LABEL), timestamp_writes: None });
        pass.set_pipeline(sun);
        pass.set_bind_group(0, view_group, &[offset.offset]);
        pass.set_bind_group(1, book_group, &[]);
        pass.dispatch_workgroups(size.width.div_ceil(GROUP_SIDE), size.height.div_ceil(GROUP_SIDE), 1);
    frame_stats::add(Stat::SunScreenViews, 1);
    frame_stats::add(Stat::SunScreenKiloPixels, u64::from(size.width * size.height) / 1000);
    }
    span.end(encoder);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_pass_dispatches_the_groups_the_shader_declares_and_writes_whole_texels_of_the_screen_suns_four_rows() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/sun_screen.wesl"));
        assert_eq!(shader_const(shader, "TILE_SIDE"), f64::from(GROUP_SIDE));
        assert!(shader.contains("@workgroup_size(TILE_SIDE, TILE_SIDE, 1)"));
        let reads = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
        assert_eq!(shader_const(reads, "SCREEN_SUN_PIXELS"), 4.0);
        assert_eq!(GROUP_SIDE % 4, 0);
    }
}
