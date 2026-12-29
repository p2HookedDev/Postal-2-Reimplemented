use std::f32::consts::TAU;

use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Res, ResMut};
use bevy::math::Vec3;
use p2_bevy_assets::to_bevy;
use p2_host::frame_times::FrameTimes;
use p2_host::settings::{ModernLevel, Settings};
use p2_math::Vector;
use p2_handoff::FluidType;

use super::air_draw::AirLiquids;
use super::drops::{Drop, sphere_radius};
use super::kicks::splashed;
use super::layer::{EMIT_WORDS, LiquidLayer, PlaneTile, SIDE, Surfaces, TEXEL, WALL_FIT};
use crate::effects::particle_throw::between;
use crate::modern::modern_level;
use crate::world::frame_facts::FrameFacts;
use crate::world::level_collision::LevelCollision;

/// Mirrors `liquid_layer.wesl`. A record's texel word: texel in bits 0-13, kind in 14-15, way in 256ths of a turn
/// in 16-23, speed in `SPEED_STEP` units in 24-31.
const FOOT: u32 = 0;
const DRIP: u32 = 1;
const SPILL: u32 = 2;
const BOW: u32 = 3;
const SPEED_STEP: f32 = 4.0;
const FALL: f32 = 40.0;
const OUT: f32 = 10.0;
const CLEAR: f32 = 0.5;
const RADIUS: [f32; 2] = [0.4, 1.5];
const SPILL_PACE: [f32; 2] = [15.0, 120.0];
const BOW_LIFT: f32 = 0.6;
const BOW_SPREAD: f32 = 0.3;
const BOW_RADIUS: [f32; 2] = [0.3, 0.6];

#[derive(Debug, Clone, Copy, PartialEq)]
struct Record {
    slot: u32,
    texel: u32,
    kind: u32,
    way: Vector,
    speed: f32,
    liquid: FluidType,
    volume: f32,
}

impl Record {
    fn read(&[slot, word, liquid, volume]: &[u32; EMIT_WORDS as usize]) -> Self {
        let turn = ((word >> 16) & 0xff) as f32 / 256.0 * TAU;
        Self {
            slot,
            texel: word & 0x3fff,
            kind: (word >> 14) & 3,
            way: Vector::new(turn.cos(), turn.sin(), 0.0),
            speed: (word >> 24) as f32 * SPEED_STEP,
            liquid: splashed(f32::from_bits(liquid)).unwrap_or(FluidType::Blood),
            volume: f32::from_bits(volume),
        }
    }

    fn radius(&self) -> f32 {
        sphere_radius(self.volume).clamp(RADIUS[0], RADIUS[1])
    }

    fn drop(&self, at: Vector, velocity: Vector, radius: f32, origin: Vec3) -> Drop {
        Drop::thrown(Vec3::from(to_bevy(at)) + origin, Vec3::from(to_bevy(velocity)), radius, self.liquid, self.volume, Entity::PLACEHOLDER.to_bits())
    }
}

pub(super) fn throw_emits(
    settings: Option<Res<Settings>>,
    facts: Res<FrameFacts>,
    collision: Option<Res<LevelCollision>>,
    mut layer: ResMut<LiquidLayer>,
    air: Option<ResMut<AirLiquids>>,
    mut times: Option<ResMut<FrameTimes>>,
) {
    let _span = times.as_deref_mut().map(|times| times.span("liquids: emits"));
    let emitted = std::mem::take(&mut layer.emitted);
    let level = modern_level(settings.as_deref(), ModernLevel::Liquids);
    let Some(mut air) = air.filter(|_| level > 0 && facts.in_play && !emitted.is_empty()) else { return };
    let surfaces = collision.as_deref().and_then(|collision| collision.0.as_deref());
    let planes: Vec<PlaneTile> = layer.plane_tiles(facts.origin).collect();
    for record in emitted.iter().map(Record::read) {
        let floor = || layer.floor_texel(record.slot, record.texel, facts.origin.y);
        let drop = match record.kind {
            FOOT | DRIP => planes.iter().find(|tile| tile.slot == record.slot).map(|tile| plane_drop(tile, &record, facts.origin, surfaces)),
            SPILL => floor().map(|floor| spill_drop(&record, floor, facts.origin)),
            BOW => floor().map(|floor| bow_drop(&record, floor, facts.origin, [air.drops.unit(), air.drops.unit()])),
            _ => None,
        };
        air.drops.list.extend(drop);
    }
}

fn plane_drop(tile: &PlaneTile, record: &Record, origin: Vec3, surfaces: Option<&impl Surfaces>) -> Drop {
    let radius = record.radius();
    let [x, y] = [record.texel % SIDE, record.texel / SIDE].map(|index| (index as f32 + 0.5) * TEXEL);
    let on = tile.corner + tile.along * x + tile.across * y;
    let face = surfaces.and_then(|surfaces| surfaces.hit(on + tile.normal * WALL_FIT, on - tile.normal * WALL_FIT)).map_or(on + tile.normal * WALL_FIT, |(hit, _)| hit);
    record.drop(face + tile.normal * (radius + CLEAR), tile.normal * OUT - Vector::new(0.0, 0.0, FALL), radius, origin)
}

fn spill_drop(record: &Record, floor: Vector, origin: Vec3) -> Drop {
    let radius = record.radius();
    let at = floor + record.way * TEXEL + Vector::new(0.0, 0.0, radius + CLEAR);
    record.drop(at, record.way * record.speed.clamp(SPILL_PACE[0], SPILL_PACE[1]), radius, origin)
}

fn bow_drop(record: &Record, floor: Vector, origin: Vec3, [turn, size]: [f32; 2]) -> Drop {
    let radius = if record.volume > 0.0 { record.radius() } else { between(BOW_RADIUS, size) };
    let (sin, cos) = ((2.0 * turn - 1.0) * BOW_SPREAD).sin_cos();
    let way = Vector::new(record.way.x * cos - record.way.y * sin, record.way.x * sin + record.way.y * cos, BOW_LIFT);
    record.drop(floor + Vector::new(0.0, 0.0, radius + CLEAR), way * record.speed, radius, origin)
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/effects/liquids/emits.rs"]
mod tests;
