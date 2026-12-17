use bevy::asset::{Asset, Handle};
use bevy::image::Image;
use bevy::math::{Mat3, Quat, UVec4, Vec3, Vec4};
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline, StandardMaterial};
use bevy::reflect::Reflect;
use bevy::render::render_resource::{AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::{Shader, ShaderRef};

use crate::gpu::shaders::{Mark, ModernKey, SkyKey, apply_marks, is_alpha_blend, keep_destination_alpha, stage_defs};
use crate::world::shader_layers::{Layers, ShaderLayers};

pub const MAX_LAYERS: usize = 8;

pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainLayers>;

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainPassLayer {
    pub texture: Handle<Image>,
    pub(crate) alpha_map: Handle<Image>,
    pub(crate) matrix: [[f32; 4]; 4],
}

pub(crate) fn one_pass(layers: usize, shader_layers: bool) -> bool {
    (1..=MAX_LAYERS).contains(&layers) && !shader_layers
}

pub(crate) fn bevy_uv_rows(matrix: &[[f32; 4]; 4], center: Vec3) -> [Vec4; 2] {
    [0, 1].map(|c| {
        let row = Vec3::from(p2_bevy_assets::to_bevy([matrix[0][c], matrix[1][c], matrix[2][c]]));
        row.extend(matrix[3][c] + row.dot(center))
    })
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default, PartialEq)]
pub struct TerrainParams {
    pub u: [Vec4; MAX_LAYERS],
    pub v: [Vec4; MAX_LAYERS],
    pub count: UVec4,
    pub sky_eye: Vec4,
    pub sky_turn: [Vec4; 3],
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
#[data(100, TerrainParams, binding_array(133))]
#[bindless(index_table(range(100..140), binding(134)))]
#[bind_group_data(SkyKey)]
pub struct TerrainLayers {
    pub params: TerrainParams,
    #[texture(101)]
    #[sampler(102)]
    pub texture_0: Option<Handle<Image>>,
    #[texture(103)]
    #[sampler(104)]
    pub texture_1: Option<Handle<Image>>,
    #[texture(105)]
    #[sampler(106)]
    pub texture_2: Option<Handle<Image>>,
    #[texture(107)]
    #[sampler(108)]
    pub texture_3: Option<Handle<Image>>,
    #[texture(109)]
    #[sampler(110)]
    pub texture_4: Option<Handle<Image>>,
    #[texture(111)]
    #[sampler(112)]
    pub texture_5: Option<Handle<Image>>,
    #[texture(113)]
    #[sampler(114)]
    pub texture_6: Option<Handle<Image>>,
    #[texture(115)]
    #[sampler(116)]
    pub texture_7: Option<Handle<Image>>,
    #[texture(119)]
    #[sampler(120)]
    pub alpha_map_1: Option<Handle<Image>>,
    #[texture(121)]
    #[sampler(122)]
    pub alpha_map_2: Option<Handle<Image>>,
    #[texture(123)]
    #[sampler(124)]
    pub alpha_map_3: Option<Handle<Image>>,
    #[texture(125)]
    #[sampler(126)]
    pub alpha_map_4: Option<Handle<Image>>,
    #[texture(127)]
    #[sampler(128)]
    pub alpha_map_5: Option<Handle<Image>>,
    #[texture(129)]
    #[sampler(130)]
    pub alpha_map_6: Option<Handle<Image>>,
    #[texture(131)]
    #[sampler(132)]
    pub alpha_map_7: Option<Handle<Image>>,
    #[storage(136, read_only, binding_array(150))]
    pub lamp_book: Handle<ShaderBuffer>,
    #[storage(137, read_only, binding_array(151))]
    pub lamp_lists: Handle<ShaderBuffer>,
    #[storage(138, read_only, binding_array(152))]
    pub lamp_states: Handle<ShaderBuffer>,
    #[storage(139, read_only, binding_array(153))]
    pub decal_bins: Handle<ShaderBuffer>,
    #[storage(135, read_only, binding_array(154))]
    pub modern_flags: Handle<ShaderBuffer>,
    pub modern: ModernKey,
    pub sky: bool,
}

impl TerrainLayers {
    pub(crate) fn new(layers: &[TerrainPassLayer], center: Vec3) -> Self {
        let layers = &layers[..layers.len().min(MAX_LAYERS)];
        let mut params = TerrainParams { count: UVec4::new(layers.len() as u32, 0, 0, 0), ..TerrainParams::default() };
        for (k, layer) in layers.iter().enumerate() {
            [params.u[k], params.v[k]] = bevy_uv_rows(&layer.matrix, center);
        }
        let texture = |k: usize| layers.get(k).map(|layer| layer.texture.clone());
        let alpha_map = |k: usize| layers.get(k).map(|layer| layer.alpha_map.clone());
        Self {
            params,
            texture_0: texture(0),
            texture_1: texture(1),
            texture_2: texture(2),
            texture_3: texture(3),
            texture_4: texture(4),
            texture_5: texture(5),
            texture_6: texture(6),
            texture_7: texture(7),
            alpha_map_1: alpha_map(1),
            alpha_map_2: alpha_map(2),
            alpha_map_3: alpha_map(3),
            alpha_map_4: alpha_map(4),
            alpha_map_5: alpha_map(5),
            alpha_map_6: alpha_map(6),
            alpha_map_7: alpha_map(7),
            sky: false,
            ..Self::default()
        }
    }

    pub(crate) fn in_sky(mut self, (eye, turn): (Vec3, Quat)) -> Self {
        let turn = Mat3::from_quat(turn);
        self.params.sky_eye = eye.extend(1.0);
        self.params.sky_turn = [turn.x_axis, turn.y_axis, turn.z_axis].map(|column| column.extend(0.0));
        self.sky = true;
        self
    }
}

impl From<&TerrainLayers> for SkyKey {
    fn from(extension: &TerrainLayers) -> Self {
        Self::of_modern(extension.sky, extension.modern)
    }
}

crate::lighting::lamps::lamp_bound!(TerrainLayers);
crate::modern::modern_bound!(TerrainLayers);

impl From<&TerrainLayers> for TerrainParams {
    fn from(extension: &TerrainLayers) -> Self {
        extension.params
    }
}

pub(crate) const TERRAIN_FILE: &str = "terrain.wesl";
pub(crate) const TERRAIN_INDICES: &str = "TERRAIN_INDICES";
const TERRAIN_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(TERRAIN_FILE);

impl MaterialExtension for TerrainLayers {
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        apply_marks(descriptor, key.mesh_key, key.bind_group_data, Mark::TERRAIN);
        stage_defs(descriptor, TERRAIN_INDICES.into());
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(TERRAIN_SHADER)
    }
}

pub type TerrainLayerMaterial = ExtendedMaterial<StandardMaterial, TerrainLayer>;

crate::world::shader_layers::layered_material!(
    #[data(100, ShaderLayers, binding_array(107))]
    TerrainLayer {
        pub layers: ShaderLayers,
        #[texture(109)]
        #[sampler(110)]
        pub alpha_map: Option<Handle<Image>>,
    }
);

impl TerrainLayer {
    pub(crate) fn new(alpha_map: Handle<Image>, layers: &Layers) -> Self {
        Self { layers: layers.params, alpha_map: Some(alpha_map), ..Self::default() }.with_images(layers)
    }
}

impl From<&TerrainLayer> for ShaderLayers {
    fn from(extension: &TerrainLayer) -> Self {
        extension.layers
    }
}

impl From<&TerrainLayer> for SkyKey {
    fn from(extension: &TerrainLayer) -> Self {
        Self { pass: extension.pass, ..Self::of_layers(extension.sky, extension.modern, &extension.layers) }
    }
}

pub(crate) const TERRAIN_LAYER_FILE: &str = "terrain_layer.wesl";
const TERRAIN_LAYER_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(TERRAIN_LAYER_FILE);

impl MaterialExtension for TerrainLayer {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(TERRAIN_LAYER_SHADER)
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.push("TERRAIN_LAYER".into());
        }
        apply_marks(descriptor, key.mesh_key, key.bind_group_data, Mark::TERRAIN_LAYER);
        if key.bind_group_data.mirror && is_alpha_blend(key.mesh_key) {
            keep_destination_alpha(descriptor);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sectors_past_the_layer_limit_or_with_shader_layers_keep_their_passes() {
        assert!(one_pass(1, false));
        assert!(one_pass(MAX_LAYERS, false));
        assert!(!one_pass(MAX_LAYERS + 1, false));
        assert!(!one_pass(3, true));
        assert!(!one_pass(0, false));
    }

    #[test]
    fn the_uv_rows_give_the_cpu_layer_uv() {
        let matrix = [[0.01, 0.002, 0.0, 0.0], [-0.003, 0.02, 0.0, 0.0], [0.004, -0.005, 0.0, 0.0], [0.25, -0.75, 0.0, 1.0]];
        let center = Vec3::new(1200.0, -300.0, 4500.0);
        let [u, v] = bevy_uv_rows(&matrix, center);
        for [x, y, z] in [[0.0, 0.0, 0.0], [5120.0, -2048.0, 312.0], [-700.5, 64.0, -1300.0]] {
            let cpu = [0, 1].map(|c| x * matrix[0][c] + y * matrix[1][c] + z * matrix[2][c] + matrix[3][c]);
            let p = Vec3::from(p2_bevy_assets::to_bevy([x, y, z])) - center;
            let gpu = [u.truncate().dot(p) + u.w, v.truncate().dot(p) + v.w];
            for c in 0..2 {
                assert!((gpu[c] - cpu[c]).abs() < 1e-3, "{gpu:?} {cpu:?}");
            }
        }
    }

    #[test]
    fn layers_fill_in_order_and_the_first_takes_no_alpha_map() {
        let a: Handle<Image> = bevy::asset::uuid_handle!("0b6f1c2e-5d4a-4e3b-9c8d-1a2b3c4d5e01");
        let b: Handle<Image> = bevy::asset::uuid_handle!("0b6f1c2e-5d4a-4e3b-9c8d-1a2b3c4d5e02");
        let c: Handle<Image> = bevy::asset::uuid_handle!("0b6f1c2e-5d4a-4e3b-9c8d-1a2b3c4d5e03");
        let layer = |texture: &Handle<Image>, alpha_map: &Handle<Image>| TerrainPassLayer {
            texture: texture.clone(),
            alpha_map: alpha_map.clone(),
            matrix: [[0.0; 4]; 4],
        };
        let layers = [layer(&a, &b), layer(&b, &c), layer(&c, &a)];
        let material = TerrainLayers::new(&layers, Vec3::ZERO);
        assert_eq!(material.params.count.x, 3);
        assert_eq!(material.texture_2, Some(c.clone()));
        assert_eq!(material.texture_3, None);
        assert_eq!(material.alpha_map_1, Some(c));
        let many = vec![layer(&a, &b); MAX_LAYERS + 2];
        assert_eq!(TerrainLayers::new(&many, Vec3::ZERO).params.count.x, MAX_LAYERS as u32);
    }

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(TerrainParams as "TerrainParams" in TERRAIN_FILE, { u, v, count, sky_eye, sky_turn });
    }
}
