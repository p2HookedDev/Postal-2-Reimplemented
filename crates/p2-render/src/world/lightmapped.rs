use bevy::app::{App, Plugin};
use bevy::asset::Handle;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline, StandardMaterial};
use bevy::render::render_resource::{RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::shader::{Shader, ShaderDefVal, ShaderRef};

use crate::world::shader_layers::ShaderLayers;
use crate::gpu::shaders::add_material;
use crate::gpu::shaders::{LightSource, Mark, SkyKey, apply_marks};

pub type LightmappedMaterial = ExtendedMaterial<StandardMaterial, BakedLight>;

crate::world::shader_layers::layered_extension!(
    BakedLight
);

const LIGHTMAPPED_FILE: &str = "lightmapped.wesl";
const LIGHTMAPPED_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(LIGHTMAPPED_FILE);

impl MaterialExtension for BakedLight {
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        apply_marks(descriptor, key.mesh_key, key.bind_group_data, Mark::WORLD);
        let modern = key.bind_group_data.light == LightSource::Modern;
        if modern {
            crate::gpu::shaders::mark_cached_lamps(descriptor, layout);
        }
        // The specular slot carries the cached lamp visibility, which Bevy would otherwise sample as reflectance.
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.retain(|def| match def {
                ShaderDefVal::Bool(name, _) => name != "PBR_SPECULAR_TEXTURES_SUPPORTED" && !(modern && (name == "LIGHTMAP" || name == "MULTIPLE_LIGHTMAPS_IN_ARRAY")),
                _ => true,
            });
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(LIGHTMAPPED_SHADER)
    }
}

pub struct LightmappedPlugin;

impl Plugin for LightmappedPlugin {
    fn build(&self, app: &mut App) {
        add_material::<LightmappedMaterial>(app, Some(LIGHTMAPPED_FILE));
    }
}
