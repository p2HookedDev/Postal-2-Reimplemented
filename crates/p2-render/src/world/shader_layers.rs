use std::borrow::Cow;
use std::sync::Arc;

use bevy::asset::Handle;
use bevy::color::Color;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::math::{UVec4, Vec2, Vec4};
use bevy::pbr::StandardMaterial;
use bevy::reflect::Reflect;
use p2_assets::combiner::{Arg, MAX_STAGES, Source, StageOp, StageProgram};
use p2_assets::{Blending, FadeLayer, FrameBufferBlending, RenderState, StaticMesh, UvModifier, uv_matrix};
use p2_bevy_assets::library::{SpecularCoords, SpecularParams, StageInput};
use bevy::render::render_resource::ShaderType;

pub(crate) const STAGE_TEXTURES: usize = 8;
pub(crate) const STAGE_CUBE: u32 = STAGE_TEXTURES as u32 + 1;
const ARG_COMPLEMENT: u32 = 16;

// Match layer_types.wesl. Zero uses the ordinary lighting of the section.
const LIGHT_1X: u32 = 1;
const LIGHT_UNLIT: u32 = 2;
const SWITCHABLE: u32 = 4;

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct StageData {
    pub(crate) ops: UVec4,
    pub(crate) args: UVec4,
    pub(crate) u: Vec4,
    pub(crate) v: Vec4,
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct DecorationParams {
    pub(crate) color: u32,
    pub(crate) enabled: u32,
    pub(crate) fadeout_radius: Vec2,
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default, PartialEq)]
pub struct ShaderLayers {
    /// x detail UV scale, y its mip bias, z glow mode (1 staged, 2 moving, 3 base alpha, 4 separate mask), w 1 for an enabled detail image.
    pub detail: Vec4,
    /// Specular layer: x mode (0 none, 1 add, 2 times base alpha, 3 times z, 4 times emissive alpha), y 1 for world
    /// space (else camera space), z the constant mask, w coordinates (0 cube, 1 2D at env-map coordinates, 2 2D at
    /// base UV, 3 staged reflection).
    pub(crate) specular: Vec4,
    pub(crate) secondary_u: Vec4,
    pub(crate) secondary_v: Vec4,
    pub blend: Vec4,
    /// The flag tells a transparent black decoration from a plain mesh.
    pub(crate) decoration: DecorationParams,
    pub(crate) stage_count: u32,
    pub(crate) moving_row: u32,
    pub(crate) flags: u32,
    pub(crate) blend_cutoff: f32,
    pub(crate) factor: Vec4,
    pub(crate) base_u: Vec4,
    pub(crate) base_v: Vec4,
    pub(crate) stages: [StageData; MAX_STAGES],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum StageCoords {
    Inherited,
    /// The mesh's original stream before the section chooses its two UV sets.
    Stream(u8),
    CameraEnvMap,
    WorldEnvMap,
}

impl StageCoords {
    pub(crate) fn of(input: &StageInput) -> Self {
        Self::source(input.env_map, input.uv_stream)
    }

    pub(crate) fn above(state: &RenderState) -> Self {
        Self::source(state.combiner_env_map, state.combiner_uv_stream)
    }

    pub(crate) fn or(self, inherited: Self) -> Self {
        if self == Self::Inherited { inherited } else { self }
    }

    fn source(env_map: Option<u8>, stream: Option<u8>) -> Self {
        match (env_map, stream) {
            (Some(0), _) => Self::WorldEnvMap,
            (Some(_), _) => Self::CameraEnvMap,
            (None, Some(stream)) => Self::Stream(stream),
            (None, None) => Self::Inherited,
        }
    }

    // Must match `stage_uv` in `layer_bindings.wesl`, which knows two UV sets.
    pub(crate) fn code(self) -> u32 {
        match self {
            Self::Inherited | Self::Stream(0) => 0,
            Self::Stream(_) => 1,
            Self::CameraEnvMap => 2,
            Self::WorldEnvMap => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StageSlot {
    pub(crate) slot: u32,
    pub(crate) uv: Vec<UvModifier>,
    pub(crate) size: [f32; 2],
    pub(crate) coords: StageCoords,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum StageRole {
    Diffuse,
    Specular,
}

impl ShaderLayers {
    pub(crate) fn switchable(&self) -> bool {
        self.flags & SWITCHABLE != 0
    }

    pub(crate) fn mark_switchable(&mut self) {
        self.flags |= SWITCHABLE;
    }

    pub(crate) fn set_detail_quality(&mut self, quality: p2_bevy_assets::TextureQuality) {
        self.detail.y = quality.detail_mip_bias;
        self.detail.w = f32::from(u8::from(quality.detail_textures));
    }

    pub(crate) fn opacity_stage(&self) -> Option<(usize, usize)> {
        if self.stage_role() != Some(StageRole::Diffuse) {
            return None;
        }
        let stages = self.stages.get(..self.stage_count as usize)?;
        for (index, stage) in stages.iter().enumerate().rev() {
            let source = match stage.ops.y {
                op if op == StageOp::SelectArg1 as u32 => stage.args.z,
                op if op == StageOp::SelectArg2 as u32 => stage.args.w,
                _ => return None,
            };
            if source == Source::Current as u32 {
                continue;
            }
            if source == Source::Texture as u32 && stage.ops.w == 0 && (1..STAGE_CUBE).contains(&stage.ops.z) {
                return Some((index, stage.ops.z as usize - 1));
            }
            return None;
        }
        None
    }

    pub(crate) fn stage_role(&self) -> Option<StageRole> {
        (self.stage_count != 0).then_some(if self.specular.w == f32::from(SpecularCoords::Staged as u8) {
            StageRole::Specular
        } else {
            StageRole::Diffuse
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StageImages {
    pub(crate) role: StageRole,
    pub(crate) program: StageProgram<StageSlot>,
    pub(crate) textures: Vec<Handle<Image>>,
    pub(crate) cube: Option<Handle<Image>>,
    pub(crate) vertex_opacity: bool,
    /// Emissive alpha masks the staged colour itself, before lighting.
    pub(crate) glow_mask: bool,
}

pub(crate) fn white_with_alpha(mesh: &StaticMesh) -> Vec<[f32; 4]> {
    (0..mesh.positions.len()).map(|index| [1.0, 1.0, 1.0, f32::from(mesh.vertex_alpha(index)) / 255.0]).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Staged {
    pub(crate) images: Arc<StageImages>,
    pub(crate) outer_uv: Vec<UvModifier>,
    pub(crate) inherited: StageCoords,
    pub(crate) tint: [f32; 4],
}

pub(crate) fn uv_rows(modifiers: &[UvModifier], seconds: f64, size: [f32; 2]) -> (Vec4, Vec4) {
    let [[a, b, c], [d, e, f], _] = uv_matrix(modifiers, seconds, size);
    (Vec4::new(a, b, c, 0.0), Vec4::new(d, e, f, 0.0))
}

pub(crate) fn projected_uv_rows(modifiers: &[UvModifier], seconds: f64, size: [f32; 2]) -> (Vec4, Vec4) {
    let [u, v] = UvModifier::projected_rows(modifiers, seconds, size);
    (Vec4::from_array(u), Vec4::from_array(v))
}

pub(crate) fn divides(u: Vec4, v: Vec4) -> bool {
    u.w != 0.0 || v.w != 0.0
}

fn arg_code(arg: Arg) -> u32 {
    arg.source as u32 + if arg.complement { ARG_COMPLEMENT } else { 0 }
}

impl Staged {
    pub(crate) fn modifiers(&self, slot: &StageSlot) -> Vec<UvModifier> {
        UvModifier::inherited(&self.outer_uv, slot.coords != StageCoords::Inherited).chain(&slot.uv).copied().collect()
    }

    pub(crate) fn rows(&self, slot: &StageSlot, seconds: f64) -> (Vec4, Vec4) {
        let modifiers = self.modifiers(slot);
        if matches!(slot.coords.or(self.inherited), StageCoords::CameraEnvMap | StageCoords::WorldEnvMap) {
            return uv_rows(&modifiers, seconds, slot.size);
        }
        projected_uv_rows(&modifiers, seconds, slot.size)
    }

    fn data(&self) -> (u32, Vec4, [StageData; MAX_STAGES]) {
        let program = &self.images.program;
        let mut stages = [StageData::default(); MAX_STAGES];
        for (data, stage) in stages.iter_mut().zip(&program.stages) {
            let (u, v) = stage.texture.as_ref().map_or((Vec4::X, Vec4::Y), |slot| self.rows(slot, 0.0));
            let (slot, coords) = stage.texture.as_ref().map_or((0, 0), |slot| (slot.slot, slot.coords.or(self.inherited).code()));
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

    pub(crate) fn moving(&self) -> bool {
        !self.outer_uv.is_empty() || self.images.program.stages.iter().filter_map(|stage| stage.texture.as_ref()).any(|slot| !slot.uv.is_empty())
    }
}

#[derive(Reflect, Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PassState {
    /// Ordinary alpha and solid draws need no override.
    #[reflect(ignore)]
    pub(crate) blend: Option<FrameBufferBlending>,
    pub(crate) depth_write: Option<bool>,
    pub(crate) no_depth_test: bool,
    pub(crate) wire: bool,
}

pub(crate) fn blends_solid(state: &RenderState) -> bool {
    state.color_blend && matches!(state.blending, None | Some(Blending::Opaque | Blending::Masked))
}

impl PassState {
    pub(crate) fn of(state: &RenderState) -> Self {
        let blend = match state.frame_blend() {
            FrameBufferBlending::Overwrite | FrameBufferBlending::AlphaBlend | FrameBufferBlending::Invisible => None,
            mode => Some(mode),
        };
        let depth_write = state.depth.map(|depth| depth.write).or(blends_solid(state).then_some(true));
        Self { blend, depth_write, no_depth_test: state.depth.is_some_and(|depth| !depth.test), wire: state.wireframe }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkinColor {
    pub(crate) slot: usize,
    pub(crate) color: [u8; 4],
    pub(crate) two_sided: bool,
    pub(crate) alpha_blend: bool,
    pub(crate) actor: Option<(p2_handoff::ObjectId, Option<usize>)>,
}

impl SkinColor {
    pub(crate) const DEFAULT_MODIFIER: Self = Self { slot: 0, color: [255; 4], two_sided: true, alpha_blend: true, actor: None };
}

pub(crate) fn tinted(outer: [u8; 4], inner: Option<[u8; 4]>) -> [u8; 4] {
    inner.map_or(outer, |inner| std::array::from_fn(|i| p2_math::mul_byte_round(outer[i], inner[i])))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct OwnLook {
    pub color: Option<[u8; 4]>,
    /// The material's own `ColorModifier` replaces the colour of every modifier around it.
    pub color_modifier: bool,
    pub fixed_sides: Option<bool>,
    /// The alpha mode, cutoff and depth write under a skin that asks for alpha blending.
    pub blended: (AlphaMode, f32, Option<bool>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layers {
    pub(crate) detail: Option<Handle<Image>>,
    pub(crate) specular: Option<Handle<Image>>,
    pub(crate) flat_specular: Option<Handle<Image>>,
    pub(crate) params: ShaderLayers,
    pub(crate) premultiplied: bool,
    pub(crate) secondary_uv: Vec<UvModifier>,
    pub(crate) stages: Option<Staged>,
    pub(crate) pass: PassState,
    pub(crate) fade: Option<FadeLayer>,
    pub(crate) skin_color: Option<SkinColor>,
    pub(crate) own: OwnLook,
    pub(crate) static_light_1x: bool,
}

fn specular_vec4(params: SpecularParams) -> Vec4 {
    Vec4::new(f32::from(params.mode as u8), f32::from(u8::from(params.world)), params.constant, f32::from(params.coords as u8))
}

/// A later `FinalBlend` replaces the side flag. A bitmap only sets sides without a modifier.
pub(crate) fn fixed_sides(state: &RenderState) -> Option<bool> {
    if state.final_blend.is_some() {
        return Some(state.two_sided);
    }
    (state.two_sided && (state.color_modifier || state.static_light_1x.is_some())).then_some(true)
}

impl Layers {
    pub fn new(
        detail: Option<Handle<Image>>,
        scale: f32,
        specular: Option<(Handle<Image>, SpecularParams)>,
        mut specular_uv: Vec<UvModifier>,
        premultiplied: bool,
    ) -> Self {
        let scale = if detail.is_some() { scale } else { 0.0 };
        let shader_params = specular.as_ref().map_or(Vec4::ZERO, |(_, params)| specular_vec4(*params));
        let (specular, flat_specular) = match specular {
            Some((image, params)) if params.coords != SpecularCoords::Cube => {
                // Reflection vectors have a varying third coordinate. Only mesh UVs can use the two-row divisor.
                if params.coords == SpecularCoords::EnvMap {
                    specular_uv.retain(|uv| !matches!(uv, UvModifier::Projected { .. }));
                }
                (None, Some(image))
            }
            specular => (specular.map(|(image, _)| image), None),
        };
        let params = ShaderLayers {
            detail: Vec4::new(scale, 0.0, 0.0, 0.0),
            specular: shader_params,
            secondary_u: Vec4::X,
            secondary_v: Vec4::Y,
            ..ShaderLayers::default()
        };
        let secondary_uv = if flat_specular.is_some() { specular_uv } else { Vec::new() };
        Self { detail, specular, flat_specular, params, premultiplied, secondary_uv, stages: None, pass: PassState::default(), fade: None, skin_color: None, own: OwnLook::default(), static_light_1x: false }
    }

    pub(crate) fn with_moving_glow(mut self, modifiers: &[UvModifier]) -> Self {
        self.params.detail.z = 2.0;
        self.secondary_uv = modifiers.to_vec();
        self
    }

    pub(crate) fn with_stages(mut self, staged: Staged) -> Self {
        (self.params.stage_count, self.params.factor, self.params.stages) = staged.data();
        match staged.images.role {
            StageRole::Diffuse => {
                self.params.flags &= !LIGHT_1X;
                if self.params.flags & LIGHT_UNLIT == 0 && self.static_light_1x && self.params.stage_count as usize == MAX_STAGES {
                    self.params.flags |= LIGHT_1X;
                }
                self.params.detail.z = f32::from(u8::from(staged.images.glow_mask));
            }
            StageRole::Specular => {
                self.params.specular.w = f32::from(SpecularCoords::Staged as u8);
                self.specular = None;
                self.flat_specular = None;
                self.secondary_uv.clear();
            }
        }
        self.stages = Some(staged);
        self
    }

    pub(crate) fn diffuse_stages(&self) -> Option<&Staged> {
        self.stages.as_ref().filter(|staged| staged.images.role == StageRole::Diffuse)
    }

    pub(crate) fn for_state(detail: Option<Handle<Image>>, specular: Option<(Handle<Image>, SpecularParams)>, state: &RenderState) -> Self {
        // The extra passes still run when Diffuse supplies its own opacity.
        let pass = PassState::of(state);
        let premultiplied = state.shader_opacity && (state.glow.is_some() || state.specular.is_some()) && pass.blend.is_none();
        let mut layers = Self::new(detail, state.detail.as_ref().map_or(0.0, |detail| detail.scale), specular, state.specular_uv.clone(), premultiplied);
        if state.unlit {
            layers.params.flags |= LIGHT_UNLIT;
        }
        if state.switch.is_some() {
            layers.params.mark_switchable();
        }
        if let Some(mask) = state.glow_from_base {
            layers.params.detail.z = match mask {
                p2_assets::GlowMask::BaseAlpha => 3.0,
                p2_assets::GlowMask::TextureAlpha => 4.0,
            };
        }
        Self { pass, fade: state.fade, static_light_1x: state.static_light_1x == Some(true), ..layers }
    }

    pub(crate) fn keeps_vertex_alpha(&self) -> bool {
        self.params.switchable() || self.diffuse_stages().is_some()
    }

    pub(crate) fn vertex_colors<'a>(&self, colors: &'a [[f32; 4]], mesh: &StaticMesh) -> Cow<'a, [[f32; 4]]> {
        if !self.keeps_vertex_alpha() {
            return Cow::Borrowed(colors);
        }
        Cow::Owned(colors.iter().enumerate().map(|(index, &[r, g, b, _])| [r, g, b, f32::from(mesh.vertex_alpha(index)) / 255.0]).collect())
    }

    pub(crate) fn darkening(mut self) -> Self {
        self.params.blend.x = 1.0;
        self
    }

    pub fn lit(&self, mut material: StandardMaterial) -> StandardMaterial {
        if self.premultiplied && material.alpha_mode == AlphaMode::Blend {
            material.alpha_mode = AlphaMode::Premultiplied;
        }
        if let Some(staged) = self.diffuse_stages() {
            let [r, g, b, a] = staged.tint;
            material.base_color = Color::linear_rgba(r, g, b, a);
            material.base_color_texture = None;
        }
        material
    }

    pub(crate) fn images(&self) -> ([Option<Handle<Image>>; 3], [Option<Handle<Image>>; STAGE_TEXTURES], Option<Handle<Image>>) {
        let images = self.stages.as_ref().map(|staged| &staged.images);
        let textures = images.map_or(&[][..], |images| images.textures.as_slice());
        (
            [self.detail.clone(), self.specular.clone(), self.flat_specular.clone()],
            std::array::from_fn(|slot| textures.get(slot).cloned()),
            images.and_then(|images| images.cube.clone()),
        )
    }

    pub(crate) fn key(&self) -> String {
        let id = |image: &Option<Handle<Image>>| image.as_ref().map(Handle::id);
        let (layers, stage_textures, stage_cube) = self.images();
        let layers = layers.iter().map(id).collect::<Vec<_>>();
        let stage_textures = stage_textures.iter().map(id).collect::<Vec<_>>();
        let tint = self.stages.as_ref().map(|staged| staged.tint);
        let skin = self.skin_color.filter(|skin| self.params.switchable() || skin.actor.is_some()).map(|skin| (skin, self.own));
        format!("{layers:?} {:?} {} {:?} {stage_textures:?} {:?} {tint:?} {:?} {:?} {skin:?}", self.params, self.premultiplied, self.secondary_uv, id(&stage_cube), self.pass, self.fade)
    }
}

/// Bindless needs every material reading `LayerIndices` to hold the same slots (bindings 100-139).
macro_rules! layered_material {
    ($(#[$attr:meta])* $name:ident { $($field:tt)* }) => {
        #[derive(bevy::asset::Asset, bevy::render::render_resource::AsBindGroup, bevy::reflect::Reflect, Debug, Clone, Default)]
        $(#[$attr])*
        #[bindless(index_table(range(100..140), binding(108)))]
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
            pub decal_bins: bevy::asset::Handle<bevy::render::storage::ShaderBuffer>,
            #[storage(135, read_only, binding_array(154))]
            pub modern_flags: bevy::asset::Handle<bevy::render::storage::ShaderBuffer>,
            pub modern: crate::gpu::shaders::ModernKey,
            pub sky: bool,
            pub pass: crate::world::shader_layers::PassState,
        }

        crate::lighting::lamps::lamp_bound!($name);
        crate::modern::modern_bound!($name);

        impl $name {
            pub(crate) fn stage_images(&self) -> [&Option<bevy::asset::Handle<bevy::image::Image>>; crate::world::shader_layers::STAGE_TEXTURES] {
                [&self.stage_0, &self.stage_1, &self.stage_2, &self.stage_3, &self.stage_4, &self.stage_5, &self.stage_6, &self.stage_7]
            }

            pub fn with_images(mut self, layers: &crate::world::shader_layers::Layers) -> Self {
                if layers.detail.is_some() {
                    self.layers.set_detail_quality(p2_bevy_assets::texture_quality());
                } else {
                    self.layers.detail.w = 0.0;
                }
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
            #[cfg_attr(test, derive(PartialEq))]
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
                let key @ Self { mirror, .. } = Self { pass: extension.pass, ..Self::of_layers(extension.sky, extension.modern, &extension.layers) };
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
#[path = "../../../p2-tests/unit/p2-render/world/shader_layers.rs"]
mod tests;
