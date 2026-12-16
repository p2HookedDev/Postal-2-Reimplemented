use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::Handle;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Has, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::ToExtents;
use bevy::math::{UVec2, Vec4};
use bevy::pbr::ExtractedDirectionalLight;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayout, BindGroupLayoutEntries, BindGroupLayoutEntryBuilder, Buffer, BufferDescriptor, BufferId, BufferUsages,
    CachedComputePipelineId, ComputePassDescriptor, ComputePipeline, ComputePipelineDescriptor, PipelineCache, ShaderStages, ShaderType, StorageTextureAccess, TextureDescriptor,
    TextureDimension, TextureFormat, TextureId, TextureSampleType, TextureUsages, TextureView, TextureViewId, binding_types,
};
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, GpuImage, TextureCache};
use bevy::render::view::{ExtractedView, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use p2_host::settings::{ModernLevel, Settings};

use super::LampAtlas;
use super::book::SMALLEST_BUFFER;
use super::shadow_mask::{AO_PIXELS, PASS_BINDINGS_DEF, ScreenTexture, ao_rows_from, mask_height};
use crate::gpu::screen_pass::{PassUniforms, PassView, ViewBindGroups, add_view_pass, follow_view_pass, mip_view, modern_level, tag_pass_views};
use crate::gpu::shaders::add_shaders;
use crate::gpu::stage_encoder::{BeforeMain, BeforeMainPasses, StageEncoder};
use crate::world::components::SceneView;
use crate::world::world_pass::WorldCamera;

const FILE: &str = "screen_ao.wesl";
const AO_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "screen ao";
const PYRAMID_LABEL: &str = "screen ao depth pyramid";
const OCCLUSION_LABEL: &str = "screen ao occlusion";
const SPAN: &str = "screen_ao";
const PYRAMID_FORMAT: TextureFormat = TextureFormat::R32Float;
const OCCLUSION_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const GROUP_SIDE: u32 = 8;
const PYRAMID_SIDE: u32 = 16;
const PYRAMID_MIPS: u32 = 3;
const RADIUS: f32 = 64.0;
const SKY_RADIUS: f32 = 220.0;
const CONTACT_FADE_FROM: f32 = 0.03;
const CONTACT_FADE_TO: f32 = 0.14;
const BOOK_LABEL: &str = "screen ao lamp book";
const LUMINANCE: [f32; 3] = [0.2126, 0.7152, 0.0722];

pub(super) struct ScreenAoPlugin;

impl Plugin for ScreenAoPlugin {
    fn build(&self, app: &mut App) {
        add_shaders(app, [FILE]);
        add_view_pass::<ScreenAo>(app);
        app.add_systems(PostUpdate, follow_screen_ao_settings.after(tag_pass_views));
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_gpu_resource::<PassUniforms<AoParams>>()
            .add_systems(RenderStartup, init_ao_pipeline)
            .add_systems(Render, prepare_screen_ao.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, shade_ao.in_set(BeforeMainPasses));
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_sync_target((Self, ScreenAoView))]
pub(crate) struct ScreenAo {
    slices: u32,
    steps: u32,
    contact_steps: u32,
    sky: bool,
}

fn ao_levels(ao: u8, contact: u8) -> Option<ScreenAo> {
    let (slices, steps, sky) = match ao {
        0 if contact == 0 => return None,
        0 => (0, 0, false),
        1 => (1, 4, false),
        2 => (2, 4, true),
        _ => (2, 6, true),
    };
    let contact_steps = match contact {
        0 => 0,
        1 => 8,
        _ => 12,
    };
    Some(ScreenAo { slices, steps, contact_steps, sky })
}

fn follow_screen_ao_settings(mut commands: Commands, settings: Option<Res<Settings>>, views: Query<(Entity, Has<PassView>, Option<&ScreenAo>), With<SceneView>>) {
    let settings = settings.as_deref();
    let wanted = ao_levels(modern_level(settings, ModernLevel::Ao), modern_level(settings, ModernLevel::ContactShadows));
    for (entity, drawn_in, shown) in &views {
        follow_view_pass(commands.entity(entity), shown, wanted.filter(|_| drawn_in));
    }
}

fn contact_strength(toward_sun_y: f32) -> f32 {
    let t = ((toward_sun_y - CONTACT_FADE_FROM) / (CONTACT_FADE_TO - CONTACT_FADE_FROM)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(ShaderType)]
pub(super) struct AoParams {
    sun_view: Vec4,
    sun_light: f32,
    half_size: UVec2,
    full_size: UVec2,
    slices: u32,
    steps: u32,
    contact_steps: u32,
    sky_on: u32,
    ao_from: u32,
    radius: f32,
    sky_radius: f32,
}

#[derive(Component)]
pub(crate) struct ScreenAoView {
    pyramid: CachedTexture,
    occlusion: CachedTexture,
    params: u32,
    full: UVec2,
    half: UVec2,
}

#[derive(Clone, Copy)]
enum Step {
    Pyramid,
    Occlusion,
    Pack,
}

impl Step {
    fn entry(self) -> &'static str {
        match self {
            Self::Pyramid => "pyramid_levels",
            Self::Occlusion => "occlusion",
            Self::Pack => "pack",
        }
    }

    fn layout(self) -> BindGroupLayoutDescriptor {
        let depth = || binding_types::texture_2d(TextureSampleType::Depth);
        let params = || binding_types::uniform_buffer::<AoParams>(true);
        let stages = ShaderStages::COMPUTE;
        match self {
            Self::Pyramid => BindGroupLayoutDescriptor::new(
                self.entry(),
                &BindGroupLayoutEntries::with_indices(stages, ((0, depth()), (2, written(PYRAMID_FORMAT)), (3, written(PYRAMID_FORMAT)), (6, params()), (10, written(PYRAMID_FORMAT)))),
            ),
            Self::Occlusion => BindGroupLayoutDescriptor::new(
                self.entry(),
                &BindGroupLayoutEntries::with_indices(
                    stages,
                    (
                        (0, depth()),
                        (1, binding_types::texture_2d(UNFILTERED)),
                        (4, binding_types::texture_2d(UNFILTERED)),
                        (5, binding_types::uniform_buffer::<ViewUniform>(true)),
                        (6, params()),
                        (7, written(OCCLUSION_FORMAT)),
                    ),
                ),
            ),
            Self::Pack => BindGroupLayoutDescriptor::new(
                self.entry(),
                &BindGroupLayoutEntries::with_indices(stages, ((0, depth()), (6, params()), (8, binding_types::texture_2d(UNFILTERED)), (9, written(TextureFormat::Rgba32Float)))),
            ),
        }
    }
}

pub(super) const UNFILTERED: TextureSampleType = TextureSampleType::Float { filterable: false };

pub(super) fn written(format: TextureFormat) -> BindGroupLayoutEntryBuilder {
    binding_types::texture_storage_2d(format, StorageTextureAccess::WriteOnly)
}

pub(super) struct StepPipeline {
    pub(super) layout: BindGroupLayoutDescriptor,
    pub(super) id: CachedComputePipelineId,
}

impl StepPipeline {
    pub(super) fn queue(cache: &PipelineCache, shader: Handle<Shader>, entry: &'static str, layout: BindGroupLayoutDescriptor) -> Self {
        Self::queue_with(cache, shader, entry, layout, None)
    }

    /// `book`: a second group holding the lamp book, read as the lamp screen pass reads it.
    fn queue_with(cache: &PipelineCache, shader: Handle<Shader>, entry: &'static str, layout: BindGroupLayoutDescriptor, book: Option<&BindGroupLayoutDescriptor>) -> Self {
        let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(entry.into()),
            layout: [Some(layout.clone()), book.cloned()].into_iter().flatten().collect(),
            shader,
            shader_defs: vec![PASS_BINDINGS_DEF.into()],
            entry_point: Some(entry.into()),
            ..Default::default()
        });
        Self { layout, id }
    }

    pub(super) fn ready<'a>(&self, cache: &'a PipelineCache) -> Option<&'a ComputePipeline> {
        cache.get_compute_pipeline(self.id)
    }

    pub(super) fn bind_layout(&self, cache: &PipelineCache) -> BindGroupLayout {
        cache.get_bind_group_layout(&self.layout)
    }
}

#[derive(Resource)]
pub(super) struct AoPipeline {
    pyramid: StepPipeline,
    occlusion: StepPipeline,
    pack: StepPipeline,
    book: BindGroupLayoutDescriptor,
    no_book: Buffer,
}

fn init_ao_pipeline(mut commands: Commands, cache: Res<PipelineCache>, device: Res<RenderDevice>) {
    let read = || binding_types::storage_buffer_read_only_sized(false, None);
    let book = BindGroupLayoutDescriptor::new(BOOK_LABEL, &BindGroupLayoutEntries::with_indices(ShaderStages::COMPUTE, ((3, read()), (12, read()), (13, read()), (14, read()), (15, read()))));
    let queued = |step: Step| StepPipeline::queue(&cache, AO_SHADER, step.entry(), step.layout());
    let occlusion = StepPipeline::queue_with(&cache, AO_SHADER, Step::Occlusion.entry(), Step::Occlusion.layout(), Some(&book));
    let no_book = device.create_buffer(&BufferDescriptor { label: Some(BOOK_LABEL), size: SMALLEST_BUFFER as u64, usage: BufferUsages::STORAGE, mapped_at_creation: false });
    commands.insert_resource(AoPipeline { pyramid: queued(Step::Pyramid), occlusion, pack: queued(Step::Pack), book, no_book });
}

fn display_luminance(color: [f32; 3]) -> f32 {
    color.iter().zip(LUMINANCE).map(|(channel, weight)| channel.max(0.0).sqrt() * weight).sum()
}

fn prepare_screen_ao(
    mut commands: Commands,
    mut cache: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut uniforms: ResMut<PassUniforms<AoParams>>,
    suns: Query<&ExtractedDirectionalLight>,
    views: Query<(Entity, &ExtractedView, &ExtractedCamera, &ScreenAo)>,
) {
    let Some(mut writer) = uniforms.0.get_writer(views.iter().len(), &device, &queue) else { return };
    let brightness = |sun: &ExtractedDirectionalLight| (sun.color.red + sun.color.green + sun.color.blue) * sun.illuminance;
    let brightest = suns.iter().max_by(|a, b| brightness(a).total_cmp(&brightness(b)));
    let toward_sun = brightest.map(|sun| sun.transform.back().as_vec3());
    let sun_light = brightest.map_or(0.0, |sun| display_luminance([sun.color.red, sun.color.green, sun.color.blue].map(|channel| channel * sun.illuminance)));
    for (entity, view, camera, ao) in &views {
        let Some(full) = camera.physical_target_size.filter(|size| size.min_element() > 0 && size.max_element() >= 1 << PYRAMID_MIPS) else {
            commands.entity(entity).remove::<ScreenAoView>();
            continue;
        };
        let half = (full + UVec2::ONE) / 2;
        let mut texture = |label: &'static str, format: TextureFormat, mips: u32| {
            cache.get(
                &device,
                TextureDescriptor {
                    label: Some(label),
                    size: half.to_extents(),
                    mip_level_count: mips,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format,
                    usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
        };
        let pyramid = texture(PYRAMID_LABEL, PYRAMID_FORMAT, PYRAMID_MIPS);
        let occlusion = texture(OCCLUSION_LABEL, OCCLUSION_FORMAT, 1);
        let sun_view = toward_sun.map_or(Vec4::ZERO, |toward| {
            let along = view.world_from_view.to_matrix().inverse().transform_vector3(toward).normalize_or_zero();
            along.extend(if ao.contact_steps > 0 { contact_strength(toward.y) } else { 0.0 })
        });
        let params = writer.write(&AoParams {
            sun_view,
            sun_light,
            half_size: half,
            full_size: full,
            slices: ao.slices,
            steps: ao.steps,
            contact_steps: ao.contact_steps,
            sky_on: u32::from(ao.sky),
            ao_from: ao_rows_from(full.y),
            radius: RADIUS,
            sky_radius: SKY_RADIUS,
        });
        commands.entity(entity).insert(ScreenAoView { pyramid, occlusion, params, full, half });
    }
}

pub(super) struct AoGroups {
    pyramid: BindGroup,
    occlusion: BindGroup,
    pack: BindGroup,
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn shade_ao(
    view: ViewQuery<(&ViewPrepassTextures, &ViewUniformOffset, &ScreenAoView), With<WorldCamera>>,
    cache: Res<PipelineCache>,
    pipeline: Res<AoPipeline>,
    (view_uniforms, params): (Res<ViewUniforms>, Res<PassUniforms<AoParams>>),
    (mask, images): (Res<ScreenTexture>, Res<RenderAssets<GpuImage>>),
    (atlas, storage): (Res<LampAtlas>, Res<RenderAssets<GpuShaderBuffer>>),
    mut book_group: Local<Option<([BufferId; 5], BindGroup)>>,
    mut view_groups: Local<ViewBindGroups<(TextureId, TextureViewId, TextureViewId, TextureId, TextureId, BufferId, BufferId), AoGroups>>,
    mut stage: ResMut<StageEncoder<BeforeMain>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let (prepass, view_offset, prepared) = view.into_inner();
    let (Some(pyramid), Some(occlusion), Some(pack)) = (pipeline.pyramid.ready(&cache), pipeline.occlusion.ready(&cache), pipeline.pack.ready(&cache)) else {
        return;
    };
    let (Some(depth), Some(depth_texture), Some(normals), Some(view_uniform), Some(view_buffer), Some(params_uniform), Some(params_buffer), Some(screen)) = (
        prepass.depth_only_view(),
        prepass.depth.as_ref().map(|depth| &depth.texture.texture),
        prepass.normal_view(),
        view_uniforms.uniforms.binding(),
        view_uniforms.uniforms.buffer().map(|buffer| buffer.id()),
        params.0.binding(),
        params.0.buffer().map(|buffer| buffer.id()),
        mask.image.as_ref().and_then(|image| images.get(image)),
    ) else {
        return;
    };
    let size = prepass.size;
    let screen_size = screen.texture_descriptor.size;
    if depth_texture.sample_count() > 1
        || prepared.full != UVec2::new(size.width, size.height)
        || screen_size.width != size.width
        || screen_size.height != mask_height(size.height)
    {
        return;
    }
    let device = ctx.render_device();
    let key = (depth_texture.id(), normals.id(), screen.texture_view.id(), prepared.pyramid.texture.id(), prepared.occlusion.texture.id(), view_buffer, params_buffer);
    let groups = view_groups.get_or_make(entity, key, || {
        let mips: [TextureView; PYRAMID_MIPS as usize] = std::array::from_fn(|mip| mip_view(&prepared.pyramid.texture, PYRAMID_LABEL, 0, mip as u32));
        AoGroups {
            pyramid: device.create_bind_group(
                LABEL,
                &pipeline.pyramid.bind_layout(&cache),
                &BindGroupEntries::with_indices(((0, depth), (2, &mips[0]), (3, &mips[1]), (6, params_uniform.clone()), (10, &mips[2]))),
            ),
            occlusion: device.create_bind_group(
                LABEL,
                &pipeline.occlusion.bind_layout(&cache),
                &BindGroupEntries::with_indices((
                    (0, depth),
                    (1, normals),
                    (4, &prepared.pyramid.default_view),
                    (5, view_uniform.clone()),
                    (6, params_uniform.clone()),
                    (7, &prepared.occlusion.default_view),
                )),
            ),
            pack: device.create_bind_group(
                LABEL,
                &pipeline.pack.bind_layout(&cache),
                &BindGroupEntries::with_indices(((0, depth), (6, params_uniform.clone()), (8, &prepared.occlusion.default_view), (9, &screen.texture_view))),
            ),
        }
    });
    let book_buffers = atlas.book.as_ref().and_then(|book| Some([storage.get(&book.book)?, storage.get(&book.lists)?, storage.get(&book.states)?, storage.get(&book.screen_tiles)?, storage.get(&book.screen_blocks)?].map(|gpu| &gpu.buffer)));
    let bound = book_buffers.unwrap_or([&pipeline.no_book; 5]);
    let book_ids = bound.map(Buffer::id);
    if book_group.as_ref().is_none_or(|(held, _)| *held != book_ids) {
        let [book, lists, states, tiles, blocks] = bound.map(|buffer| buffer.as_entire_binding());
        let entries = BindGroupEntries::with_indices(((3, book), (12, lists), (13, states), (14, tiles), (15, blocks)));
        *book_group = Some((book_ids, device.create_bind_group(BOOK_LABEL, &cache.get_bind_group_layout(&pipeline.book), &entries)));
    }
    let Some((_, book_group)) = book_group.as_ref() else { return };
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = stage.encoder(device);
    let span = diagnostics.time_span(encoder, SPAN);
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(LABEL), timestamp_writes: None });
        pass.set_bind_group(1, book_group, &[]);
        let mut run = |compute: &ComputePipeline, group: &BindGroup, offsets: &[u32], pixels: UVec2, side: u32| {
            pass.set_pipeline(compute);
            pass.set_bind_group(0, group, offsets);
            pass.dispatch_workgroups(pixels.x.div_ceil(side), pixels.y.div_ceil(side), 1);
        };
        let (half, params_at) = (prepared.half, [prepared.params]);
        run(pyramid, &groups.pyramid, &params_at, half, PYRAMID_SIDE * 2);
        run(occlusion, &groups.occlusion, &[view_offset.offset, prepared.params], half, GROUP_SIDE);
        run(pack, &groups.pack, &params_at, UVec2::new(half.x, half.y.div_ceil(AO_PIXELS)), GROUP_SIDE);
    }
    span.end(encoder);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_pyramid_pass_dispatches_the_tile_and_binds_the_levels_the_shader_declares() {
        let source = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_ao.wesl"));
        assert_eq!(shader_const(source, "PYRAMID_SIDE"), f64::from(PYRAMID_SIDE));
        assert_eq!(shader_const(source, "PYRAMID_LEVELS"), f64::from(PYRAMID_MIPS));
    }

    #[test]
    fn the_ao_level_sets_slices_steps_and_sky_and_contact_runs_the_pass_alone() {
        assert_eq!(ao_levels(0, 0), None);
        assert_eq!(ao_levels(0, 2), Some(ScreenAo { slices: 0, steps: 0, contact_steps: 12, sky: false }));
        assert_eq!(ao_levels(1, 0), Some(ScreenAo { slices: 1, steps: 4, contact_steps: 0, sky: false }));
        assert_eq!(ao_levels(2, 1), Some(ScreenAo { slices: 2, steps: 4, contact_steps: 8, sky: true }));
        assert_eq!(ao_levels(3, 2), Some(ScreenAo { slices: 2, steps: 6, contact_steps: 12, sky: true }));
    }

    #[test]
    fn the_contact_shadow_fades_in_as_the_sun_climbs() {
        assert_eq!(contact_strength(0.0), 0.0);
        assert_eq!(contact_strength(1.0), 1.0);
        assert!((contact_strength(0.5 * (CONTACT_FADE_FROM + CONTACT_FADE_TO)) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(AoParams as "AoParams" in FILE, { sun_view, sun_light, half_size, full_size, slices, steps, contact_steps, sky_on, ao_from, radius, sky_radius });
    }
}
