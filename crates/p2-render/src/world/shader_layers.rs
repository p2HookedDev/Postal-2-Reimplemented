use std::borrow::Cow;
use std::sync::Arc;

use bevy::asset::Handle;
use bevy::color::Color;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::math::{UVec4, Vec4};
use bevy::pbr::StandardMaterial;
use bevy::reflect::Reflect;
use p2_assets::combiner::{Arg, MAX_STAGES, StageProgram};
use p2_assets::{FadeLayer, RenderState, StaticMesh, UvModifier, uv_matrix};
use p2_bevy_assets::library::{SpecularCoords, SpecularParams, StageInput};
use bevy::render::render_resource::ShaderType;

pub const DETAIL_MIP_BIAS: f32 = -0.5;
pub const STAGE_TEXTURES: usize = 8;
pub const STAGE_CUBE: u32 = STAGE_TEXTURES as u32 + 1;
const ARG_COMPLEMENT: u32 = 16;

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default, PartialEq)]
pub struct StageData {
    pub ops: UVec4,
    pub args: UVec4,
    pub u: Vec4,
    pub v: Vec4,
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default, PartialEq)]
pub struct ShaderLayers {
    /// x detail UV scale (0 none), y its mip bias, z modern flag (1 on, 0 retail), w 1 while detail is set off.
    pub detail: Vec4,
    /// Specular layer: x mode (0 none, 1 add, 2 times base alpha, 3 times z, 4 times emissive alpha), y 1 for world
    /// space (else camera space), z the constant mask, w coordinates (0 cube, 1 2D at env-map coordinates, 2 2D at
    /// base UV).
    pub specular: Vec4,
    pub specular_u: Vec4,
    pub specular_v: Vec4,
    pub blend: Vec4,
    pub stage_count: u32,
    pub moving_row: u32,
    pub static_light_1x: u32,
    /// The texture factor in display space.
    pub factor: Vec4,
    pub base_u: Vec4,
    pub base_v: Vec4,
    pub stages: [StageData; MAX_STAGES],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StageCoords {
    Stream0 = 0,
    Stream1 = 1,
    CameraEnvMap = 2,
    WorldEnvMap = 3,
}

impl StageCoords {
    /// `EnvMapType` 0 is world space, anything else camera space; streams past 1 read stream 1.
    pub fn of(input: &StageInput) -> Self {
        match (input.env_map, input.uv_stream) {
            (Some(0), _) => Self::WorldEnvMap,
            (Some(_), _) => Self::CameraEnvMap,
            (None, Some(1..)) => Self::Stream1,
            (None, _) => Self::Stream0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StageSlot {
    pub slot: u32,
    pub uv: Vec<UvModifier>,
    pub size: [f32; 2],
    pub coords: StageCoords,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StageImages {
    pub program: StageProgram<StageSlot>,
    pub textures: Vec<Handle<Image>>,
    pub cube: Option<Handle<Image>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Staged {
    pub images: Arc<StageImages>,
    pub outer_uv: Vec<UvModifier>,
    pub tint: [f32; 4],
}

pub fn uv_rows(modifiers: &[UvModifier], seconds: f64, size: [f32; 2]) -> (Vec4, Vec4) {
    let [[a, b, c], [d, e, f], _] = uv_matrix(modifiers, seconds, size);
    (Vec4::new(a, b, c, 0.0), Vec4::new(d, e, f, 0.0))
}

pub fn projected_uv_rows(modifiers: &[UvModifier], seconds: f64, size: [f32; 2]) -> (Vec4, Vec4) {
    let [u, v] = UvModifier::projected_rows(modifiers, seconds, size);
    (Vec4::from_array(u), Vec4::from_array(v))
}

pub fn divides(u: Vec4, v: Vec4) -> bool {
    u.w != 0.0 || v.w != 0.0
}

fn arg_code(arg: Arg) -> u32 {
    arg.source as u32 + if arg.complement { ARG_COMPLEMENT } else { 0 }
}

impl Staged {
    pub fn rows(&self, slot: &StageSlot, seconds: f64) -> (Vec4, Vec4) {
        let modifiers: Vec<UvModifier> = self.outer_uv.iter().chain(&slot.uv).copied().collect();
        if matches!(slot.coords, StageCoords::CameraEnvMap | StageCoords::WorldEnvMap) {
            return uv_rows(&modifiers, seconds, slot.size);
        }
        projected_uv_rows(&modifiers, seconds, slot.size)
    }

    fn data(&self) -> (u32, Vec4, [StageData; MAX_STAGES]) {
        let program = &self.images.program;
        let mut stages = [StageData::default(); MAX_STAGES];
        for (data, stage) in stages.iter_mut().zip(&program.stages) {
            let (u, v) = stage.texture.as_ref().map_or((Vec4::X, Vec4::Y), |slot| self.rows(slot, 0.0));
            let (slot, coords) = stage.texture.as_ref().map_or((0, 0), |slot| (slot.slot, slot.coords as u32));
            *data = StageData {
                ops: UVec4::new(stage.color.op as u32, stage.alpha.op as u32, slot, coords),
                args: UVec4::new(arg_code(stage.color.arg1), arg_code(stage.color.arg2), arg_code(stage.alpha.arg1), arg_code(stage.alpha.arg2)),
                u,
                v,
            };
        }
        let factor = program.factor.map_or(Vec4::ONE, |color| Vec4::from_array(color.map(|c| f32::from(c) / 255.0)));
        (program.stages.len() as u32, factor, stages)
    }

    pub fn moving(&self) -> bool {
        !self.outer_uv.is_empty() || self.images.program.stages.iter().filter_map(|stage| stage.texture.as_ref()).any(|slot| !slot.uv.is_empty())
    }
}

#[derive(Reflect, Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PassState {
    pub depth_write: Option<bool>,
    pub no_depth_test: bool,
    pub wire: bool,
}

impl PassState {
    pub fn of(state: &RenderState) -> Self {
        Self { depth_write: state.depth.map(|depth| depth.write), no_depth_test: state.depth.is_some_and(|depth| !depth.test), wire: state.wireframe }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layers {
    pub detail: Option<Handle<Image>>,
    pub specular: Option<Handle<Image>>,
    pub flat_specular: Option<Handle<Image>>,
    pub params: ShaderLayers,
    pub premultiplied: bool,
    pub specular_uv: Vec<UvModifier>,
    pub stages: Option<Staged>,
    pub pass: PassState,
    pub fade: Option<FadeLayer>,
    pub static_light_1x: bool,
}

fn specular_vec4(params: SpecularParams) -> Vec4 {
    Vec4::new(f32::from(params.mode as u8), f32::from(u8::from(params.world)), params.constant, f32::from(params.coords as u8))
}

impl Layers {
    pub fn new(
        detail: Option<Handle<Image>>,
        scale: f32,
        specular: Option<(Handle<Image>, SpecularParams)>,
        specular_uv: Vec<UvModifier>,
        premultiplied: bool,
    ) -> Self {
        let scale = if detail.is_some() { scale } else { 0.0 };
        let shader_params = specular.as_ref().map_or(Vec4::ZERO, |(_, params)| specular_vec4(*params));
        let (specular, flat_specular) = match specular {
            Some((image, params)) if params.coords != SpecularCoords::Cube => (None, Some(image)),
            specular => (specular.map(|(image, _)| image), None),
        };
        let params = ShaderLayers {
            detail: Vec4::new(scale, DETAIL_MIP_BIAS, 0.0, f32::from(u8::from(!p2_bevy_assets::texture_quality().detail_textures))),
            specular: shader_params,
            specular_u: Vec4::X,
            specular_v: Vec4::Y,
            ..ShaderLayers::default()
        };
        let specular_uv = if flat_specular.is_some() { specular_uv } else { Vec::new() };
        Self { detail, specular, flat_specular, params, premultiplied, specular_uv, stages: None, pass: PassState::default(), fade: None, static_light_1x: false }
    }

    pub fn with_stages(mut self, staged: Staged) -> Self {
        (self.params.stage_count, self.params.factor, self.params.stages) = staged.data();
        self.params.static_light_1x = u32::from(self.static_light_1x && self.params.stage_count as usize == MAX_STAGES);
        self.stages = Some(staged);
        self
    }

    pub fn for_state(detail: Option<Handle<Image>>, specular: Option<(Handle<Image>, SpecularParams)>, state: &RenderState) -> Self {
        let premultiplied = state.opacity.is_some() && (state.glow.is_some() || state.specular.is_some());
        let layers = Self::new(detail, state.detail.as_ref().map_or(0.0, |detail| detail.scale), specular, state.specular_uv.clone(), premultiplied);
        Self { pass: PassState::of(state), fade: state.fade, static_light_1x: state.static_light_1x == Some(true), ..layers }
    }

    pub fn vertex_colors<'a>(&self, colors: &'a [[f32; 4]], mesh: &StaticMesh) -> Cow<'a, [[f32; 4]]> {
        if self.stages.is_none() {
            return Cow::Borrowed(colors);
        }
        Cow::Owned(colors.iter().enumerate().map(|(index, &[r, g, b, _])| [r, g, b, f32::from(mesh.vertex_alpha(index)) / 255.0]).collect())
    }

    pub fn darkening(mut self) -> Self {
        self.params.blend.x = 1.0;
        self
    }

    pub fn lit(&self, mut material: StandardMaterial) -> StandardMaterial {
        if self.premultiplied && material.alpha_mode == AlphaMode::Blend {
            material.alpha_mode = AlphaMode::Premultiplied;
        }
        if let Some(staged) = &self.stages {
            let [r, g, b, a] = staged.tint;
            material.base_color = Color::linear_rgba(r, g, b, a);
            material.base_color_texture = None;
        }
        material
    }

    pub fn images(&self) -> ([Option<Handle<Image>>; 3], [Option<Handle<Image>>; STAGE_TEXTURES], Option<Handle<Image>>) {
        let images = self.stages.as_ref().map(|staged| &staged.images);
        let textures = images.map_or(&[][..], |images| images.textures.as_slice());
        (
            [self.detail.clone(), self.specular.clone(), self.flat_specular.clone()],
            std::array::from_fn(|slot| textures.get(slot).cloned()),
            images.and_then(|images| images.cube.clone()),
        )
    }

    pub fn key(&self) -> String {
        let id = |image: &Option<Handle<Image>>| image.as_ref().map(Handle::id);
        let (layers, stage_textures, stage_cube) = self.images();
        let layers = layers.iter().map(id).collect::<Vec<_>>();
        let stage_textures = stage_textures.iter().map(id).collect::<Vec<_>>();
        let tint = self.stages.as_ref().map(|staged| staged.tint);
        format!("{layers:?} {:?} {} {:?} {stage_textures:?} {:?} {tint:?} {:?} {:?}", self.params, self.premultiplied, self.specular_uv, id(&stage_cube), self.pass, self.fade)
    }
}

/// Bindless needs every material reading `LayerIndices` to hold the same slots (bindings 100-141).
macro_rules! layered_material {
    ($(#[$attr:meta])* $name:ident { $($field:tt)* }) => {
        #[derive(bevy::asset::Asset, bevy::render::render_resource::AsBindGroup, bevy::reflect::Reflect, Debug, Clone, Default)]
        $(#[$attr])*
        #[bindless(index_table(range(100..142), binding(108)))]
        #[bind_group_data(SkyKey)]
        pub struct $name {
            $($field)*
            #[texture(101)]
            #[sampler(102)]
            pub detail: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(103, dimension = "cube")]
            #[sampler(104)]
            pub specular: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(105)]
            #[sampler(106)]
            pub flat_specular: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(111)]
            #[sampler(112)]
            pub stage_0: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(113)]
            #[sampler(114)]
            pub stage_1: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(115)]
            #[sampler(116)]
            pub stage_2: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(117)]
            #[sampler(118)]
            pub stage_3: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(119)]
            #[sampler(120)]
            pub stage_4: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(121)]
            #[sampler(122)]
            pub stage_5: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(123)]
            #[sampler(124)]
            pub stage_6: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(125)]
            #[sampler(126)]
            pub stage_7: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(127, dimension = "cube")]
            #[sampler(128)]
            pub stage_cube: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[texture(129)]
            pub moving: Option<bevy::asset::Handle<bevy::image::Image>>,
            #[storage(136, read_only, binding_array(150))]
            pub lamp_book: bevy::asset::Handle<bevy::render::storage::ShaderBuffer>,
            #[storage(137, read_only, binding_array(151))]
            pub lamp_lists: bevy::asset::Handle<bevy::render::storage::ShaderBuffer>,
            #[storage(138, read_only, binding_array(152))]
            pub lamp_states: bevy::asset::Handle<bevy::render::storage::ShaderBuffer>,
            #[storage(139, read_only, binding_array(153))]
            pub mover_tiles: bevy::asset::Handle<bevy::render::storage::ShaderBuffer>,
            #[storage(140, read_only, binding_array(154))]
            pub direction_cells: bevy::asset::Handle<bevy::render::storage::ShaderBuffer>,
            #[storage(141, read_only, binding_array(155))]
            pub decal_bins: bevy::asset::Handle<bevy::render::storage::ShaderBuffer>,
            pub sky: bool,
            pub pass: crate::world::shader_layers::PassState,
        }

        crate::lighting::lamps::lamp_bound!($name);

        impl $name {
            pub fn with_images(self, layers: &crate::world::shader_layers::Layers) -> Self {
                let ([detail, specular, flat_specular], [stage_0, stage_1, stage_2, stage_3, stage_4, stage_5, stage_6, stage_7], stage_cube) = layers.images();
                Self { detail, specular, flat_specular, stage_0, stage_1, stage_2, stage_3, stage_4, stage_5, stage_6, stage_7, stage_cube, pass: layers.pass, ..self }
            }
        }
    };
}
pub(crate) use layered_material;

macro_rules! layered_extension {
    ($(#[$doc:meta])* $name:ident) => {
        crate::world::shader_layers::layered_material!(
            $(#[$doc])*
            #[data(100, ShaderLayers, binding_array(107))]
            $name {
                pub layers: crate::world::shader_layers::ShaderLayers,
            }
        );

        impl $name {
            pub fn new(layers: &crate::world::shader_layers::Layers) -> Self {
                Self { layers: layers.params, ..Self::default() }.with_images(layers)
            }
        }

        impl From<&$name> for SkyKey {
            fn from(extension: &$name) -> Self {
                let key @ Self { mirror, .. } = Self { pass: extension.pass, ..Self::of_layers(extension.sky, &extension.layers) };
                let glass = mirror && crate::world::material_class::class_of(&extension.layers) == p2_assets::SurfaceClass::TileOrGlass;
                Self { glass, ..key }
            }
        }

        impl From<&$name> for crate::world::shader_layers::ShaderLayers {
            fn from(extension: &$name) -> Self {
                extension.layers
            }
        }
    };
}
pub(crate) use layered_extension;

#[cfg(test)]
mod tests {
    use p2_assets::combiner::{Combine, Stage};

    use super::*;

    fn staged(count: usize) -> Staged {
        let stage = Stage { texture: None, color: Combine::PASS, alpha: Combine::PASS };
        let program = StageProgram { stages: vec![stage; count], factor: None };
        Staged { images: Arc::new(StageImages { program, textures: Vec::new(), cube: None }), outer_uv: Vec::new(), tint: [1.0; 4] }
    }

    #[test]
    fn a_shader_lights_at_1x_only_when_its_diffuse_fills_every_stage() {
        let lit = |flag: Option<bool>, count: usize| {
            let state = RenderState { static_light_1x: flag, ..RenderState::default() };
            Layers::for_state(None, None, &state).with_stages(staged(count)).params.static_light_1x
        };
        assert_eq!(lit(Some(true), MAX_STAGES), 1);
        assert_eq!(lit(Some(true), MAX_STAGES - 1), 0);
        assert_eq!(lit(Some(false), MAX_STAGES), 0);
        assert_eq!(lit(None, MAX_STAGES), 0);
    }

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(StageData as "StageData" in crate::gpu::shaders::LAYER_TYPES_FILE, { ops, args, u, v });
        shader_layout!(ShaderLayers as "ShaderLayers" in crate::gpu::shaders::LAYER_TYPES_FILE, { detail, specular, specular_u, specular_v, blend, stage_count, moving_row, static_light_1x, factor, base_u, base_v, stages });
    }
}
