use bevy::math::Vec3;
use p2_bevy_assets::to_bevy;
use p2_particles::SpriteParticle;
use p2_handoff::FluidType;
use rustc_hash::{FxHashMap, FxHashSet};

use super::air_draw::{AirLiquids, Shape};
use super::drops::{Drop, Drops, Feed, SheetFeed, due};
use crate::effects::particle_frame::{DrawnActor, DrawnParticles, LiquidRole, Pour};
use crate::effects::particle_throw::{METRE, between};

const THREAD_SHARE: f32 = 8.0;
const THREAD_RADIUS: [f32; 2] = [0.25, 0.35];
const THREAD_LIFE: [f32; 2] = [0.9, 1.1];
const MOST_THREAD_LIFE: f32 = 2.0;
const THREAD_DRAG: f32 = 2.0;
const THREAD_POUR: f32 = 15.0;
const THREAD_SWAY: f32 = 10.0;
const THREAD_JITTER: f32 = 1.5;
const SWAY_RATE: f32 = 0.6;
const SWAY_SEED: u32 = 0x9e37_79b9;
const THREAD_SEEN: f32 = 0.7;
const THREAD_HOPS: f32 = 8.0;
const PROBE_STEP: f32 = 1.0 / 60.0;
const REPROBE: f32 = 1.0;
const CEILING_RADIUS: [f32; 2] = [0.3, 0.4];
const CEILING_GRAVITY: f32 = 500.0;
const CEILING_REACH: f32 = 1024.0;
const CEILING_LIFE: f32 = 1.5;
const LEAST_LIFE: f32 = 0.3;
const CEILING_POUR: f32 = 2.0;
const CEILING_HOPS: usize = 2;
const WHOLE_UNTIL: f32 = 0.5;
const NEWBORN_STEP: f32 = 1.0;
pub(super) const HOP_LIFT: f32 = 1.0;
pub(super) const HOP: SheetFeed = SheetFeed {
    shape: Shape::Bloom,
    spread: 50.0,
    speed: [0.15 * METRE, 0.35 * METRE],
    length: [4.0, 7.0],
    width: [4.5, 8.0],
    life: [0.3, 0.5],
    gravity: [2.0 * METRE, 2.5 * METRE],
    drag: [0.0; 2],
};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Fall {
    at: Vec3,
    normal: Vec3,
    seconds: f32,
}

struct Splash {
    fall: Fall,
    waited: f32,
    hops: usize,
    source: u64,
}

#[derive(Default)]
struct Thread {
    probed: Option<(Vec3, Option<Fall>)>,
    owed: f32,
    hops_owed: f32,
}

struct Tick<'a, H> {
    origin: Vec3,
    seconds: f32,
    cap: usize,
    hit: &'a H,
}

#[derive(Default)]
pub(super) struct Drips {
    threads: FxHashMap<u64, Thread>,
    ceilings: FxHashMap<(u64, usize), u32>,
    splashes: Vec<Splash>,
    clock: f32,
}

pub(super) fn drip<H: Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)> + Sync>(air: &mut AirLiquids, drawn: &DrawnParticles, origin: Vec3, seconds: f32, cap: usize, hit: &H) {
    let tick = Tick { origin, seconds, cap, hit };
    let AirLiquids { drops, drips, .. } = &mut *air;
    drips.clock += seconds;
    let (mut live, mut lit) = (FxHashSet::default(), Vec::new());
    for actor in drawn.actors.iter().filter(|actor| actor.drawn) {
        let Some(liquid) = actor.liquid.filter(|liquid| liquid.kind == FluidType::Blood) else { continue };
        let id = actor.parent.to_bits();
        let thrown = match (liquid.role, liquid.pour) {
            (LiquidRole::Drip, Some(pour)) => drips.thread(drops, id, &pour, &tick),
            (LiquidRole::Trail, _) => drips.ceiling(drops, id, actor, &tick),
            _ => continue,
        };
        live.insert(id);
        if thrown {
            lit.push(id);
        }
    }
    drips.threads.retain(|id, _| live.contains(id));
    drips.ceilings.retain(|(id, _), _| live.contains(id));
    drips.land(drops, seconds, cap);
    for id in lit {
        air.light_drops_of(id);
    }
}

impl Drips {
    fn thread<H: Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)> + Sync>(&mut self, drops: &mut Drops, id: u64, pour: &Pour, tick: &Tick<H>) -> bool {
        let from = Vec3::from(to_bevy(pour.from)) + tick.origin;
        let [low, high] = pour.velocity.map(|end| Vec3::from(to_bevy(end)));
        let gravity = -pour.acceleration.z;
        let thread = self.threads.entry(id).or_default();
        let fall = match thread.probed {
            Some((probed, fall)) if probed.distance(from) < REPROBE => fall,
            _ => {
                let probe = Drop { life: MOST_THREAD_LIFE, gravity, drag: THREAD_DRAG, ..Drop::thrown(from, (low + high) * 0.5, 0.0, FluidType::Blood, 0.0, id) };
                let fall = fall_of(probe, tick.hit);
                thread.probed = Some((from, fall));
                fall
            }
        };
        if !pour.flowing {
            return false;
        }
        let reach = fall.map_or(0.0, |fall| fall.seconds / THREAD_SEEN);
        let life = THREAD_LIFE.map(|life| life.max(reach).min(MOST_THREAD_LIFE));
        if let Some(fall) = fall.filter(|fall| fall.seconds <= THREAD_SEEN * life[0]) {
            let hops = due(&mut thread.hops_owed, THREAD_HOPS, tick.seconds);
            self.splashes.extend((0..hops).map(|_| Splash { fall, waited: 0.0, hops: 1, source: id }));
        }
        let swing = |channel: u32| gradient1(self.clock * SWAY_RATE, id as u32 ^ channel);
        let sway = Vec3::new(swing(0), 0.0, swing(SWAY_SEED)) * THREAD_SWAY;
        let rate = pour.rate * THREAD_SHARE;
        let velocity = [low + sway - THREAD_JITTER, high + sway + THREAD_JITTER];
        let feed = Feed { source: id, kind: FluidType::Blood, from, velocity, radius: THREAD_RADIUS, life, gravity, pours: false };
        let first = drops.list.len();
        drops.throw_from(&feed, 1.0, due(&mut thread.owed, rate, tick.seconds), tick.seconds, tick.cap);
        for drop in &mut drops.list[first..] {
            (drop.drag, drop.volume) = (THREAD_DRAG, THREAD_POUR / rate);
        }
        drops.list.len() > first
    }

    fn ceiling<H: Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)>>(&mut self, drops: &mut Drops, id: u64, actor: &DrawnActor, tick: &Tick<H>) -> bool {
        let mut thrown = false;
        for (index, emitter) in actor.emitters.iter().enumerate() {
            let last = self.ceilings.get(&(id, index)).copied();
            for sprite in emitter.sprites.iter().filter(|sprite| last.is_none_or(|last| sprite.serial > last) && newborn(sprite)) {
                let seen = self.ceilings.entry((id, index)).or_insert(sprite.serial);
                *seen = (*seen).max(sprite.serial);
                let at = Vec3::from(to_bevy(sprite.location)) + tick.origin;
                let fall = (tick.hit)(at, at - Vec3::Y * CEILING_REACH).map(|(land, normal)| Fall { at: land, normal, seconds: (2.0 * (at.y - land.y) / CEILING_GRAVITY).max(0.0).sqrt() });
                let life = fall.map_or(CEILING_LIFE, |fall| (fall.seconds / WHOLE_UNTIL).max(LEAST_LIFE));
                let radius = between(CEILING_RADIUS, drops.unit());
                let count = drops.list.len();
                drops.throw(Drop { life, gravity: CEILING_GRAVITY, ..Drop::thrown(at, Vec3::ZERO, radius, FluidType::Blood, CEILING_POUR, id) }, tick.cap);
                if drops.list.len() > count {
                    self.splashes.extend(fall.map(|fall| Splash { fall, waited: 0.0, hops: CEILING_HOPS, source: id }));
                    thrown = true;
                }
            }
        }
        thrown
    }

    fn land(&mut self, drops: &mut Drops, seconds: f32, cap: usize) {
        self.splashes.retain_mut(|splash| {
            splash.waited += seconds;
            if splash.waited < splash.fall.seconds {
                return true;
            }
            let Fall { at, normal, .. } = splash.fall;
            for _ in 0..splash.hops {
                drops.tear(&HOP, at + normal * HOP_LIFT, normal, FluidType::Blood, splash.source, cap);
            }
            false
        });
    }
}

fn newborn(sprite: &SpriteParticle) -> bool {
    let moved = Vec3::from(to_bevy(sprite.location - sprite.previous));
    moved.y < 0.0 && moved.length() < NEWBORN_STEP
}

fn fall_of(drop: Drop, hit: &(impl Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)> + Sync)) -> Option<Fall> {
    let mut probe = Drops::default();
    probe.list.push(Drop { volume: 1.0, ..drop });
    let (mut landed, mut seconds) = (Vec::new(), 0.0);
    while landed.is_empty() && !probe.list.is_empty() {
        seconds += PROBE_STEP;
        probe.step(PROBE_STEP, hit, &[], &mut landed);
    }
    landed.first().map(|landing| Fall { at: landing.at, normal: landing.normal, seconds })
}

pub(super) fn gradient1(x: f32, seed: u32) -> f32 {
    let cell = x.floor();
    let f = x - cell;
    let slope = |at: f32| 2.0 * hash_unit(at as i32 as u32 ^ seed) - 1.0;
    let fade = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let (low, high) = (slope(cell) * f, slope(cell + 1.0) * (f - 1.0));
    2.0 * (low + (high - low) * fade)
}

fn hash_unit(n: u32) -> f32 {
    let state = n.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    ((word >> 22) ^ word) as f32 / 4_294_967_296.0
}

#[cfg(test)]
mod tests {
    use p2_math::Vector;

    use super::*;
    use crate::effects::liquids::LiquidLanding;
    use crate::effects::particle_frame::{DrawnEmitter, Liquid};
    use crate::gpu::shaders::shader_const;

    const DROPS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_drops.wesl"));
    const STEP: f32 = 1.0 / 60.0;

    fn floor(from: Vec3, to: Vec3) -> Option<(Vec3, Vec3)> {
        (from.y > 0.0 && to.y <= 0.0).then(|| (from.lerp(to, from.y / (from.y - to.y)), Vec3::Y))
    }

    fn bleeding(role: LiquidRole, pour: Option<Pour>, emitters: Vec<DrawnEmitter>) -> DrawnParticles {
        let liquid = Liquid { kind: FluidType::Blood, role, burning: false, pour };
        DrawnParticles { actors: vec![DrawnActor { drawn: true, liquid: Some(liquid), emitters, ..DrawnActor::default() }], ..DrawnParticles::default() }
    }

    fn run(air: &mut AirLiquids, drawn: &DrawnParticles, frames: usize) -> Vec<LiquidLanding> {
        let mut landed = Vec::new();
        for _ in 0..frames {
            drip(air, drawn, Vec3::ZERO, STEP, usize::MAX, &floor);
            air.drops.step(STEP, floor, &[], &mut landed);
        }
        landed
    }

    fn count(air: &AirLiquids, shape: Option<Shape>) -> usize {
        air.drops.list.iter().filter(|drop| drop.sheet.map(|sheet| sheet.shape) == shape).count()
    }

    #[test]
    fn a_leak_pours_an_unbroken_thread_that_feeds_the_pool_and_hops_where_it_lands() {
        let pour = Pour { from: Vector::new(0.0, 0.0, 40.0), velocity: [Vector::new(15.0, 0.0, 0.0); 2], acceleration: Vector::new(0.0, 0.0, -550.0), rate: 15.0, flowing: true };
        let mut air = AirLiquids::default();
        let landed = run(&mut air, &bleeding(LiquidRole::Drip, Some(pour), Vec::new()), 60);
        let falling: Vec<&Drop> = air.drops.list.iter().filter(|drop| drop.sheet.is_none()).collect();
        assert!((118..=120).contains(&(falling.len() + landed.len())), "{} {}", falling.len(), landed.len());
        let within = |value: f32, [low, high]: [f32; 2]| (low..=high).contains(&value);
        assert!(falling.iter().all(|drop| within(drop.radius, THREAD_RADIUS) && within(drop.life, THREAD_LIFE) && drop.drag == THREAD_DRAG));
        let poured: f32 = landed.iter().map(|landing| landing.volume).sum();
        assert!((0.45..0.65).contains(&(poured / THREAD_POUR)), "{poured}");
        assert!(landed.iter().all(|landing| landing.at.y.abs() < 1e-3 && landing.at.x > 0.0));
        assert!(count(&air, Some(Shape::Bloom)) >= 1, "it hops where it lands");
        let before = count(&air, None);
        run(&mut air, &bleeding(LiquidRole::Drip, Some(Pour { flowing: false, ..pour }), Vec::new()), 1);
        assert!(count(&air, None) <= before, "a stopped leak pours nothing");
    }

    #[test]
    fn a_ceiling_trail_lets_each_new_drip_fall_whole_into_the_pool_and_hop() {
        let sprite = |serial: u32, fallen: f32| SpriteParticle {
            location: Vector::new(0.0, 0.0, 100.0 - fallen),
            previous: Vector::new(0.0, 0.0, 100.0),
            size: [2.0; 2],
            up: Vector::new(0.0, 0.0, 2.0),
            right: Vector::new(2.0, 0.0, 0.0),
            color: [255; 4],
            uv: [0.0, 0.0, 1.0, 1.0],
            blend: None,
            serial,
        };
        let emitter = DrawnEmitter { sprites: vec![sprite(0, 0.0), sprite(1, 0.1), sprite(2, 30.0)], ..DrawnEmitter::default() };
        let drawn = bleeding(LiquidRole::Trail, None, vec![emitter]);
        let mut air = AirLiquids::default();
        assert!(run(&mut air, &drawn, 1).is_empty());
        assert_eq!(count(&air, None), 1, "only the drip just let go falls");
        let drop = air.drops.list[0];
        let fall = (2.0 * 99.9 / CEILING_GRAVITY).sqrt();
        assert!((drop.life - fall / WHOLE_UNTIL).abs() < 1e-3 && drop.volume == CEILING_POUR && drop.gravity == CEILING_GRAVITY);
        assert!(WHOLE_UNTIL <= shader_const(DROPS, "ERODE_FROM") as f32, "it lands before it erodes");
        let landed = run(&mut air, &drawn, 40);
        assert_eq!(landed.len(), 1);
        assert!(landed[0].volume == CEILING_POUR && landed[0].at.y.abs() < 1e-3);
        assert_eq!((count(&air, None), count(&air, Some(Shape::Bloom))), (0, CEILING_HOPS));
    }

    #[test]
    fn the_sway_is_smooth_gradient_noise_within_one() {
        let samples: Vec<f32> = (0..400).map(|step| gradient1(step as f32 / 50.0, 7)).collect();
        assert!(samples.iter().all(|value| value.abs() <= 1.0));
        assert!(samples.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 0.2));
        assert!(samples.iter().step_by(50).all(|value| value.abs() < 1e-6), "zero at each whole number");
        assert!(samples.iter().any(|value| value.abs() > 0.2));
    }
}
