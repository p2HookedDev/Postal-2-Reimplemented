//! Blood splats where a thrown lump's carrier first lands, on a floor, a wall or a ceiling. A landing on a splat's
//! plane inside its body grows that splat instead. They draw with the retail splat image through the blood splat sum,
//! so they shade, darken and dry like the rest of the blood. Bevy axes, without the world's origin.

use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

use bevy::app::{App, Plugin, PostUpdate};
use bevy::ecs::prelude::{Commands, DetectChanges, Entity, Query, Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::light::{ClusteredDecal, SimulationLightSystems};
use bevy::math::{Mat3, Quat, Vec3};
use bevy::render::RenderApp;
use bevy::transform::components::{GlobalTransform, Transform};
use p2_host::frame_times::FrameTimes;
use p2_host::settings::{MODERN_DECAL_AGING, MODERN_GORE, MODERN_LIQUIDS, NORMAL_FLUID_DETAIL, Settings};

use super::air_draw::AirLiquids;
use super::drops::SplatLanding;
use super::layer::fluid_life;
use super::prints::despawn;
use crate::effects::particle_throw::next_unit;
use crate::effects::wounds::{DecalAge, WoundSplats, WoundsSystems, aged_tag};
use crate::gpu::screen_pass::modern_level;
use crate::world::frame_facts::FrameFacts;
use crate::world::level_collision::LevelCollision;

/// A projector (bit 31) on BSP, terrain and static meshes (bits 16 to 18), never actors.
const SPLAT_TAG: u32 = 1 << 31 | 0x7_0000;
const SPLAT_BLEND: u32 = 0x7 | 0x3fe0_0000;
const BLOOD: &str = "blood";
const SPLAT_DEPTH: f32 = 0.1;
const RADIUS: [f32; 2] = [4.0, 16.0];
const SAME_PLANE: f32 = 0.9;
const PLANE_REACH: f32 = 4.0;
const BODY_SHARE: f32 = 0.75;
const DECAL_DEPTH: f32 = 8.0;
const LIFE: f32 = 180.0;
const FADE: f32 = 30.0;
const MOST_SPLATS: usize = 256;

pub struct ChunkSplatsPlugin;

impl Plugin for ChunkSplatsPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        app.init_resource::<ChunkSplats>().add_systems(PostUpdate, lay_chunk_splats.after(WoundsSystems).before(SimulationLightSystems::AssignLightsToClusters));
    }
}

#[derive(Debug, Clone, Copy)]
struct Splat {
    decal: Entity,
    at: Vec3,
    normal: Vec3,
    across: Vec3,
    volume: f32,
    radius: f32,
    tag: u32,
    age: f32,
}

enum Landed {
    Grew(usize),
    New,
}

#[derive(Resource, Default)]
pub struct ChunkSplats {
    list: VecDeque<Splat>,
    seed: u32,
}

fn radius_of(volume: f32) -> f32 {
    (volume / (PI * SPLAT_DEPTH)).sqrt().clamp(RADIUS[0], RADIUS[1])
}

impl Splat {
    fn grow(&mut self, at: Vec3, volume: f32) {
        let share = volume / (self.volume + volume);
        let off = at - self.at;
        self.at += (off - self.normal * off.dot(self.normal)) * share;
        self.volume += volume;
        self.radius = self.radius.max(radius_of(self.volume));
        self.age = 0.0;
    }

    fn transform(&self, origin: Vec3) -> Transform {
        Transform::from_translation(self.at + origin)
            .with_rotation(Quat::from_mat3(&Mat3::from_cols(self.across, self.normal.cross(self.across), self.normal)))
            .with_scale(Vec3::new(2.0 * self.radius, 2.0 * self.radius, DECAL_DEPTH))
    }
}

impl ChunkSplats {
    fn near(&self, at: Vec3, normal: Vec3) -> Option<usize> {
        let held = |splat: &Splat| {
            let off = at - splat.at;
            let height = off.dot(splat.normal);
            let planar = off.length_squared() - height * height;
            let reach = BODY_SHARE * splat.radius;
            (splat.normal.dot(normal) >= SAME_PLANE && height.abs() <= PLANE_REACH && planar <= reach * reach).then_some(planar)
        };
        self.list.iter().enumerate().filter_map(|(index, splat)| Some((index, held(splat)?))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(index, _)| index)
    }

    fn land(&mut self, at: Vec3, normal: Vec3, volume: f32, tag: u32) -> Landed {
        if let Some(index) = self.near(at, normal) {
            self.list[index].grow(at, volume);
            return Landed::Grew(index);
        }
        let turn = next_unit(&mut self.seed) * TAU;
        let (a, b) = normal.any_orthonormal_pair();
        self.list.push_back(Splat { decal: Entity::PLACEHOLDER, at, normal, across: a * turn.cos() + b * turn.sin(), volume, radius: radius_of(volume), tag, age: 0.0 });
        Landed::New
    }

    fn age(&mut self, step: f32, life: f32) -> Vec<Entity> {
        let mut ended = Vec::new();
        self.list.retain_mut(|splat| {
            splat.age += step;
            let lives = splat.age < life;
            if !lives {
                ended.push(splat.decal);
            }
            lives
        });
        ended
    }

    fn clear(&mut self, commands: &mut Commands) {
        for splat in self.list.drain(..) {
            despawn(commands, splat.decal);
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn lay_chunk_splats(
    settings: Option<Res<Settings>>,
    facts: Res<FrameFacts>,
    collision: Option<Res<LevelCollision>>,
    images: Option<Res<WoundSplats>>,
    air: Option<ResMut<AirLiquids>>,
    mut splats: ResMut<ChunkSplats>,
    mut decals: Query<&mut ClusteredDecal>,
    mut commands: Commands,
    mut times: Option<ResMut<FrameTimes>>,
) {
    let _span = times.as_deref_mut().map(|times| times.span("liquids: chunk splats"));
    let landings: Vec<SplatLanding> = air.map(|mut air| std::mem::take(&mut air.drops.splats)).unwrap_or_default();
    let settings = settings.as_deref();
    let on = facts.in_play && [MODERN_LIQUIDS, MODERN_GORE].iter().all(|&name| modern_level(settings, name) > 0);
    if !on || collision.as_ref().is_some_and(DetectChanges::is_changed) {
        splats.clear(&mut commands);
    }
    if !on {
        return;
    }
    let splats = &mut *splats;
    let life = fluid_life(settings.map_or(NORMAL_FLUID_DETAIL, Settings::fluid_detail), LIFE);
    for ended in splats.age(facts.step(), life) {
        despawn(&mut commands, ended);
    }
    if modern_level(settings, MODERN_DECAL_AGING) > 0 {
        for splat in &splats.list {
            let tag = aged_tag(splat.tag, 1.0, (splat.age - (life - FADE)) / FADE, Some(splat.age));
            if let Ok(mut decal) = decals.get_mut(splat.decal)
                && decal.tag != tag
            {
                decal.tag = tag;
            }
        }
    }
    let Some(images) = images.filter(|images| !images.0.is_empty()) else { return };
    for landing in landings {
        let Some(normal) = landing.normal.try_normalize() else { continue };
        let pick = (next_unit(&mut splats.seed) * images.0.len() as f32) as usize;
        let Some((image, blend)) = images.0.get(pick.min(images.0.len() - 1)) else { continue };
        match splats.land(landing.at - facts.origin, normal, landing.volume, SPLAT_TAG | blend & SPLAT_BLEND) {
            Landed::Grew(index) => {
                let splat = splats.list[index];
                let transform = splat.transform(facts.origin);
                commands.entity(splat.decal).try_insert((transform, GlobalTransform::from(transform), DecalAge::new(splat.tag, 0.0, BLOOD)));
            }
            Landed::New => {
                let Some(splat) = splats.list.back_mut() else { continue };
                let transform = splat.transform(facts.origin);
                let decal = ClusteredDecal { base_color_texture: Some(image.clone()), tag: splat.tag, ..ClusteredDecal::default() };
                splat.decal = commands.spawn((decal, transform, GlobalTransform::from(transform), DecalAge::new(splat.tag, 0.0, BLOOD))).id();
                if splats.list.len() > MOST_SPLATS
                    && let Some(oldest) = splats.list.pop_front()
                {
                    despawn(&mut commands, oldest.decal);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::wounds::{DRY_SHIFT, FADE_SHIFT};

    const TAG: u32 = SPLAT_TAG | 2;

    #[test]
    fn a_landing_on_a_splats_body_grows_it_and_one_off_its_plane_or_body_lays_another() {
        let mut splats = ChunkSplats::default();
        assert!(matches!(splats.land(Vec3::ZERO, Vec3::Y, 6.0, TAG), Landed::New));
        let first = splats.list[0];
        assert!(first.radius == radius_of(6.0) && first.across.dot(Vec3::Y).abs() < 1e-5 && (first.across.length() - 1.0).abs() < 1e-5);
        splats.list[0].age = 50.0;
        assert!(matches!(splats.land(Vec3::new(2.0, 1.0, 0.0), Vec3::Y, 6.0, TAG), Landed::Grew(0)));
        let grown = splats.list[0];
        assert!(grown.at.distance(Vec3::X) < 1e-5 && grown.volume == 12.0 && grown.radius > first.radius && grown.age == 0.0, "{grown:?}");
        assert!(matches!(splats.land(Vec3::new(0.0, 5.0, 0.0), Vec3::Y, 6.0, TAG), Landed::New), "off its plane");
        assert!(matches!(splats.land(Vec3::new(20.0, 0.0, 0.0), Vec3::Y, 6.0, TAG), Landed::New), "outside its body");
        assert!(matches!(splats.land(Vec3::new(1.0, 0.0, 0.0), Vec3::X, 6.0, TAG), Landed::New), "a wall meeting the floor");
        assert_eq!(splats.list.len(), 4);
    }

    #[test]
    fn a_splat_keeps_between_four_and_sixteen_units_and_never_shrinks() {
        assert_eq!((radius_of(0.01), radius_of(1e6)), (RADIUS[0], RADIUS[1]));
        let mut splat = Splat { decal: Entity::PLACEHOLDER, at: Vec3::ZERO, normal: Vec3::Y, across: Vec3::X, volume: 1e6, radius: RADIUS[1], tag: TAG, age: 0.0 };
        splat.grow(Vec3::ZERO, 0.01);
        assert_eq!(splat.radius, RADIUS[1]);
    }

    #[test]
    fn a_splat_lies_on_its_face_and_reaches_its_radius() {
        let splat = Splat { decal: Entity::PLACEHOLDER, at: Vec3::new(1.0, 2.0, 3.0), normal: Vec3::NEG_X, across: Vec3::Y, volume: 6.0, radius: 5.0, tag: TAG, age: 0.0 };
        let transform = splat.transform(Vec3::new(10.0, 0.0, 0.0));
        assert_eq!(transform.translation, Vec3::new(11.0, 2.0, 3.0));
        assert!((transform.rotation * Vec3::Z).abs_diff_eq(Vec3::NEG_X, 1e-5) && (transform.rotation * Vec3::X).abs_diff_eq(Vec3::Y, 1e-5));
        assert_eq!(transform.scale, Vec3::new(10.0, 10.0, DECAL_DEPTH));
    }

    #[test]
    fn a_splat_dries_by_a_minute_fades_over_its_last_half_minute_and_ends() {
        let tag_at = |age: f32| aged_tag(TAG, 1.0, (age - (LIFE - FADE)) / FADE, Some(age));
        let dry = |age: f32| tag_at(age) >> DRY_SHIFT & 0xf;
        let fade = |age: f32| tag_at(age) >> FADE_SHIFT & 0x1f;
        assert!(dry(0.0) == 0 && dry(20.0) < 15 && dry(60.0) >= 14, "{} {}", dry(20.0), dry(60.0));
        assert!(fade(LIFE - FADE) == 0 && fade(LIFE - FADE / 2.0) > 10 && fade(LIFE) == 31);
        let mut splats = ChunkSplats::default();
        splats.land(Vec3::ZERO, Vec3::Y, 6.0, TAG);
        assert!(splats.age(LIFE - 1.0, LIFE).is_empty() && splats.age(1.0, LIFE) == [Entity::PLACEHOLDER] && splats.list.is_empty());
    }
}
