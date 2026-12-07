use bevy::app::{App, Plugin};
use bevy::asset::Handle;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline, StandardMaterial};
use bevy::render::render_resource::{RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::shader::{Shader, ShaderRef};

use crate::world::shader_layers::ShaderLayers;
use crate::gpu::shaders::{Mark, SkyKey, add_material, apply_marks};
use crate::world::sky_standard::SkyStandardMaterial;
use crate::world::terrain_material::{TERRAIN_FILE, TERRAIN_LAYER_FILE, TerrainLayerMaterial, TerrainMaterial};

pub type BlendedMaterial = ExtendedMaterial<StandardMaterial, OpaqueDecals>;

crate::world::shader_layers::layered_extension!(
    /// Bindless because Bevy keeps an extended material bindless only if both halves are.
    OpaqueDecals
);

const BLENDED_FILE: &str = "blended.wesl";
const BLENDED_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(BLENDED_FILE);

impl MaterialExtension for OpaqueDecals {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(BLENDED_SHADER)
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        apply_marks(descriptor, key.mesh_key, key.bind_group_data, Mark::DECALS);
        Ok(())
    }
}

pub struct BlendedPlugin;

impl Plugin for BlendedPlugin {
    fn build(&self, app: &mut App) {
        add_material::<TerrainMaterial>(app, Some(TERRAIN_FILE));
        add_material::<BlendedMaterial>(app, Some(BLENDED_FILE));
        add_material::<TerrainLayerMaterial>(app, Some(TERRAIN_LAYER_FILE));
        add_material::<SkyStandardMaterial>(app, None);
    }
}
