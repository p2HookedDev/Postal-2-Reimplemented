use std::collections::VecDeque;
use std::f32::consts::TAU;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::ecs::prelude::{Commands, DetectChanges, Entity, Query, Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::light::{ClusteredDecal, SimulationLightSystems};
use bevy::math::{Mat3, Quat, Vec3};
use bevy::transform::components::{GlobalTransform, Transform};
use p2_host::frame_times::FrameTimes;
use p2_host::settings::{NORMAL_FLUID_DETAIL, ModernLevel, Settings};
use p2_math::Vector;
use p2_handoff::FluidType;
use rustc_hash::{FxHashMap, FxHashSet};

use super::kicks::{Kicks, MOST_MOVE, splashed, touched_floor};
use super::layer::{Floor, LiquidLayer, fluid_life};
use super::{LiquidMover, LiquidMovers, MoverPart, PlayerBob, Side};
use crate::effects::wounds::aged_tag;
use crate::modern::modern_level;
use crate::world::frame_facts::FrameFacts;
use crate::world::level_collision::LevelCollision;

const PRINTS_SPAN: &str = "liquids: prints";
/// Projector bit 31 on BSP, terrain and static meshes (bits 16-18); other bits must match `decal_walk.wesl`.
const PRINT_TAG: u32 = 1 << 31 | 0x7_0000;
const PRINT_LEFT: u32 = 0x100;
const PRINT_SMEAR: u32 = 0x200;
const WET_SHIFT: u32 = 22;
const END_WET_SHIFT: u32 = 26;
const WET_STEPS: f32 = 15.0;
const FULL_DEPTH: f32 = 0.1;
const PRINT_LIFE: f32 = 30.0;
const MOST_PRINTS: usize = 128;
const MOST_SMEARS: usize = 128;
const LOAD_KEPT: f32 = 10.0;
const FOOT_LOAD: f32 = 72.0;
const BODY_LOAD: f32 = 160.0;
const PRINT_SHARE: f32 = 0.25;
const SMEAR_SHARE: f32 = 0.15;
const LEAST_VOLUME: f32 = 0.3;
const STANDING: f32 = 20.0;
const TRACE_RISE: f32 = 8.0;
const PLANT_SPEED: f32 = 40.0;
const MOVING_SPEED: f32 = 15.0;
const MOVED_SECONDS: f32 = 0.5;
const STRIDE: f32 = 24.0;
const LONGEST_STRIDE: f32 = 72.0;
const HIDDEN_STEP: f32 = 60.0;
const HIDDEN_SIDE: f32 = 7.0;
const HIDDEN_REACH: f32 = 96.0;
const SMEAR_SPACING: [f32; 2] = [12.0, 16.0];
const PRINT_SIZE: [f32; 2] = [10.0, 24.0];
const SOLE_SHARE: f32 = 0.65;
const PRINT_AHEAD: f32 = 7.0;
const DECAL_DEPTH: f32 = 8.0;

pub(crate) struct PrintsPlugin;

impl Plugin for PrintsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Prints>().add_systems(PostUpdate, (lay_prints, age_prints).chain().after(super::world::step_liquids).before(SimulationLightSystems::AssignLightsToClusters));
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Load {
    volume: f32,
    kind: f32,
    seen: f32,
}

#[derive(Debug, Clone, Copy)]
struct Part {
    at: Vector,
    moved: f32,
    print: Option<Vector>,
    trail: Option<(Vector, Option<u32>)>,
}

#[derive(Debug, Clone, Copy)]
struct Body {
    at: Vector,
    moved: f32,
    way: Option<[f32; 2]>,
    travel: f32,
    left: bool,
    fall: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Mark {
    at: Vector,
    way: [f32; 2],
    size: [f32; 2],
    tag: u32,
    volume: f32,
}

struct Laid {
    decal: Entity,
    tag: u32,
    age: f32,
}

#[derive(Resource, Default)]
pub(crate) struct Prints {
    loads: FxHashMap<u64, Load>,
    parts: FxHashMap<u64, Part>,
    bodies: FxHashMap<u64, Body>,
    prints: VecDeque<Laid>,
    smears: VecDeque<Laid>,
    ticked_at: f32,
    made: u32,
    bob: Option<(u64, f32)>,
}

impl Prints {
    fn take(&mut self, taken: &[(u32, f32, f32)], carriers: impl Iterator<Item = (u32, u64)>, movers: &[LiquidMover], now: f32) {
        if taken.is_empty() {
            return;
        }
        let keys: FxHashMap<u32, u64> = carriers.collect();
        let feet: FxHashSet<u64> = movers.iter().filter(|mover| matches!(mover.part, MoverPart::Foot(_))).map(|mover| mover.key).collect();
        for &(slot, volume, kind) in taken {
            if let Some(&key) = keys.get(&slot).filter(|_| splashed(kind).is_some_and(bloody)) {
                let most = if feet.contains(&key) { FOOT_LOAD } else { BODY_LOAD };
                let load = self.loads.entry(key).or_insert(Load { volume: 0.0, kind, seen: now });
                load.volume = (load.volume + volume).min(most);
                load.kind = kind;
            }
        }
    }

    fn step(&mut self, movers: &[LiquidMover], now: f32, floor: impl Fn(Vector, f32) -> Option<f32>) -> Vec<Mark> {
        let seconds = now - self.ticked_at;
        self.ticked_at = now;
        if seconds <= 0.0 {
            return Vec::new();
        }
        for mover in movers {
            if let Some(load) = self.loads.get_mut(&mover.key) {
                load.seen = now;
            }
        }
        self.loads.retain(|_, load| now - load.seen <= LOAD_KEPT);
        let hidden = hidden_bodies(movers);
        let (last_parts, last_bodies) = (std::mem::take(&mut self.parts), std::mem::take(&mut self.bodies));
        let mut marks = Vec::new();
        for pelvis in movers.iter().filter(|mover| mover.part == MoverPart::Pelvis) {
            let was = last_bodies.get(&pelvis.body).filter(|was| (pelvis.at - was.at).size() < MOST_MOVE);
            let mut body = was.copied().unwrap_or(Body { at: pelvis.at, moved: f32::NEG_INFINITY, way: None, travel: 0.0, left: false, fall: None });
            let step = [pelvis.at.x - body.at.x, pelvis.at.y - body.at.y];
            let length = step[0].hypot(step[1]);
            if length / seconds >= MOVING_SPEED {
                body.moved = now;
                body.way = unit(step);
            }
            body.at = pelvis.at;
            if hidden.contains(&pelvis.body) {
                let side = match self.bob.filter(|&(seen, _)| seen == pelvis.body) {
                    Some((_, time)) => {
                        let fall = footfall(time);
                        let stepped = now - body.moved <= MOVED_SECONDS && body.fall.is_some_and(|was| was != fall);
                        body.fall = Some(fall);
                        stepped.then_some(if fall.rem_euclid(2) == 0 { Side::Right } else { Side::Left })
                    }
                    None => {
                        body.travel += length;
                        (body.travel >= HIDDEN_STEP).then(|| {
                            body.travel = (body.travel - HIDDEN_STEP).min(HIDDEN_STEP);
                            body.left = !body.left;
                            if body.left { Side::Right } else { Side::Left }
                        })
                    }
                };
                if let Some(side) = side {
                    marks.extend(self.hidden_step(pelvis, body.way.unwrap_or([1.0, 0.0]), side, &floor));
                }
            }
            self.bodies.insert(pelvis.body, body);
        }
        let touching = |mover: &LiquidMover| touched_floor(&floor, mover.at, mover.radius);
        let standing = |body: &Body| floor(body.at, HIDDEN_REACH).filter(|&z| z <= body.at.z).is_none_or(|z| body.at.z - z >= STANDING);
        let moved: Vec<_> = movers
            .iter()
            .map(|mover| {
                let was = last_parts.get(&mover.key).filter(|was| (mover.at - was.at).size() < MOST_MOVE);
                let mut part = was.copied().unwrap_or(Part { at: mover.at, moved: f32::NEG_INFINITY, print: None, trail: None });
                let step = [mover.at.x - part.at.x, mover.at.y - part.at.y];
                let speed = step[0].hypot(step[1]) / seconds;
                if speed >= MOVING_SPEED {
                    part.moved = now;
                }
                part.at = mover.at;
                (mover, part, step, speed)
            })
            .collect();
        let mut smearers: FxHashMap<u64, ((bool, bool, f32), u64, f32)> = FxHashMap::default();
        for &(mover, _, _, speed) in &moved {
            let trunk = matches!(mover.part, MoverPart::Pelvis | MoverPart::Torso);
            let carries = (trunk || matches!(mover.part, MoverPart::Limb | MoverPart::Detached)) && self.loads.contains_key(&mover.key);
            if carries
                && let Some(z) = touching(mover)
                && (mover.part != MoverPart::Detached || mover.at.z - z <= mover.radius + 1.0)
            {
                let rank = (trunk, speed > 0.0, mover.radius);
                let best = smearers.entry(mover.body).or_insert((rank, mover.key, z));
                if rank > best.0 {
                    *best = (rank, mover.key, z);
                }
            }
        }
        for (mover, mut part, step, speed) in moved {
            match mover.part {
                MoverPart::Foot(side) => {
                    let body = self.bodies.get(&mover.body);
                    let moving = body.is_some_and(|body| now - body.moved <= MOVED_SECONDS) || now - part.moved <= MOVED_SECONDS;
                    let stride = part.print.map(|last| [mover.at.x - last.x, mover.at.y - last.y]);
                    let planted = moving && speed < PLANT_SPEED && stride.is_none_or(|[x, y]| x.hypot(y) >= STRIDE) && self.loads.contains_key(&mover.key);
                    if planted
                        && let Some(z) = touching(mover)
                        && body.is_none_or(standing)
                    {
                        let way = stride.filter(|[x, y]| x.hypot(*y) <= LONGEST_STRIDE).and_then(unit).or(body.and_then(|body| body.way)).or_else(|| unit(step)).unwrap_or([1.0, 0.0]);
                        let middle = Vector::new(mover.at.x + way[0] * PRINT_AHEAD, mover.at.y + way[1] * PRINT_AHEAD, z);
                        if let Some(mark) = self.print(mover.key, middle, way, side) {
                            part.print = Some(Vector::new(mover.at.x, mover.at.y, z));
                            marks.push(mark);
                        }
                    }
                }
                MoverPart::Pelvis | MoverPart::Torso | MoverPart::Limb | MoverPart::Detached => {
                    let touching = smearers.get(&mover.body).filter(|&&(_, key, _)| key == mover.key).map(|&(.., z)| z);
                    if mover.part == MoverPart::Detached && part.trail.is_none()
                        && let Some(z) = touching
                        && let Some(previous) = last_parts.get(&mover.key)
                    {
                        let drop = previous.at.z - mover.at.z;
                        if drop > 90.0 * seconds && (previous.at - mover.at).size() < MOST_MOVE {
                            marks.extend(self.touchdown(mover, z, step));
                        }
                    }
                    marks.extend(self.smear(mover, &mut part, touching, speed > 0.0));
                }
                MoverPart::Head => {}
            }
            self.parts.insert(mover.key, part);
        }
        marks
    }

    fn hidden_step(&mut self, pelvis: &LiquidMover, way: [f32; 2], side: Side, floor: impl Fn(Vector, f32) -> Option<f32>) -> Option<Mark> {
        let off = if side == Side::Left { -HIDDEN_SIDE } else { HIDDEN_SIDE };
        let spot = Vector::new(pelvis.at.x - way[1] * off, pelvis.at.y + way[0] * off, pelvis.at.z);
        let z = floor(spot, HIDDEN_REACH).filter(|&z| z <= pelvis.at.z)?;
        self.print(pelvis.key, Vector::new(spot.x, spot.y, z), way, side)
    }

    fn touchdown(&mut self, mover: &LiquidMover, z: f32, step: [f32; 2]) -> Option<Mark> {
        let width = mover.radius * 2.4;
        let size = [width, width + step[0].hypot(step[1]).min(width * 0.65)];
        let area = size[0] * size[1];
        let volume = self.take_share(mover.key, 0.38, area)?;
        let wet = wetness(volume, area);
        let tag = PRINT_TAG | PRINT_SMEAR | wet << WET_SHIFT | wet << END_WET_SHIFT;
        Some(Mark { at: Vector::new(mover.at.x, mover.at.y, z), way: unit(step).unwrap_or([1.0, 0.0]), size, tag, volume })
    }

    fn smear(&mut self, mover: &LiquidMover, part: &mut Part, touching: Option<f32>, moved: bool) -> Option<Mark> {
        let Some(z) = touching else {
            part.trail = None;
            return None;
        };
        let here = Vector::new(mover.at.x, mover.at.y, z);
        let Some((mark, start)) = part.trail else {
            part.trail = Some((here, None));
            return None;
        };
        let run = [here.x - mark.x, here.y - mark.y];
        let length = run[0].hypot(run[1]);
        let detached = mover.part == MoverPart::Detached;
        if detached && ((mark.z - z).abs() > mover.radius || length > mover.radius * 6.0) {
            part.trail = Some((here, None));
            return None;
        }
        let interval = if detached { mover.radius * 1.5 } else { spacing(self.made) };
        if !moved || length < interval {
            return None;
        }
        part.trail = Some((here, None));
        let width = if detached { 1.4 } else { 2.0 } * mover.radius;
        let share = if detached { SMEAR_SHARE * 1.8 } else { SMEAR_SHARE };
        let volume = self.take_share(mover.key, share, width * length)?;
        let end = wetness(volume, width * length);
        part.trail = Some((here, Some(end)));
        self.made = self.made.wrapping_add(1);
        let middle = Vector::new((here.x + mark.x) / 2.0, (here.y + mark.y) / 2.0, (here.z + mark.z) / 2.0);
        let size = [width, length + width];
        let tag = PRINT_TAG | PRINT_SMEAR | start.unwrap_or(end) << WET_SHIFT | end << END_WET_SHIFT;
        Some(Mark { at: middle, way: [run[0] / length, run[1] / length], size, tag, volume })
    }

    fn print(&mut self, key: u64, at: Vector, way: [f32; 2], side: Side) -> Option<Mark> {
        let area = PRINT_SIZE[0] * PRINT_SIZE[1] * SOLE_SHARE;
        let volume = self.take_share(key, PRINT_SHARE, area)?;
        let left = if side == Side::Left { PRINT_LEFT } else { 0 };
        let wet = wetness(volume, area);
        Some(Mark { at, way, size: PRINT_SIZE, tag: PRINT_TAG | left | wet << WET_SHIFT, volume })
    }

    fn take_share(&mut self, key: u64, share: f32, area: f32) -> Option<f32> {
        let load = self.loads.get_mut(&key).filter(|load| splashed(load.kind).is_some_and(bloody))?;
        let volume = (load.volume * share).min(FULL_DEPTH * area);
        if volume < LEAST_VOLUME {
            return None;
        }
        load.volume -= volume;
        Some(volume)
    }

    fn lay(&mut self, tag: u32, decal: Entity) -> Option<Entity> {
        let (list, most) = if tag & PRINT_SMEAR != 0 { (&mut self.smears, MOST_SMEARS) } else { (&mut self.prints, MOST_PRINTS) };
        list.push_back(Laid { decal, tag, age: 0.0 });
        if list.len() > most { list.pop_front().map(|laid| laid.decal) } else { None }
    }

    fn age(&mut self, step: f32, life: f32) -> Vec<Entity> {
        let mut ended = Vec::new();
        for list in [&mut self.prints, &mut self.smears] {
            for laid in list.iter_mut() {
                laid.age += step;
            }
            while list.front().is_some_and(|laid| laid.age >= life) {
                ended.extend(list.pop_front().map(|laid| laid.decal));
            }
        }
        ended
    }

    fn clear(&mut self, commands: &mut Commands) {
        for laid in self.prints.drain(..).chain(self.smears.drain(..)) {
            despawn(commands, laid.decal);
        }
        self.loads.clear();
        self.parts.clear();
        self.bodies.clear();
    }
}

fn bloody(kind: FluidType) -> bool {
    matches!(kind, FluidType::Blood | FluidType::BloodyPuke | FluidType::BloodyUrine)
}

fn footfall(time: f32) -> i64 {
    (time * 16.0 / TAU - 0.75).floor() as i64
}

fn unit([x, y]: [f32; 2]) -> Option<[f32; 2]> {
    let length = x.hypot(y);
    (length > 1e-3).then(|| [x / length, y / length])
}

fn wetness(volume: f32, area: f32) -> u32 {
    (volume / area / FULL_DEPTH * WET_STEPS).round().clamp(1.0, WET_STEPS) as u32
}

fn spacing(made: u32) -> f32 {
    let unit = (made.wrapping_mul(0x9e37_79b9) >> 8) as f32 / 16_777_216.0;
    SMEAR_SPACING[0] + (SMEAR_SPACING[1] - SMEAR_SPACING[0]) * unit
}

fn hidden_bodies(movers: &[LiquidMover]) -> FxHashSet<u64> {
    let mut bodies: FxHashMap<u64, (u32, bool)> = FxHashMap::default();
    for mover in movers {
        let (parts, pelvis) = bodies.entry(mover.body).or_insert((0, true));
        *parts += 1;
        *pelvis &= mover.part == MoverPart::Pelvis && !mover.seen;
    }
    bodies.into_iter().filter(|&(_, (parts, pelvis))| parts == 1 && pelvis).map(|(body, _)| body).collect()
}

fn floor_or_trace(layer: impl Fn(Vector, f32) -> Option<f32>, level: Option<&impl Floor>) -> impl Fn(Vector, f32) -> Option<f32> {
    move |at, reach| layer(at, reach).or_else(|| level?.floor_below(at + Vector::new(0.0, 0.0, TRACE_RISE), reach + TRACE_RISE))
}

fn mark_transform(mark: &Mark, origin: Vec3) -> Transform {
    let way = Vec3::new(mark.way[0], 0.0, mark.way[1]);
    Transform::from_translation(Vec3::new(mark.at.x, mark.at.z, mark.at.y) + origin)
        .with_rotation(Quat::from_mat3(&Mat3::from_cols(way.cross(Vec3::Y), way, Vec3::Y)))
        .with_scale(Vec3::new(mark.size[0], mark.size[1], DECAL_DEPTH))
}

pub(super) fn despawn(commands: &mut Commands, decal: Entity) {
    if let Ok(mut decal) = commands.get_entity(decal) {
        decal.despawn();
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn lay_prints(
    settings: Option<Res<Settings>>,
    facts: Res<FrameFacts>,
    collision: Option<Res<LevelCollision>>,
    movers: Res<LiquidMovers>,
    bob: Res<PlayerBob>,
    kicks: Res<Kicks>,
    mut layer: ResMut<LiquidLayer>,
    mut prints: ResMut<Prints>,
    mut commands: Commands,
    mut times: Option<ResMut<FrameTimes>>,
) {
    let _span = times.as_deref_mut().map(|times| times.span(PRINTS_SPAN));
    let taken = if layer.taken.is_empty() { Vec::new() } else { std::mem::take(&mut layer.taken) };
    let on = modern_level(settings.as_deref(), ModernLevel::Liquids) > 0 && facts.in_play;
    if !on || collision.as_ref().is_some_and(DetectChanges::is_changed) {
        prints.clear(&mut commands);
    }
    if !on {
        return;
    }
    prints.take(&taken, kicks.carriers(), &movers.0, facts.level_time);
    prints.bob = bob.0;
    let lift = facts.origin.y;
    let level = collision.as_deref().and_then(|collision| collision.0.as_deref());
    let marks = prints.step(&movers.0, facts.level_time, floor_or_trace(|at, reach| layer.floor_at(at, lift, reach), level));
    for mark in marks {
        let transform = mark_transform(&mark, facts.origin);
        let decal = commands.spawn((ClusteredDecal { tag: mark.tag, ..ClusteredDecal::default() }, transform, GlobalTransform::from(transform))).id();
        if let Some(old) = prints.lay(mark.tag, decal) {
            despawn(&mut commands, old);
        }
    }
}

fn age_prints(settings: Option<Res<Settings>>, facts: Res<FrameFacts>, mut prints: ResMut<Prints>, mut decals: Query<&mut ClusteredDecal>, mut commands: Commands, mut times: Option<ResMut<FrameTimes>>) {
    let _span = times.as_deref_mut().map(|times| times.span(PRINTS_SPAN));
    let life = fluid_life(settings.as_deref().map_or(NORMAL_FLUID_DETAIL, Settings::fluid_detail), PRINT_LIFE);
    for ended in prints.age(facts.step(), life) {
        despawn(&mut commands, ended);
    }
    for laid in prints.prints.iter().chain(&prints.smears) {
        let tag = aged_tag(laid.tag, life, laid.age, Some(laid.age));
        if let Ok(mut decal) = decals.get_mut(laid.decal)
            && decal.tag != tag
        {
            decal.tag = tag;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::decal_tag::{DRY_SHIFT, FADE_SHIFT};
    use crate::gpu::shaders::shader_const;

    const TICK: f32 = 0.1;

    fn mover(key: u64, body: u64, part: MoverPart, x: f32, y: f32, z: f32) -> LiquidMover {
        LiquidMover { key, body, at: Vector::new(x, y, z), radius: 3.0, seen: true, part }
    }

    const LEVEL_FLOOR: fn(Vector, f32) -> Option<f32> = |_, _| Some(0.0);

    fn loaded(keys: &[u64], volume: f32) -> Prints {
        let mut prints = Prints::default();
        for &key in keys {
            prints.loads.insert(key, Load { volume, kind: 3.0, seen: 0.0 });
        }
        prints
    }

    fn plant(prints: &mut Prints, foot_z: f32, pelvis_z: f32, floor: impl Fn(Vector, f32) -> Option<f32>) -> Vec<Mark> {
        let foot = mover(11, 1, MoverPart::Foot(Side::Right), 0.0, 5.0, foot_z);
        assert!(prints.step(&[mover(10, 1, MoverPart::Pelvis, 0.0, 0.0, pelvis_z), foot], TICK, &floor).is_empty());
        prints.step(&[mover(10, 1, MoverPart::Pelvis, 5.0, 0.0, pelvis_z), foot], 2.0 * TICK, &floor)
    }

    struct Ground(f32);

    impl Floor for Ground {
        fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
            (from.z >= self.0 && from.z - reach <= self.0).then_some(self.0)
        }

        fn clear(&self, _from: Vector, _to: Vector) -> bool {
            true
        }
    }

    #[test]
    fn a_planted_foot_prints_a_quarter_of_its_load() {
        let mut prints = loaded(&[11], 8.0);
        let marks = plant(&mut prints, 2.0, 40.0, LEVEL_FLOOR);
        assert_eq!(marks.len(), 1);
        assert_eq!((marks[0].volume, marks[0].at.z, marks[0].size), (2.0, 0.0, PRINT_SIZE));
        assert_eq!(marks[0].tag & (PRINT_SMEAR | PRINT_LEFT), 0);
        assert_eq!(prints.loads[&11].volume, 6.0);
    }

    #[test]
    fn a_print_too_thin_to_show_is_not_made() {
        let mut prints = loaded(&[11], 1.0);
        assert!(plant(&mut prints, 2.0, 40.0, LEVEL_FLOOR).is_empty());
        assert_eq!(prints.loads[&11].volume, 1.0);
    }

    #[test]
    fn a_print_takes_no_more_than_it_shows_and_the_load_keeps_the_rest() {
        let mut prints = loaded(&[11], 100.0);
        let shows = FULL_DEPTH * (PRINT_SIZE[0] * PRINT_SIZE[1] * SOLE_SHARE);
        let marks = plant(&mut prints, 2.0, 40.0, LEVEL_FLOOR);
        assert_eq!((marks.len(), marks[0].volume, marks[0].tag >> WET_SHIFT & 0xf), (1, shows, 15));
        assert_eq!(prints.loads[&11].volume, 100.0 - shows);
    }

    #[test]
    fn a_foot_ten_units_above_the_floor_still_prints() {
        let mut prints = loaded(&[11], 8.0);
        let marks = plant(&mut prints, 10.0, 40.0, LEVEL_FLOOR);
        assert_eq!((marks.len(), marks[0].at.z), (1, 0.0));
    }

    #[test]
    fn a_corpses_feet_print_nothing() {
        let mut prints = loaded(&[11], 8.0);
        assert!(plant(&mut prints, 2.0, 5.0, LEVEL_FLOOR).is_empty());
        assert_eq!(prints.loads[&11].volume, 8.0);
    }

    #[test]
    fn a_floor_beyond_the_layer_is_found_by_a_trace() {
        let mut prints = loaded(&[11], 8.0);
        let marks = plant(&mut prints, 2.0, 40.0, floor_or_trace(|_, _| None, Some(&Ground(-1.0))));
        assert_eq!((marks.len(), marks[0].at.z), (1, -1.0));
    }

    #[test]
    fn only_blood_loads_a_part() {
        let mut prints = Prints::default();
        let foot = [mover(11, 1, MoverPart::Foot(Side::Right), 0.0, 5.0, 2.0)];
        prints.take(&[(0, 8.0, 3.0), (0, 2.0, 4.0), (0, 5.0, 2.0)], [(0, 11)].into_iter(), &foot, 0.0);
        assert_eq!(prints.loads[&11], Load { volume: 8.0, kind: 3.0, seen: 0.0 });
        let marks = plant(&mut prints, 2.0, 40.0, LEVEL_FLOOR);
        assert_eq!((marks.len(), marks[0].volume), (1, 2.0));
    }

    #[test]
    fn a_load_holds_no_more_than_its_part_carries() {
        let mut prints = Prints::default();
        let movers = [mover(11, 1, MoverPart::Foot(Side::Left), 0.0, 0.0, 2.0), mover(12, 1, MoverPart::Torso, 0.0, 0.0, 6.0)];
        for _ in 0..2 {
            prints.take(&[(0, 50.0, 3.0), (1, 100.0, 3.0)], [(0, 11), (1, 12)].into_iter(), &movers, 0.0);
        }
        assert_eq!((prints.loads[&11].volume, prints.loads[&12].volume), (FOOT_LOAD, BODY_LOAD));
    }

    #[test]
    fn a_dragged_corpse_smears_once_per_segment_from_its_pelvis() {
        let parts = [(50, MoverPart::Pelvis, 9.0), (51, MoverPart::Torso, 8.0), (52, MoverPart::Limb, 5.0), (53, MoverPart::Foot(Side::Left), 4.0)];
        let mut prints = loaded(&[50, 51, 52, 53], 100.0);
        let mut marks = Vec::new();
        for i in 0..30 {
            let movers = parts.map(|(key, part, radius)| LiquidMover { radius, ..mover(key, 5, part, 2.0 * i as f32, 0.0, 4.0) });
            let laid = prints.step(&movers, TICK * (i + 1) as f32, LEVEL_FLOOR);
            assert!(laid.len() <= 1);
            marks.extend(laid);
        }
        assert!(marks.len() >= 3);
        assert!(marks.iter().all(|mark| mark.tag & PRINT_SMEAR != 0 && mark.size[0] == 18.0));
        assert_eq!([51, 52, 53].map(|key| prints.loads[&key].volume), [100.0; 3]);
    }

    #[test]
    fn steps_alternate_and_face_along_the_stride() {
        let mut prints = loaded(&[11, 12], 1000.0);
        let foot_x = |i: u32, phase: u32| 40.0 * ((i + phase) / 4) as f32 + [0.0, 0.0, 20.0, 40.0][((i + phase) % 4) as usize];
        let mut lefts = Vec::new();
        for i in 0..17 {
            let movers = [
                mover(10, 1, MoverPart::Pelvis, 10.0 * i as f32, 0.0, 40.0),
                mover(11, 1, MoverPart::Foot(Side::Left), foot_x(i, 0), -5.0, 2.0),
                mover(12, 1, MoverPart::Foot(Side::Right), foot_x(i, 2), 5.0, 2.0),
            ];
            for mark in prints.step(&movers, TICK * (i + 1) as f32, LEVEL_FLOOR) {
                assert!((mark.way[0] - 1.0).abs() < 1e-5 && mark.way[1].abs() < 1e-5);
                lefts.push(mark.tag & PRINT_LEFT != 0);
            }
        }
        assert!(lefts.len() >= 6);
        assert!(lefts.windows(2).all(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn a_hidden_body_steps_every_stride_on_alternate_sides() {
        let mut prints = loaded(&[20], 1000.0);
        let mut marks = Vec::new();
        for i in 0..17 {
            let pelvis = LiquidMover { seen: false, ..mover(20, 2, MoverPart::Pelvis, 15.0 * i as f32, 0.0, 40.0) };
            marks.extend(prints.step(&[pelvis], TICK * (i + 1) as f32, LEVEL_FLOOR));
        }
        assert_eq!(marks.iter().map(|mark| mark.at.x).collect::<Vec<_>>(), [1.0, 2.0, 3.0, 4.0].map(|n| n * HIDDEN_STEP));
        assert_eq!(marks.iter().map(|mark| mark.at.y).collect::<Vec<_>>(), [1.0, -1.0, 1.0, -1.0].map(|side| side * HIDDEN_SIDE));
        assert_eq!(marks.iter().map(|mark| mark.tag & PRINT_LEFT != 0).collect::<Vec<_>>(), [false, true, false, true]);
        assert!(marks.iter().all(|mark| mark.at.z == 0.0 && mark.way == [1.0, 0.0]));
    }

    #[test]
    fn the_player_steps_on_the_view_bobs_lows_on_the_foot_it_sways_over() {
        let mut prints = loaded(&[20], 1000.0);
        let mut marks = Vec::new();
        let low = |n: f32| (0.75 + n) * TAU / 16.0;
        for i in 0..40 {
            prints.bob = Some((2, low(0.0) - 0.05 + 0.1 * i as f32 * TAU / 16.0));
            let pelvis = LiquidMover { seen: false, ..mover(20, 2, MoverPart::Pelvis, 3.0 * i as f32, 0.0, 40.0) };
            marks.extend(prints.step(&[pelvis], TICK * (i + 1) as f32, LEVEL_FLOOR));
        }
        assert_eq!(marks.len(), 4, "a low every ten ticks: {marks:?}");
        assert_eq!(marks.iter().map(|mark| mark.tag & PRINT_LEFT != 0).collect::<Vec<_>>(), [false, true, false, true]);
        assert!(marks.windows(2).all(|pair| (pair[1].at.x - pair[0].at.x - 30.0).abs() < 1e-3));
    }

    #[test]
    fn a_wet_part_leaves_one_compact_contact_mark_before_sliding() {
        let mut prints = loaded(&[30], 10.0);
        let piece = |z| LiquidMover { radius: 4.0, ..mover(30, 30, MoverPart::Detached, 0.0, 0.0, z) };
        assert!(prints.step(&[piece(24.0)], TICK, LEVEL_FLOOR).is_empty());
        let marks = prints.step(&[piece(3.0)], 2.0 * TICK, LEVEL_FLOOR);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].size[0], marks[0].size[1]);
        assert_eq!(marks[0].volume + prints.loads[&30].volume, 10.0);
        assert!(prints.step(&[piece(3.0)], 3.0 * TICK, LEVEL_FLOOR).is_empty());
    }

    #[test]
    fn detached_parts_need_wet_contact_and_do_not_bridge_a_step() {
        let mut wet = loaded(&[30], 4.0);
        let mut dry = Prints::default();
        for (i, z) in [0.0, 0.0, 10.0, 10.0].into_iter().enumerate() {
            let piece = LiquidMover { radius: 4.0, ..mover(30, 30, MoverPart::Detached, 7.0 * i as f32, 0.0, z + 3.0) };
            let now = TICK * (i + 1) as f32;
            assert!(dry.step(&[piece], now, |_, _| Some(z)).is_empty());
            let marks = wet.step(&[piece], now, |_, _| Some(z));
            assert_eq!(marks.len(), i % 2);
            if let Some(mark) = marks.first() {
                assert_eq!(mark.way, [1.0, 0.0]);
            }
        }
    }

    #[test]
    fn a_dragged_bloody_torso_lays_tapering_segments() {
        let mut prints = loaded(&[30], 40.0);
        let mut marks = Vec::new();
        for i in 0..60 {
            let torso = LiquidMover { radius: 6.0, ..mover(30, 3, MoverPart::Torso, 2.0 * i as f32, 0.0, 3.0) };
            marks.extend(prints.step(&[torso], TICK * (i + 1) as f32, LEVEL_FLOOR));
        }
        assert!(marks.len() >= 6);
        let wet = |mark: &Mark, shift: u32| mark.tag >> shift & 0xf;
        for mark in &marks {
            assert!(mark.tag & PRINT_SMEAR != 0 && mark.size[0] == 12.0);
            let length = mark.size[1] - mark.size[0];
            assert!((SMEAR_SPACING[0]..SMEAR_SPACING[1] + 2.0).contains(&length), "{length}");
        }
        assert!(marks.windows(2).all(|pair| wet(&pair[1], WET_SHIFT) == wet(&pair[0], END_WET_SHIFT)));
        assert!(wet(&marks[marks.len() - 1], END_WET_SHIFT) < wet(&marks[0], END_WET_SHIFT));
        let laid: f32 = marks.iter().map(|mark| mark.volume).sum();
        assert!((prints.loads[&30].volume + laid - 40.0).abs() < 1e-3);
    }

    #[test]
    fn the_oldest_prints_and_smears_give_way() {
        let mut prints = Prints::default();
        let prints_out = (0..130).filter(|_| prints.lay(PRINT_TAG, Entity::PLACEHOLDER).is_some()).count();
        let smears_out = (0..136).filter(|_| prints.lay(PRINT_TAG | PRINT_SMEAR, Entity::PLACEHOLDER).is_some()).count();
        assert_eq!((prints.prints.len(), prints.smears.len(), prints_out, smears_out), (MOST_PRINTS, MOST_SMEARS, 2, 8));
    }

    #[test]
    fn loads_grow_from_what_each_carrier_took() {
        let mut prints = Prints::default();
        let taken = [(2, 1.5, 3.0), (5, 0.5, 4.6), (9, 4.0, 3.0)];
        prints.take(&taken, [(2, 100), (5, 101)].into_iter(), &[], 0.0);
        prints.take(&taken[..1], [(2, 100)].into_iter(), &[], 0.0);
        assert_eq!(prints.loads.len(), 2);
        assert_eq!((prints.loads[&100].volume, prints.loads[&100].kind), (3.0, 3.0));
        assert_eq!((prints.loads[&101].volume, prints.loads[&101].kind), (0.5, 4.6));
    }

    #[test]
    fn a_load_outlasts_its_part_by_ten_seconds() {
        let mut prints = loaded(&[40], 5.0);
        prints.step(&[mover(40, 4, MoverPart::Limb, 0.0, 0.0, 50.0)], 1.0, LEVEL_FLOOR);
        prints.step(&[], 1.0 + LOAD_KEPT - 0.5, LEVEL_FLOOR);
        assert!(prints.loads.contains_key(&40));
        prints.step(&[], 1.0 + LOAD_KEPT + 0.5, LEVEL_FLOOR);
        assert!(!prints.loads.contains_key(&40));
    }

    #[test]
    fn the_shader_reads_a_prints_tag_as_it_is_written() {
        let shader = crate::gpu::shaders::DECAL_SHADERS;
        let bits = |name: &str| shader_const(shader, name) as u32;
        let names = ["PRINT_LEFT", "PRINT_SMEAR", "PRINT_WET_SHIFT", "PRINT_END_SHIFT", "DRY_SHIFT", "FADE_SHIFT"];
        assert_eq!(names.map(bits), [PRINT_LEFT, PRINT_SMEAR, WET_SHIFT, END_WET_SHIFT, DRY_SHIFT, FADE_SHIFT]);
        assert_eq!(PRINT_TAG & bits("TARGET_ACTOR"), 0);
        assert_eq!(PRINT_TAG & (bits("WOUND") | bits("ALPHA_TEST") | 0x7), 0);
        let dome = ["PRINT_DRIEST", "PRINT_WETTEST"].map(|name| shader_const(shader, name) as f32);
        assert!(dome[0] > 0.5 && dome[0] < dome[1] && dome[1] <= 1.0, "a print's rim stays inside its outline: {dome:?}");
    }

    #[test]
    fn a_print_dries_and_fades_by_steps() {
        let tag = PRINT_TAG | 9 << WET_SHIFT;
        assert_eq!(aged_tag(tag, 30.0, 0.0, Some(0.0)), tag);
        assert_eq!(aged_tag(tag, 3600.0, 100.0, Some(100.0)), tag | 15 << DRY_SHIFT);
        assert_eq!(aged_tag(tag, 30.0, 30.0, Some(30.0)) >> FADE_SHIFT & 0x1f, 31);
    }

    #[test]
    fn a_print_lies_on_the_floor_along_its_way() {
        let mark = Mark { at: Vector::new(1.0, 2.0, 3.0), way: [1.0, 0.0], size: PRINT_SIZE, tag: PRINT_TAG, volume: 1.0 };
        let transform = mark_transform(&mark, Vec3::new(10.0, 20.0, 30.0));
        assert_eq!(transform.translation, Vec3::new(11.0, 23.0, 32.0));
        assert!((transform.rotation * Vec3::Y).abs_diff_eq(Vec3::X, 1e-5));
        assert!((transform.rotation * Vec3::Z).abs_diff_eq(Vec3::Y, 1e-5));
        assert_eq!(transform.scale, Vec3::new(PRINT_SIZE[0], PRINT_SIZE[1], DECAL_DEPTH));
    }
}
