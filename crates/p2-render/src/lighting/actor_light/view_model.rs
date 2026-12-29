use bevy::math::{BVec3, Vec3, Vec4};
use p2_assets::poly_flags::FAKE_BACKDROP;
use p2_bevy_assets::to_bevy;
use p2_collision::{Sides, terrain_line_check};
use p2_math::{Rotator, Vector};
use p2_render_cpu::{LightEffect, MAX_HARDWARE_LIGHTS, MeshLight};

use super::{HardwareLightUniform, LightEnvironment, LightKind, SkinnedLighting};
use crate::world::level_collision::StaticCollision;
use crate::lighting::lamp_size::LAMP_SOURCE_SHARE;
use crate::lighting::lamps::{LampFalloff, is_lamp};
use crate::lighting::map_lights::MapLights;
use crate::modern::linear_light;

const SUN_TRACE: f32 = 200_000.0;
const SUN_SPREAD: f32 = 24.0;
const LAMP_CHECKS: usize = 12;
const LAMP_CLEARANCE: f32 = 16.0;

pub(crate) fn reaches_sky(level: &StaticCollision, from: Vector, way: Vector) -> bool {
    let to = from + way * SUN_TRACE;
    let model = &level.model;
    let (reach, sky) = p2_collision::line_check_node(model, from, to).map_or((1.0, true), |(hit, node)| {
        let surface = node.and_then(|node| model.nodes.get(node)).and_then(|node| model.surfaces.get(node.surface));
        (hit.time, surface.is_some_and(|surface| surface.poly_flags & FAKE_BACKDROP != 0))
    });
    sky && !level.terrains.iter().any(|terrain| terrain_line_check(terrain, from, to, Sides::Both).is_some_and(|hit| hit.time < reach))
        && level.mesh_set.line_check_at(&level.meshes, from, to).is_none_or(|(hit, ..)| hit.time >= reach)
}

pub(super) fn sun_share(level: &StaticCollision, eye: Vector, way: Vector) -> f32 {
    let along = Vec3::from(<[f32; 3]>::from(way)).normalize_or_zero();
    let side = along.any_orthonormal_vector() * SUN_SPREAD;
    let up = along.cross(side);
    let way = Vector::from(along.to_array());
    let diagonal = (side + up) * std::f32::consts::FRAC_1_SQRT_2;
    let across = (side - up) * std::f32::consts::FRAC_1_SQRT_2;
    let points = [Vec3::ZERO, side, -side, up, -up, diagonal, -diagonal, across, -across].map(|offset| eye + Vector::from(offset.to_array()));
    points.iter().filter(|&&point| reaches_sky(level, point, way)).count() as f32 / points.len() as f32
}

fn reaches_lamp(level: &StaticCollision, eye: Vector, lamp: Vector) -> bool {
    let to_lamp = lamp - eye;
    let distance = to_lamp.size();
    distance <= LAMP_CLEARANCE || level.first_hit(eye, eye + to_lamp * (1.0 - LAMP_CLEARANCE / distance)).is_none()
}

fn nearest_lamps<'a>(environment: &'a LightEnvironment, level: &StaticCollision, eye: Vector) -> Vec<&'a MeshLight> {
    let brightness = environment.level_brightness;
    let seen_from = Vec3::from(to_bevy(eye));
    let mut lamps: Vec<(f32, &MeshLight)> = environment
        .lights
        .values()
        .filter(|light| is_lamp(light))
        .filter_map(|light| {
            let (at, falloff) = LampFalloff::of(light, Vec3::ZERO);
            let strength = falloff.at_point(seen_from - at) * linear_light(light.color(brightness)).iter().sum::<f32>();
            (strength > 0.0).then_some((strength, light))
        })
        .collect();
    lamps.sort_by(|a, b| b.0.total_cmp(&a.0));
    lamps.into_iter().take(LAMP_CHECKS).filter(|(_, lamp)| reaches_lamp(level, eye, lamp.location)).map(|(_, lamp)| lamp).collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct WeaponReach {
    pub(crate) reach: f32,
    pub(crate) free: f32,
}

const WALL_MARGIN: f32 = 8.0;
const REACH_SETTLED: f32 = 0.05;

pub(crate) fn weapon_points(bounds: Option<[Vec3; 2]>, location: Vector, rotation: Rotator, radius: f32) -> [Vector; 9] {
    let half = Vec3::splat(radius / 3.0f32.sqrt());
    let [low, high] = bounds.unwrap_or([-half, half]);
    let corner = |i: usize| Vec3::select(BVec3::new(i & 1 != 0, i & 2 != 0, i & 4 != 0), high, low);
    std::array::from_fn(|i| {
        let local = if i == 0 { (low + high) * 0.5 } else { corner(i - 1) };
        location + rotation.rotate(Vector::from(local.to_array()))
    })
}

pub(crate) fn weapon_reach(level: &StaticCollision, eye: Vector, points: &[Vector]) -> WeaponReach {
    let mut free = f32::MAX;
    let mut past = 0.0f32;
    for &end in points {
        let to_end = end - eye;
        let span = to_end.size();
        if let Some(hit) = level.first_hit(eye, end) {
            free = free.min((hit.time * span - WALL_MARGIN).max(0.0));
            past = past.max(span * (1.0 - hit.time));
        }
    }
    if free == f32::MAX {
        return WeaponReach { reach: 0.0, free };
    }
    WeaponReach { reach: free + past, free }
}

pub(crate) fn ease_reach(shown: WeaponReach, target: WeaponReach, farthest: f32, step: f32) -> (WeaponReach, bool) {
    let parts = |reach: WeaponReach| (reach.free.min(farthest), (reach.reach - reach.free).max(0.0));
    let ((free, past), (to_free, to_past)) = (parts(shown), parts(target));
    let toward = |from: f32, to: f32| {
        let next = from + (to - from) * step;
        if (to - next).abs() <= REACH_SETTLED { to } else { next }
    };
    let (free, past) = (toward(free, to_free), toward(past, to_past));
    (WeaponReach { reach: free + past, free }, free == to_free && past == to_past)
}

pub fn view_model_lighting(environment: &LightEnvironment, map: &MapLights, level: &StaticCollision, origin: Vec3, eye: Vector, glow: f32) -> SkinnedLighting {
    let ambient = environment.ambient(p2_collision::point_zone(&level.model, eye), glow);
    let brightness = environment.level_brightness;
    let sun = map.sun.as_ref().map(|(_, hardware)| {
        let [r, g, b] = map.sun_color;
        HardwareLightUniform {
            direction: Vec3::from(to_bevy(hardware.direction)),
            kind: LightKind::Sun as u32,
            color: Vec4::new(r, g, b, sun_share(level, eye, -hardware.direction)),
            attenuation: Vec4::new(sun_share(level, eye, Vector::new(0.0, 0.0, 1.0)), 0.0, 0.0, 0.0),
            ..Default::default()
        }
    });
    let fills = map.fills.iter().map(|&(direction, [r, g, b])| HardwareLightUniform {
        direction,
        kind: LightKind::Fill as u32,
        color: Vec4::new(r, g, b, 0.0),
        ..Default::default()
    });
    let lamps = nearest_lamps(environment, level, eye).into_iter().map(|lamp| {
        let [r, g, b] = linear_light(lamp.color(brightness));
        let spot = matches!(lamp.effect, LightEffect::Spotlight | LightEffect::StaticSpot);
        HardwareLightUniform {
            position: (Vec3::from(to_bevy(lamp.location)) + origin).extend(lamp.world_radius()),
            direction: Vec3::from(to_bevy(lamp.rotation.vector())),
            kind: LightKind::Lamp as u32,
            color: Vec4::new(r, g, b, 0.0),
            attenuation: Vec4::new(lamp.cone_sine(), f32::from(u8::from(spot)), (lamp.world_radius() * LAMP_SOURCE_SHARE).max(1.0), 0.0),
        }
    });
    let mut lights = [HardwareLightUniform::default(); MAX_HARDWARE_LIGHTS];
    let mut count = 0;
    for (slot, light) in lights.iter_mut().zip(sun.into_iter().chain(fills).chain(lamps)) {
        *slot = light;
        count += 1;
    }
    SkinnedLighting { ambient: Vec3::from(ambient), count, lights }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/lighting/actor_light/view_model.rs"]
mod tests;
