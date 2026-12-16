use bevy::asset::Handle;
use bevy::ecs::prelude::{Commands, Res, Resource};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferUsages, CachedComputePipelineId, CommandEncoder, ComputePassDescriptor, ComputePipelineDescriptor, Extent3d,
    PipelineCache, RawBufferVec, ShaderStages, StorageTextureAccess, Texture, TextureDescriptor, TextureDimension, TextureFormat, TextureId, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor, binding_types,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::shader::Shader;

pub(super) const FILE: &str = "page_bounds.wesl";
const SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const LABEL: &str = "lamp page bounds";
const ENTRY: &str = "bound";
/// Mirrors `lamp_pages.wesl`: a bounds texel holds a block of the atlas this many texels a side.
const BOUNDS_TEXELS: u32 = 8;

/// Each pool slot's least and greatest depth an 8x8 block, taken right after the slot is drawn, so the lookups can
/// settle a point wholly in shadow or light without filtering it.
#[derive(Resource)]
pub(super) struct PageBounds {
    layout: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
    corners: RawBufferVec<[u32; 2]>,
    /// The atlas the bounds were taken from, the bounds and their view.
    bounds: Option<(TextureId, Texture, TextureView)>,
}

impl PageBounds {
    /// The bounds of `atlas`, none until they are taken from it.
    pub(super) fn view(&self, atlas: &GpuImage) -> Option<&TextureView> {
        self.bounds.as_ref().filter(|(held, ..)| *held == atlas.texture.id()).map(|(_, _, view)| view)
    }

    /// Takes the bounds of the slots at `corners`, drawn into `atlas` earlier in `encoder`. Bounds start once the
    /// pipeline is ready, and a new atlas starts new bounds, whose blocks read as never drawn until their slot is.
    pub(super) fn write(&mut self, corners: &[(u32, u32)], atlas: &GpuImage, (cache, device, queue): (&PipelineCache, &RenderDevice, &RenderQueue), encoder: &mut CommandEncoder) {
        let Some(pipeline) = cache.get_compute_pipeline(self.id) else { return };
        let atlas_id = atlas.texture.id();
        if self.bounds.as_ref().is_none_or(|(held, ..)| *held != atlas_id) {
            let size = atlas.texture_descriptor.size;
            let texture = device.create_texture(&TextureDescriptor {
                label: Some(LABEL),
                size: Extent3d { width: size.width / BOUNDS_TEXELS, height: size.height / BOUNDS_TEXELS, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::R32Uint,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&TextureViewDescriptor::default());
            self.bounds = Some((atlas_id, texture, view));
        }
        let list = self.corners.values_mut();
        list.clear();
        list.extend(corners.iter().map(|&(x, y)| [x, y]));
        self.corners.reserve(self.corners.len().next_power_of_two(), device);
        self.corners.write_buffer(device, queue);
        let (Some(buffer), Some(view)) = (self.corners.buffer(), self.view(atlas)) else { return };
        let group = device.create_bind_group(LABEL, &cache.get_bind_group_layout(&self.layout), &BindGroupEntries::sequential((&atlas.texture_view, buffer.as_entire_binding(), view)));
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(LABEL), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(corners.len() as u32, 1, 1);
    }
}

pub(super) fn init_page_bounds(mut commands: Commands, cache: Res<PipelineCache>) {
    let layout = BindGroupLayoutDescriptor::new(
        LABEL,
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                binding_types::texture_2d(TextureSampleType::Float { filterable: false }),
                binding_types::storage_buffer_read_only_sized(false, None),
                binding_types::texture_storage_2d(TextureFormat::R32Uint, StorageTextureAccess::WriteOnly),
            ),
        ),
    );
    let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some(LABEL.into()),
        layout: vec![layout.clone()],
        shader: SHADER,
        entry_point: Some(ENTRY.into()),
        ..Default::default()
    });
    commands.insert_resource(PageBounds { layout, id, corners: RawBufferVec::new(BufferUsages::STORAGE), bounds: None });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;
    use crate::lighting::lamps::pages::PAGE_TEXELS;

    #[test]
    fn a_bounds_group_covers_one_slot_a_block_an_invocation() {
        let pages = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_pages.wesl"));
        assert_eq!(shader_const(pages, "BOUNDS_TEXELS"), f64::from(BOUNDS_TEXELS));
        assert_eq!(PAGE_TEXELS % BOUNDS_TEXELS, 0, "no block crosses a slot");
    }
}
