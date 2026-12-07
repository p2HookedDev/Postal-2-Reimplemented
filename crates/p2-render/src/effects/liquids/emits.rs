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
use crate::gpu::screen_pass::modern_level;
use crate::world::frame_facts::FrameFacts;
use crate::world::level_collision::LevelCollision;

/// `FOOT`, `DRIP`, `SPILL`, `BOW` and `SPEED_STEP` in `liquid_layer.wesl`. A record's texel word holds the texel in bits 0
/// to 13, its kind in 14 and 15, a way in 256ths of a turn in 16 to 23 and a speed in `SPEED_STEP` units in 24 to 31.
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
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    struct FaceAt(f32);

    impl Surfaces for FaceAt {
        fn hit(&self, from: Vector, to: Vector) -> Option<(Vector, Vector)> {
            let t = (self.0 - from.x) / (to.x - from.x);
            (0.0..=1.0).contains(&t).then(|| (from + (to - from) * t, Vector::new(1.0, 0.0, 0.0)))
        }
    }

    fn word(texel: u32, kind: u32, turn: u32, pace: u32) -> u32 {
        texel | kind << 14 | turn << 16 | pace << 24
    }

    #[test]
    fn the_shader_writes_the_records_this_reads() {
        let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
        assert_eq!(["FOOT", "DRIP", "SPILL", "BOW"].map(|name| shader_const(layer, name) as u32), [FOOT, DRIP, SPILL, BOW]);
        assert_eq!(shader_const(layer, "SPEED_STEP") as f32, SPEED_STEP);
    }

    #[test]
    fn a_record_reads_its_texel_kind_way_speed_liquid_and_volume() {
        let record = Record::read(&[7, word(2 * SIDE + 10, BOW, 64, 30), f32::from(FluidType::Urine as u8).to_bits(), 2.0_f32.to_bits()]);
        assert_eq!((record.slot, record.texel, record.kind, record.speed, record.liquid, record.volume), (7, 2 * SIDE + 10, BOW, 120.0, FluidType::Urine, 2.0));
        assert!(record.way.x.abs() < 1e-6 && (record.way.y - 1.0).abs() < 1e-6, "a quarter turn is +y: {:?}", record.way);
    }

    #[test]
    fn a_foot_or_drip_record_falls_off_the_real_face_with_its_volume_and_kind() {
        let tile = PlaneTile { corner: Vector::new(100.0, 0.0, 50.0), along: Vector::new(0.0, 1.0, 0.0), across: Vector::new(0.0, 0.0, 1.0), normal: Vector::new(1.0, 0.0, 0.0), shift: 0.0, slot: 3 };
        let origin = Vec3::new(5.0, 6.0, 7.0);
        let record = Record::read(&[3, word(2 * SIDE + 10, DRIP, 0, 0), f32::from(FluidType::Urine as u8).to_bits(), 2.0_f32.to_bits()]);
        let radius = sphere_radius(2.0);
        let out = Vec3::from(to_bevy(tile.normal));
        for (face, surfaces) in [(104.0, Some(&FaceAt(104.0))), (100.0 + WALL_FIT, None)] {
            let drop = plane_drop(&tile, &record, origin, surfaces);
            let on_face = Vec3::from(to_bevy(Vector::new(face, 10.5 * TEXEL, 50.0 + 2.5 * TEXEL))) + origin;
            assert_eq!((drop.volume, drop.kind, drop.radius), (2.0, FluidType::Urine, radius));
            assert!(((drop.at - on_face).dot(out) - (radius + CLEAR)).abs() < 1e-4 && (drop.at - on_face).reject_from(out).length() < 1e-4, "{drop:?}");
            assert!(drop.velocity.y == -FALL && (drop.velocity.dot(out) - OUT).abs() < 1e-5, "it falls, a little out from the face");
        }
    }

    #[test]
    fn a_spill_leaves_past_the_edge_at_the_ledge_height_along_its_pour() {
        let record = Record::read(&[0, word(0, SPILL, 0, 200), f32::from(FluidType::Blood as u8).to_bits(), 3.0_f32.to_bits()]);
        let floor = Vector::new(11.0, 21.0, 40.0);
        let drop = spill_drop(&record, floor, Vec3::ZERO);
        let ahead = Vec3::from(to_bevy(floor + Vector::new(TEXEL, 0.0, drop.radius + CLEAR)));
        assert!(drop.at.distance(ahead) < 1e-4, "{drop:?}");
        assert!(drop.velocity.distance(Vec3::from(to_bevy(Vector::new(SPILL_PACE[1], 0.0, 0.0)))) < 1e-3, "a fast pour leaves at the most pace");
        assert_eq!(drop.volume, 3.0);
    }

    #[test]
    fn spray_flies_ahead_and_up_and_spray_off_a_held_puddle_carries_nothing() {
        let record = Record::read(&[0, word(0, BOW, 0, 25), f32::from(FluidType::Blood as u8).to_bits(), 0.0_f32.to_bits()]);
        let drop = bow_drop(&record, Vector::new(0.0, 0.0, 10.0), Vec3::ZERO, [0.5, 1.0]);
        let velocity = Vector::new(drop.velocity.x, drop.velocity.z, drop.velocity.y);
        assert!((velocity.x - 100.0).abs() < 1e-3 && velocity.y.abs() < 1e-3 && (velocity.z - 100.0 * BOW_LIFT).abs() < 1e-3, "{velocity:?}");
        assert!(drop.volume == 0.0 && (drop.radius - BOW_RADIUS[1]).abs() < 1e-6, "{drop:?}");
    }
}
