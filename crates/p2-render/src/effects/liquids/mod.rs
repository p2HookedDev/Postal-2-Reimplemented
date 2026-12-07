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
pub struct LiquidLanding {
    /// Bevy coordinates relative to the world's origin.
    pub at: Vec3,
    pub normal: Vec3,
    pub kind: FluidType,
    pub volume: f32,
    pub velocity: Vec3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SprayForm {
    /// `velocity` in Unreal units a second, in Bevy axes.
    Drop { velocity: Vec3, radius: f32, life: f32 },
    Sheet { way: Vec3 },
    Bloom { way: Vec3 },
    Burst { way: Vec3 },
    Carrier { velocity: Vec3, volume: f32 },
}

#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct LiquidSpray {
    pub at: Vec3,
    pub form: SprayForm,
    pub kind: FluidType,
    pub source: u64,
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
    Head,
}

/// `at` and `radius` are Unreal units and axes; an unseen part pushes pools, but airborne liquid passes through it.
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

/// Must match `PUKE_SPLAT` in `projector.wesl`; the splat rides in the decal's metallic-roughness slot.
pub const PUKE_SPLAT_TAG: u32 = 0x8000_0000 | 0x40_0000 | 7;

pub fn puke_decal(splat: &Handle<Image>, over: Entity) -> impl Bundle {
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
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_shader_knows_the_puke_splat_tag() {
        let projector = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/projector.wesl"));
        let low = shader_const(projector, "PROJECTOR") as u32 | shader_const(projector, "FB_LIQUID") as u32;
        let bit = shader_const(projector, "PUKE_SPLAT") as u32;
        assert_eq!(PUKE_SPLAT_TAG, low | bit);
    }

    #[test]
    fn the_pool_shader_reads_every_kind_by_its_byte() {
        let projector = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/projector.wesl"));
        let kinds = [
            ("POOL_GAS", FluidType::Gas),
            ("POOL_URINE", FluidType::Urine),
            ("POOL_BLOOD", FluidType::Blood),
            ("POOL_PUKE", FluidType::Puke),
            ("POOL_BLOODY_PUKE", FluidType::BloodyPuke),
            ("POOL_BLOODY_URINE", FluidType::BloodyUrine),
            ("POOL_NAPALM", FluidType::Napalm),
        ];
        for (name, kind) in kinds {
            assert_eq!(shader_const(projector, name), f64::from(kind as u8), "{name}");
        }
        let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
        for name in ["BLOODY_PUKE_SHARE", "BLOODY_URINE_SHARE"] {
            let share = shader_const(projector, &format!("POOL_{name}"));
            assert!((0.0..1.0).contains(&share), "{name} is a share");
            assert_eq!(share, shader_const(layer, name), "{name} is drawn as the layer keeps it");
        }
    }

    #[test]
    fn the_riser_run_spills_where_the_layer_spills() {
        let projector = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/projector.wesl"));
        let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
        for name in ["CLIFF_UU", "SPILL_TEXELS"] {
            assert_eq!(shader_const(projector, &format!("POOL_{name}")), shader_const(layer, name), "{name}");
        }
        assert_eq!(shader_const(layer, "HOLD_BAND") as f32, world::HOLD_BAND);
    }
}
