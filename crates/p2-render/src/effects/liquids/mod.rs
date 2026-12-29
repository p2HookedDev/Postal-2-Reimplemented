use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::Handle;
use bevy::ecs::bundle::Bundle;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::Message;
use bevy::ecs::prelude::{Entity, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::light::{ClusteredDecal, SimulationLightSystems};
use bevy::math::Vec3;
use bevy::transform::components::Transform;
use p2_math::Vector;
use p2_handoff::FluidType;

pub mod air_draw;
pub mod chunk_splats;
pub mod drips;
pub mod drops;
pub mod emits;
pub mod kicks;
pub mod layer;
pub mod layer_gpu;
pub mod prints;
pub mod spray;
pub mod spurt;
pub mod stream_ribbon;
pub mod world;

#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub(crate) struct LiquidLanding {
    pub(crate) at: Vec3,
    pub(crate) normal: Vec3,
    pub(crate) kind: FluidType,
    pub(crate) volume: f32,
    pub(crate) velocity: Vec3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SprayForm {
    Drop { velocity: Vec3, radius: f32, life: f32 },
    Sheet { way: Vec3 },
    Bloom { way: Vec3 },
    Burst { way: Vec3 },
    Carrier { velocity: Vec3, volume: f32 },
}

#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub(crate) struct LiquidSpray {
    pub(crate) at: Vec3,
    pub(crate) form: SprayForm,
    pub(crate) kind: FluidType,
    pub(crate) source: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoverPart {
    Foot(Side),
    Pelvis,
    Torso,
    Limb,
    Detached,
    Head,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiquidMover {
    pub key: u64,
    pub body: u64,
    pub at: Vector,
    pub radius: f32,
    pub seen: bool,
    pub part: MoverPart,
}

#[derive(Resource, Default, Debug, Clone)]
pub struct LiquidMovers(pub Vec<LiquidMover>);

#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct PlayerBob(pub Option<(u64, f32)>);

#[derive(Resource, Default, Clone, PartialEq)]
pub struct LiquidTextures {
    pub puke_splat: Option<Handle<Image>>,
    pub puke_pour: Option<Handle<Image>>,
    pub puke_splash: Option<Handle<Image>>,
}

/// Must match `PUKE_SPLAT` in `decal_walk.wesl`; the splat rides in the decal's metallic-roughness slot.
pub(crate) const PUKE_SPLAT_TAG: u32 = 0x8000_0000 | 0x40_0000 | 7;

pub(crate) fn puke_decal(splat: &Handle<Image>, over: Entity) -> impl Bundle {
    (ClusteredDecal { metallic_roughness_texture: Some(splat.clone()), tag: PUKE_SPLAT_TAG, ..Default::default() }, Transform::IDENTITY, ChildOf(over))
}

pub struct LiquidsPlugin;

impl Plugin for LiquidsPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<LiquidLanding>().add_message::<LiquidSpray>().init_resource::<LiquidTextures>().init_resource::<LiquidMovers>().init_resource::<PlayerBob>();
        app.add_plugins((world::LiquidWorldPlugin, layer_gpu::LayerGpuPlugin, air_draw::AirLiquidsPlugin, spray::SprayPlugin, prints::PrintsPlugin, chunk_splats::ChunkSplatsPlugin));
        app.add_systems(PostUpdate, (layer::mark_puke_tiles.after(world::step_liquids).before(SimulationLightSystems::AssignLightsToClusters), kicks::body_kicks.before(world::step_liquids), emits::throw_emits.after(world::step_liquids)));
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/effects/liquids.rs"]
mod tests;
