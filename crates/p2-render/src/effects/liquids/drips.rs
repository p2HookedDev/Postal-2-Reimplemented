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

struct Probe {
    from: Vec3,
    aim: Vec3,
    gravity: f32,
    fall: Option<Fall>,
}

#[derive(Default)]
struct Thread {
    probed: Option<Probe>,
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
    for actor in &drawn.actors {
        let Some(liquid) = actor.liquid.filter(|liquid| liquid.kind == FluidType::Blood) else { continue };
        let id = actor.parent.to_bits();
        let thrown = match (liquid.role, liquid.pour) {
            (LiquidRole::Drip, Some(pour)) if actor.drawn => {
                live.insert((id, None));
                drips.thread(drops, id, &pour, &tick)
            }
            (LiquidRole::Trail, _) => {
                live.extend(actor.emitters.iter().enumerate().map(|(index, emitter)| (id, Some(emitter.source.unwrap_or(index)))));
                actor.drawn && drips.ceiling(drops, id, actor, &tick)
            }
            _ => continue,
        };
        if thrown {
            lit.push(id);
        }
    }
    drips.threads.retain(|&id, _| live.contains(&(id, None)));
    drips.ceilings.retain(|&(id, source), _| live.contains(&(id, Some(source))));
    drips.land(drops, seconds, cap);
    for id in lit {
        air.light_drops_of(id);
    }
}

impl Drips {
    fn thread<H: Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)> + Sync>(&mut self, drops: &mut Drops, id: u64, pour: &Pour, tick: &Tick<H>) -> bool {
        let rate = pour.rate * THREAD_SHARE;
        let volume = THREAD_POUR * pour.width_scale.powi(3) / rate;
        if !pour.flowing || !volume.is_finite() || volume <= 0.0 {
            return false;
        }
        let from = Vec3::from(to_bevy(pour.from)) + tick.origin;
        let [low, high] = pour.velocity.map(|end| Vec3::from(to_bevy(end)));
        let aim = (low + high) * 0.5;
        let gravity = -pour.acceleration.z;
        let thread = self.threads.entry(id).or_default();
        let fall = match &thread.probed {
            Some(probe) if probe.from.distance(from) < REPROBE && probe.aim == aim && probe.gravity == gravity => probe.fall,
            _ => {
                let drop = Drop { life: MOST_THREAD_LIFE, gravity, drag: THREAD_DRAG, ..Drop::thrown(from, aim, 0.0, FluidType::Blood, 0.0, id) };
                let fall = fall_of(drop, tick.hit);
                thread.probed = Some(Probe { from, aim, gravity, fall });
                fall
            }
        };
        let reach = fall.map_or(0.0, |fall| fall.seconds / THREAD_SEEN);
        let life = THREAD_LIFE.map(|life| life.max(reach).min(MOST_THREAD_LIFE));
        if let Some(fall) = fall.filter(|fall| fall.seconds <= THREAD_SEEN * life[0]) {
            let hops = due(&mut thread.hops_owed, THREAD_HOPS * pour.width_scale.min(1.0), tick.seconds);
            self.splashes.extend((0..hops).map(|_| Splash { fall, waited: 0.0, hops: 1, source: id }));
        }
        let swing = |channel: u32| gradient1(self.clock * SWAY_RATE, id as u32 ^ channel);
        let sway = Vec3::new(swing(0), 0.0, swing(SWAY_SEED)) * THREAD_SWAY;
        let velocity = [low + sway - THREAD_JITTER, high + sway + THREAD_JITTER];
        let radius = THREAD_RADIUS.map(|r| r * pour.width_scale);
        let feed = Feed { source: id, kind: FluidType::Blood, from, velocity, radius, life, gravity, pours: false };
        let first = drops.list.len();
        drops.throw_from(&feed, 1.0, due(&mut thread.owed, rate, tick.seconds), tick.seconds, tick.cap);
        for drop in &mut drops.list[first..] {
            (drop.drag, drop.volume) = (THREAD_DRAG, volume);
        }
        drops.list.len() > first
    }

    fn ceiling<H: Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)>>(&mut self, drops: &mut Drops, id: u64, actor: &DrawnActor, tick: &Tick<H>) -> bool {
        let mut thrown = false;
        for (index, emitter) in actor.emitters.iter().enumerate() {
            let key = (id, emitter.source.unwrap_or(index));
            let last = self.ceilings.get(&key).copied();
            for sprite in emitter.sprites.iter().filter(|sprite| last.is_none_or(|last| sprite.serial > last) && newborn(sprite)) {
                let seen = self.ceilings.entry(key).or_insert(sprite.serial);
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
#[path = "../../../../p2-tests/unit/p2-render/effects/liquids/drips.rs"]
mod tests;
