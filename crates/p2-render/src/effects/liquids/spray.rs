use bevy::app::{App, Plugin, PostUpdate};
use bevy::ecs::message::MessageReader;
use bevy::ecs::prelude::{Res, ResMut};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::Vec3;
use p2_host::frame_times::FrameTimes;
use p2_host::settings::{ModernLevel, Settings};

use super::{LiquidSpray, SprayForm};
use super::air_draw::{AirLiquids, Shape};
use super::drops::{Drop, HIT_GRAVITY, SheetFeed, drop_cap, sphere_volume};
use super::world::step_liquids;
use crate::effects::particle_throw::METRE;
use crate::world::frame_facts::FrameFacts;
use crate::modern::modern_level;

const SPRAY_POUR: f32 = 250.0;
const HIT_SHEET: SheetFeed = SheetFeed {
    shape: Shape::Sheet,
    spread: 0.0,
    speed: [0.2 * METRE, 0.5 * METRE],
    length: [11.0, 23.0],
    width: [6.5, 12.0],
    life: [0.2, 0.5],
    gravity: [3.0 * METRE, 3.5 * METRE],
    drag: [0.75, 2.0],
};
const HIT_BLOOM: SheetFeed = SheetFeed {
    shape: Shape::Bloom,
    spread: 0.0,
    speed: [0.1 * METRE; 2],
    length: [20.0; 2],
    width: [23.0; 2],
    life: [0.3; 2],
    gravity: [2.0 * METRE, 2.5 * METRE],
    drag: [0.0; 2],
};
const BURST_SHEET: SheetFeed = SheetFeed {
    shape: Shape::Sheet,
    spread: 0.0,
    speed: [1.0 * METRE, 3.0 * METRE],
    length: [14.0, 28.0],
    width: [8.0, 16.0],
    life: [0.12, 0.2],
    gravity: [3.0 * METRE, 3.5 * METRE],
    drag: [1.5, 3.0],
};

pub(crate) struct SprayPlugin;

impl Plugin for SprayPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, spray_liquids.before(step_liquids));
    }
}

fn spray_liquids(settings: Option<Res<Settings>>, facts: Res<FrameFacts>, mut sprays: MessageReader<LiquidSpray>, air: Option<ResMut<AirLiquids>>, mut times: Option<ResMut<FrameTimes>>) {
    let _span = times.as_deref_mut().map(|times| times.span("liquids: spray"));
    let level = modern_level(settings.as_deref(), ModernLevel::Liquids);
    if level == 0 || !facts.in_play {
        sprays.clear();
        return;
    }
    let Some(mut air) = air else { return };
    let cap = drop_cap(level);
    for spray in sprays.read() {
        air.light_drops_of(spray.source);
        match spray.form {
            SprayForm::Drop { velocity, radius, life } => air.drops.throw(heavy_drop(spray, velocity, radius, life), cap),
            SprayForm::Sheet { way } => air.drops.tear(&HIT_SHEET, spray.at, way, spray.kind, spray.source, cap),
            SprayForm::Bloom { way } => air.drops.tear(&HIT_BLOOM, spray.at, way, spray.kind, spray.source, cap),
            SprayForm::Burst { way } => air.drops.tear(&BURST_SHEET, spray.at, way, spray.kind, spray.source, cap),
            SprayForm::Carrier { velocity, volume } => air.drops.throw(Drop::carrier(spray.at, velocity, spray.kind, volume, spray.source), cap),
        }
    }
}

fn heavy_drop(spray: &LiquidSpray, velocity: Vec3, radius: f32, life: f32) -> Drop {
    Drop { life, gravity: HIT_GRAVITY, ..Drop::thrown(spray.at, velocity, radius, spray.kind, sphere_volume(radius) * SPRAY_POUR, spray.source) }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/effects/liquids/spray.rs"]
mod tests;
