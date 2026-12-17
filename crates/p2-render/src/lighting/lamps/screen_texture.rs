use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::{Camera, CameraUpdateSystems};
use bevy::core_pipeline::prepass::{NormalPrepass, ViewPrepassTextures};
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::prelude::{Commands, Has, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::math::UVec2;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BindGroupLayoutEntryBuilder, BufferId, CachedComputePipelineId, ComputePassDescriptor,
    ComputePipeline, ComputePipelineDescriptor, Extent3d, StorageTextureAccess, TextureSampleType, Origin3d, PipelineCache, ShaderStages, TexelCopyTextureInfo, Texture, TextureAspect,
    TextureDescriptor, TextureDimension, TextureFormat, TextureUsages, TextureView, TextureViewDescriptor, TextureViewId, binding_types,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::view::{Msaa, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use super::atlas::write_rows;
use super::{AtlasSizeSystems, MaterialAtlas, MaterialSlot, follow_atlas};
use crate::gpu::screen_pass::ViewBindGroups;
use crate::gpu::shaders::add_shaders;
use crate::FrameSteps;
use crate::gpu::stage_encoder::{BeforeMain, StageEncoder};
use crate::world::world_pass::WorldCamera;

pub(super) const PASS_BINDINGS_DEF: &str = "LAMP_PASS_BINDINGS";
const SUN_ROWS_FROM: u32 = 1;
const SUN_PIXELS: u32 = 4;
pub(super) const AO_PIXELS: u32 = 4;
const HEADER_FILE: &str = "screen_header.wesl";
const HEADER_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(HEADER_FILE);
const HEADER_LABEL: &str = "screen header";
const HEADER_ENTRY: &str = "mark_header";
const HEADER_TEXEL: u32 = 5;
const ONE_TEXEL: Extent3d = Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };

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

    pub(super) fn queue_with(cache: &PipelineCache, shader: Handle<Shader>, entry: &'static str, layout: BindGroupLayoutDescriptor, book: Option<&BindGroupLayoutDescriptor>) -> Self {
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

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct ScreenTexture {
    pub(super) image: Option<Handle<Image>>,
    pub(super) size: UVec2,
}

impl MaterialAtlas for ScreenTexture {
    const SLOT: MaterialSlot = MaterialSlot::NormalMap;

    fn wanted(&self) -> Option<Handle<Image>> {
        self.image.clone()
    }
}

#[derive(Resource)]
struct HeaderPipeline {
    step: StepPipeline,
    stored: Texture,
    stored_view: TextureView,
    blank: Texture,
}

pub(super) struct ScreenTexturePlugin;

impl Plugin for ScreenTexturePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ScreenTexture>();
        app.add_systems(PostUpdate, size_screen_texture.after(CameraUpdateSystems).in_set(AtlasSizeSystems));
        follow_atlas::<ScreenTexture>(app);
        app.add_plugins(ExtractResourcePlugin::<ScreenTexture>::default());
        add_shaders(app, [HEADER_FILE]);
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .add_systems(RenderStartup, init_header_pipeline)
            .add_systems(Render, clear_header_row.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, mark_header.in_set(FrameSteps::ScreenHeader));
        crate::gpu::stage_encoder::build(app);
    }
}

fn size_screen_texture(mut screen: ResMut<ScreenTexture>, cameras: Query<(&Camera, Has<NormalPrepass>, &Msaa), With<WorldCamera>>, mut images: ResMut<Assets<Image>>) {
    let size = cameras
        .iter()
        .find_map(|(camera, normals, msaa)| camera.physical_target_size().filter(|_| normals && *msaa == Msaa::Off))
        .filter(|size| size.x > 0 && size.y > 0)
        .unwrap_or(UVec2::ZERO);
    if size == screen.size {
        return;
    }
    screen.size = size;
    screen.image = (size != UVec2::ZERO).then(|| images.add(screen_texture_image(size)));
}

fn screen_texture_image(size: UVec2) -> Image {
    let mut image = Image::new_uninit(Extent3d { width: size.x, height: screen_texture_rows(size.y), depth_or_array_layers: 1 }, TextureDimension::D2, TextureFormat::Rgba32Float, RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.usage |= TextureUsages::STORAGE_BINDING;
    image
}

pub(super) fn ao_rows_from(rows: u32) -> u32 {
    SUN_ROWS_FROM + rows.div_ceil(SUN_PIXELS)
}

pub(super) fn screen_texture_rows(rows: u32) -> u32 {
    ao_rows_from(rows) + rows.div_ceil(2).div_ceil(AO_PIXELS)
}

pub(super) fn sized_screen_texture<'a>(screen: &ScreenTexture, images: &'a RenderAssets<GpuImage>, size: Extent3d) -> Option<&'a GpuImage> {
    let sized = |target: &&GpuImage| target.texture_descriptor.size.width == size.width && target.texture_descriptor.size.height == screen_texture_rows(size.height);
    screen.image.as_ref().and_then(|image| images.get(image)).filter(sized)
}

fn init_header_pipeline(mut commands: Commands, cache: Res<PipelineCache>, device: Res<RenderDevice>) {
    let layout = BindGroupLayoutDescriptor::new(
        HEADER_LABEL,
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            ((0, binding_types::texture_2d(UNFILTERED)), (1, binding_types::uniform_buffer::<ViewUniform>(true)), (2, written(TextureFormat::Rgba32Float))),
        ),
    );
    let texel = |usage: TextureUsages| {
        device.create_texture(&TextureDescriptor {
            label: Some(HEADER_LABEL),
            size: ONE_TEXEL,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba32Float,
            usage,
            view_formats: &[],
        })
    };
    let stored = texel(TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC);
    commands.insert_resource(HeaderPipeline {
        step: StepPipeline::queue(&cache, HEADER_SHADER, HEADER_ENTRY, layout),
        stored_view: stored.create_view(&TextureViewDescriptor::default()),
        stored,
        blank: texel(TextureUsages::COPY_SRC),
    });
}

fn clear_header_row(screen: Res<ScreenTexture>, images: Res<RenderAssets<GpuImage>>, queue: Res<RenderQueue>) {
    let Some(image) = screen.image.as_ref().and_then(|image| images.get(image)) else { return };
    write_rows(&queue, image, 0, &[[0.0; 4]; 5]);
}

fn mark_header(
    view: ViewQuery<(&ViewPrepassTextures, &ViewUniformOffset)>,
    cache: Res<PipelineCache>,
    pipeline: Res<HeaderPipeline>,
    (view_uniforms, screen, images): (Res<ViewUniforms>, Res<ScreenTexture>, Res<RenderAssets<GpuImage>>),
    mut view_groups: Local<ViewBindGroups<(TextureViewId, BufferId)>>,
    mut stage: ResMut<StageEncoder<BeforeMain>>,
    ctx: RenderContext,
) {
    let entity = view.entity();
    let (prepass, offset) = view.into_inner();
    let Some(target) = screen.image.as_ref().and_then(|image| images.get(image)) else { return };
    let size = target.texture_descriptor.size;
    if size.width <= HEADER_TEXEL {
        return;
    }
    let sized = size.width == prepass.size.width && size.height == screen_texture_rows(prepass.size.height);
    let device = ctx.render_device();
    let encoder = stage.encoder(device);
    // The screen texture cannot be sampled and stored in one dispatch, so the header goes in its own texture and is copied in.
    let source = match (pipeline.step.ready(&cache), view_uniforms.uniforms.binding(), view_uniforms.uniforms.buffer()) {
        (Some(compute), Some(uniform), Some(buffer)) if sized => {
            let group = view_groups.get_or_make(entity, (target.texture_view.id(), buffer.id()), || {
                device.create_bind_group(HEADER_LABEL, &pipeline.step.bind_layout(&cache), &BindGroupEntries::with_indices(((0, &target.texture_view), (1, uniform), (2, &pipeline.stored_view))))
            });
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(HEADER_LABEL), timestamp_writes: None });
            pass.set_pipeline(compute);
            pass.set_bind_group(0, group, &[offset.offset]);
            pass.dispatch_workgroups(1, 1, 1);
            &pipeline.stored
        }
        _ => &pipeline.blank,
    };
    encoder.copy_texture_to_texture(
        source.as_image_copy(),
        TexelCopyTextureInfo { texture: &target.texture, mip_level: 0, origin: Origin3d { x: HEADER_TEXEL, y: 0, z: 0 }, aspect: TextureAspect::All },
        ONE_TEXEL,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_screen_texture_holds_a_header_row_and_the_suns_rows_and_takes_the_pass_writes() {
        let image = screen_texture_image(UVec2::new(2560, 1440));
        assert_eq!((image.texture_descriptor.size.width, image.texture_descriptor.size.height), (2560, 1 + 360 + 180));
        assert!(image.texture_descriptor.usage.contains(TextureUsages::STORAGE_BINDING));
        assert_eq!(screen_texture_rows(5), 1 + 2 + 1);
        assert_eq!(ao_rows_from(5), 1 + 2);
    }

    #[test]
    fn the_ao_rows_hold_as_many_half_rows_a_texel_as_the_shaders_read() {
        let lit = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
        assert_eq!(shader_const(lit, "SCREEN_AO_PIXELS"), f64::from(AO_PIXELS));
    }

    #[test]
    fn the_suns_rows_sit_where_the_shaders_read_them() {
        let lit = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
        assert_eq!(shader_const(lit, "SCREEN_SUN_FROM"), f64::from(SUN_ROWS_FROM));
        assert_eq!(shader_const(lit, "SCREEN_SUN_PIXELS"), f64::from(SUN_PIXELS));
        assert_eq!(SUN_PIXELS, 4, "a channel for each pixel row of a texel");
    }

    #[test]
    fn the_header_texel_sits_where_the_shaders_read_it_between_the_sky_flag_and_the_sky_light() {
        let lit = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_reads.wesl"));
        let texel = f64::from(HEADER_TEXEL);
        assert_eq!(shader_const(lit, "SCREEN_HEADER"), texel);
        assert!(shader_const(lit, "SCREEN_SKY_WRITTEN") < texel && texel < shader_const(lit, "SCREEN_SKY_SH"));
    }
}
