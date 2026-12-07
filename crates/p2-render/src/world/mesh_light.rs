use bevy::app::{App, Plugin};
use bevy::asset::Handle;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline, StandardMaterial};
use bevy::render::render_resource::{RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::shader::{Shader, ShaderRef};

use crate::world::shader_layers::ShaderLayers;
use crate::gpu::shaders::add_material;
use crate::gpu::shaders::{Mark, SkyKey, apply_marks};

pub type MeshLitMaterial = ExtendedMaterial<StandardMaterial, DynamicLit>;

crate::world::shader_layers::layered_extension!(
    DynamicLit
);

const MESH_LIGHT_FILE: &str = "mesh_light.wesl";
const MESH_LIGHT_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(MESH_LIGHT_FILE);

impl MaterialExtension for DynamicLit {
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        apply_marks(descriptor, key.mesh_key, key.bind_group_data, Mark::WORLD);
        crate::lighting::actor_light::glow_vertex(descriptor, layout);
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(MESH_LIGHT_SHADER)
    }
}

pub struct MeshLightPlugin;

impl Plugin for MeshLightPlugin {
    fn build(&self, app: &mut App) {
        add_material::<MeshLitMaterial>(app, Some(MESH_LIGHT_FILE));
    }
}
