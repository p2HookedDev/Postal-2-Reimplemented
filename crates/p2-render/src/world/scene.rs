use crate::world::components::{FollowActor, StaticMeshLod};
use crate::world::level_collision::{FixedCut, FixedSwitch, StaticCollision};
use std::borrow::Cow;
use std::sync::Arc;


use bevy::asset::Handle;
use bevy::camera::visibility::VisibilityRange;
use bevy::color::LinearRgba;
use bevy::ecs::prelude::Component;
use bevy::ecs::message::Message;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::math::{Quat, Vec3};
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::mesh::Mesh;
use bevy::transform::components::Transform;
use p2_assets::{Blending, FrameBufferBlending, RenderState, UvModifier};
use p2_math::Bounds;

use crate::lighting::actor_light::{ActorLit, LightEnvironment};
use crate::world::components::FollowBone;
use crate::world::shader_layers::{DecorationParams, Layers, OwnLook, PassState, SkinColor, StageCoords, StageImages, StageRole, Staged, blends_solid, fixed_sides, tinted};
use crate::world::terrain_material::TerrainPassLayer;
use p2_render_cpu::AntiportalActor;
use p2_handoff::ObjectId;
use crate::world::material_class::with_class;

pub struct ModelView {
    pub sections: Vec<SectionView>,
    pub instances: Vec<Transform>,
    pub zone: Option<ZoneCulled>,
    pub casts: bool,
}

#[derive(Component)]
pub struct LayeredByZone;

#[derive(Component, Clone)]
pub struct ZoneCulled {
    pub zones: Vec<u8>,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub only_from: Option<Vec<u8>>,
}

pub struct MovingModel<F> {
    pub sections: Vec<SectionView>,
    pub transform: Transform,
    pub follow: F,
    pub lit: Option<ActorLit>,
    pub lod: Option<StaticMeshLod>,
    pub only_from: Option<Vec<u8>>,
    pub fixed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoneFog {
    pub color: [u8; 3],
    pub start: f32,
    pub end: f32,
    pub clear: bool,
}

pub struct Scene {
    pub models: Vec<ModelView>,
    pub placements: crate::world::placements::FixedPlacements,
    pub center: Vec3,
    pub sky: Option<Sky>,
    pub start: Option<(Vec3, i32)>,
    pub collision: Option<StaticCollision>,
    pub fogs: Vec<Option<ZoneFog>>,
    pub actors: Vec<MovingModel<FollowActor>>,
    pub attachments: Vec<MovingModel<FollowBone>>,
    pub lighting: Option<Arc<LightEnvironment>>,
    pub light_bakes: Option<Arc<crate::lighting::lamps::LightBakes>>,
    pub antiportals: Vec<AntiportalActor>,
    pub light_maps: Vec<Option<Handle<Image>>>,
    pub shadow_surfaces: Arc<[crate::lighting::lamps::grid::ShadowSurface]>,
    pub child_scenes: Vec<crate::world::view::ChildView>,
}

pub struct Sky {
    pub zone: u8,
    pub position: Vec3,
    pub rotation: Quat,
    pub models: Vec<ModelView>,
}

#[derive(Message)]
pub enum SceneChange {
    Show(Box<Scene>),
    Clear,
}

#[derive(Message)]
pub struct ZoneFogs(pub Vec<Option<ZoneFog>>);

#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct SkyPlace {
    pub zone: u8,
    pub position: Vec3,
    pub rotation: Quat,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WarpLink {
    pub zone: u8,
    pub this_side: [p2_math::Vector; 4],
    pub other_side: [p2_math::Vector; 4],
    pub far_zone: u8,
}

#[derive(Message)]
pub struct WarpLinks(pub Vec<WarpLink>);

#[derive(Clone, Default)]
pub struct MaterialImages {
    pub image: Handle<Image>,
    pub glow: Option<Handle<Image>>,
    pub detail: Option<Handle<Image>>,
    pub specular: Option<(Handle<Image>, p2_bevy_assets::library::SpecularParams)>,
    pub stages: Option<Arc<StageImages>>,
    pub state: RenderState,
    pub skin: Option<SkinColor>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorldPassUse {
    Drawn,
    CastOnly,
}

#[derive(Clone)]
pub struct SectionView {
    pub mesh: Handle<Mesh>,
    pub texture: Option<Handle<Image>>,
    pub glow: Option<Handle<Image>>,
    pub layers: Layers,
    pub alpha_mode: AlphaMode,
    pub no_scene_lights: bool,
    pub fullbright: bool,
    pub lightmap: Option<Handle<Image>>,
    pub two_sided: bool,
    pub uv: Vec<UvModifier>,
    pub skin: Option<Skin>,
    pub tint: [f32; 4],
    pub alpha_map: Option<Handle<Image>>,
    pub terrain: Vec<TerrainPassLayer>,
    pub chunks: Option<Arc<[crate::world::world_pass::Chunk]>>,
    pub world_pass: WorldPassUse,
    pub bsp_node: Option<usize>,
    pub source: SectionSource,
    pub terrain_layer: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SectionSource {
    LevelBsp,
    Fixed(ObjectId),
    Other,
}

#[derive(Clone)]
pub struct Skin {
    pub inverse_bindposes: Handle<SkinnedMeshInverseBindposes>,
    pub bind: Arc<[Transform]>,
}

// Texels pass above the reference: half a step over it keeps an alpha equal to it out.
fn cutoff(alpha_ref: u8) -> f32 {
    (f32::from(alpha_ref) + 0.5) / 255.0
}

// An explicit FinalBlend owns even a disabled test. Otherwise a blended bitmap keeps its test.
fn blend_cutoff(state: &RenderState, mode: AlphaMode) -> f32 {
    if !matches!(mode, AlphaMode::Blend | AlphaMode::Add | AlphaMode::Multiply) {
        return 0.0;
    }
    state.final_blend.map_or(state.alpha_ref, |last| last.alpha_ref).map_or(0.0, cutoff)
}

const HIDDEN: AlphaMode = AlphaMode::Mask(2.0);

pub(crate) fn alpha_mode(state: &RenderState) -> AlphaMode {
    let blending = if blends_solid(state) { Blending::Alpha } else { state.blending.unwrap_or(Blending::Opaque) };
    match blending {
        Blending::Opaque => AlphaMode::Opaque,
        Blending::Masked => AlphaMode::Mask(cutoff(state.alpha_ref.unwrap_or(127))),
        Blending::Alpha => AlphaMode::Blend,
        Blending::Additive | Blending::Brighten => AlphaMode::Add,
        Blending::Modulate => AlphaMode::Multiply,
        Blending::Invisible => HIDDEN,
    }
}

pub(crate) fn caster_mode(mode: AlphaMode, tint_alpha: f32) -> AlphaMode {
    match mode {
        AlphaMode::Mask(cutoff) if cutoff > 0.0 && cutoff <= 1.0 => {
            if tint_alpha >= cutoff { AlphaMode::Mask(cutoff / tint_alpha) } else { HIDDEN }
        }
        mode => mode,
    }
}

impl MaterialImages {
    // A later choice may need the light map, lamp grid or vertex colours.
    pub(crate) fn fixed_unlit(&self) -> bool {
        self.state.unlit && self.state.switch.is_none()
    }

    pub(crate) fn layers(&self) -> Layers {
        self.layers_with(self.stages.as_ref().filter(|images| !images.vertex_opacity))
    }

    pub(crate) fn layers_with(&self, stages: Option<&Arc<StageImages>>) -> Layers {
        let layers = Layers::for_state(self.detail.clone(), self.specular.clone(), &self.state);
        if self.glow.is_some() && !self.state.glow_uv.is_empty() {
            return layers.with_moving_glow(&self.state.glow_uv);
        }
        let Some(images) = stages.cloned() else { return layers };
        let outer_uv = self.state.uv[..self.state.combiner_uv.min(self.state.uv.len())].to_vec();
        layers.with_stages(Staged { images, outer_uv, inherited: StageCoords::above(&self.state), tint: linear_tint(self.state.combiner_color) })
    }
}

pub(crate) fn linear_tint(color: Option<[u8; 4]>) -> [f32; 4] {
    color.map_or([1.0; 4], |[r, g, b, a]| {
        let rgb = |c| p2_math::display_to_linear(f32::from(c) / 255.0);
        [rgb(r), rgb(g), rgb(b), f32::from(a) / 255.0]
    })
}

impl SectionView {
    pub fn textured(mesh: Handle<Mesh>, found: Option<MaterialImages>) -> Self {
        let layers = found.as_ref().map_or_else(|| Layers::for_state(None, None, &RenderState::default()), MaterialImages::layers);
        Self::layered(mesh, found, layers)
    }

    pub(crate) fn layered(mesh: Handle<Mesh>, found: Option<MaterialImages>, mut layers: Layers) -> Self {
        let mut state = found.as_ref().map(|found| found.state.clone()).unwrap_or_default();
        layers.skin_color = found.as_ref().and_then(|images| images.skin);
        layers.params = with_class(layers.params, state.class);
        let mode = alpha_mode(&state);
        layers.params.blend_cutoff = blend_cutoff(&state, mode);
        let color = if layers.diffuse_stages().is_some() { state.combiner_color } else { state.color };
        let fullbright = found.as_ref().is_some_and(MaterialImages::fixed_unlit);
        state.color_blend = true;
        let faded = alpha_mode(&state);
        let blended = (faded, blend_cutoff(&state, faded), PassState::of(&state).depth_write);
        layers.own = OwnLook { color, color_modifier: state.color_modifier, fixed_sides: fixed_sides(&state), blended };
        Self {
            mesh,
            glow: found.as_ref().and_then(|found| found.glow.clone()),
            layers: if layers.pass.blend == Some(FrameBufferBlending::Darken) { layers.darkening() } else { layers },
            texture: found.map(|found| found.image),
            alpha_mode: mode,
            no_scene_lights: fullbright,
            fullbright,
            lightmap: None,
            two_sided: state.two_sided,
            uv: state.uv,
            skin: None,
            tint: linear_tint(state.color),
            alpha_map: None,
            terrain: Vec::new(),
            chunks: None,
            world_pass: WorldPassUse::Drawn,
            bsp_node: None,
            source: SectionSource::Other,
            terrain_layer: None,
        }
    }

    pub(crate) fn switch_base(&self) -> Option<&Handle<Image>> {
        self.texture.as_ref().filter(|_| self.layers.params.switchable())
    }

    pub(crate) fn caster_cut(&self) -> Option<FixedCut> {
        let switch = self.switch_base().map(|base| FixedSwitch {
            base: base.clone(), mode: self.alpha_mode, skin: self.layers.skin_color,
        });
        let diffuse = self.layers.diffuse_stages();
        let [.., alpha] = diffuse.map_or(self.tint, |staged| staged.tint);
        let AlphaMode::Mask(cutoff @ ..=1.0) = caster_mode(self.alpha_mode, alpha) else {
            let key = switch?;
            return Some(FixedCut {
                image: key.base.clone(), switch: Some(key), uv: Vec::new(), stage_size: None,
                cutoff: if self.alpha_mode == AlphaMode::Opaque { 0.0 } else { 2.0 },
            });
        };
        let opacity = diffuse.zip(self.layers.params.opacity_stage()).and_then(|(staged, (stage, texture))| {
            let slot = staged.images.program.stages.get(stage)?.texture.as_ref()?;
            let image = staged.images.textures.get(texture)?.clone();
            Some(FixedCut { image, cutoff, uv: staged.modifiers(slot), stage_size: Some(slot.size), switch: switch.clone() })
        });
        opacity.or_else(|| {
            let uv = diffuse.map_or(&self.uv, |staged| &staged.outer_uv).clone();
            Some(FixedCut { image: self.texture.clone()?, cutoff, uv, stage_size: None, switch })
        })
    }

    pub fn for_decoration(&self, color: [u8; 4], fadeout_radius: [f32; 2]) -> Self {
        let mut section = self.under_skin(Some(SkinColor::DEFAULT_MODIFIER)).into_owned();
        section.no_scene_lights = true;
        // White RGB accompanies the alpha stream. The placement supplies the colour.
        section.fullbright |= section.layers.stages.as_ref().is_some_and(|s| s.images.vertex_opacity);
        section.layers.params.decoration = DecorationParams { color: u32::from_le_bytes(color), enabled: 1, fadeout_radius: fadeout_radius.into() };
        section
    }

    pub fn decoration_range(&self) -> Option<VisibilityRange> {
        let decoration = self.layers.params.decoration;
        // Bevy excludes the end. The engine includes Max even when Min equals Max.
        (decoration.enabled != 0).then(|| VisibilityRange::abrupt(0.0, decoration.fadeout_radius.y.next_up().max(0.0)))
    }

    pub(crate) fn emissive(&self) -> LinearRgba {
        if self.glow.is_some() { LinearRgba::WHITE } else { LinearRgba::BLACK }
    }

    pub fn bind_skin_color(&mut self, actor: ObjectId, call: Option<usize>) {
        if let Some(skin) = &mut self.layers.skin_color {
            skin.actor = Some((actor, call));
        }
    }

    /// `self` must be a switch target without a skin, or the skin applies twice.
    pub(crate) fn under_skin(&self, skin: Option<SkinColor>) -> Cow<'_, Self> {
        let Some(skin) = skin else { return Cow::Borrowed(self) };
        let OwnLook { color, color_modifier, fixed_sides, blended } = self.layers.own;
        let mut section = self.clone();
        section.layers.skin_color = Some(skin);
        section.two_sided = fixed_sides.unwrap_or(skin.two_sided);
        if skin.alpha_blend {
            (section.alpha_mode, section.layers.params.blend_cutoff, section.layers.pass.depth_write) = blended;
        }
        if skin.actor.is_none() && !color_modifier && skin.color != [255; 4] {
            section.tint = linear_tint(Some(tinted(skin.color, color)));
            if let Some(stages) = section.layers.stages.as_mut().filter(|stages| stages.images.role == StageRole::Diffuse) {
                stages.tint = section.tint;
            }
            if let Some(fade) = &mut section.layers.fade {
                fade.outer = Some(tinted(skin.color, fade.outer));
            }
        }
        Cow::Owned(section)
    }

    pub(crate) fn material_key(&self) -> String {
        format!(
            "{:?} {:?} {} {:?} {} {:?} {:?} {} {:?} {:?} {:?} {:?}",
            self.texture.as_ref().map(Handle::id),
            self.glow.as_ref().map(Handle::id),
            self.layers.key(),
            self.alpha_mode,
            self.no_scene_lights,
            self.lightmap.is_some(),
            self.source,
            self.two_sided,
            self.uv,
            self.tint,
            self.alpha_map.as_ref().map(Handle::id),
            self.terrain
        )
    }
}

#[derive(Component, Clone, Copy)]
pub struct SkinJoint {
    pub actor: ObjectId,
    pub bone: usize,
}

pub(crate) fn merged_box((min, max): ([f32; 3], [f32; 3]), (low, high): ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    let merged = Bounds { min: min.into(), max: max.into() }.union(Bounds { min: low.into(), max: high.into() });
    (merged.min.into(), merged.max.into())
}

pub(crate) fn points_box(points: impl IntoIterator<Item = [f32; 3]>) -> Option<([f32; 3], [f32; 3])> {
    points.into_iter().fold(None, |bounds, p| Some(merged_box(bounds.unwrap_or((p, p)), (p, p))))
}

pub(crate) fn sky_and_world(zones: &[u8], sky_zone: Option<u8>) -> (bool, bool) {
    let in_sky = sky_zone.is_some_and(|sky| zones.contains(&sky));
    (in_sky, zones.is_empty() || zones.iter().any(|&zone| Some(zone) != sky_zone))
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/world/scene.rs"]
mod tests;
