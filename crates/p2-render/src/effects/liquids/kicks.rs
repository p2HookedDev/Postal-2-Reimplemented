use std::collections::hash_map::Entry;
use std::f32::consts::TAU;

use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::math::Vec3;
use bevy::render::render_resource::ShaderType;
use p2_host::frame_times::FrameTimes;
use p2_host::settings::{ModernLevel, Settings};
use p2_math::Vector;
use p2_handoff::{FluidType, ObjectId};
use rustc_hash::{FxHashMap, FxHashSet};

use super::air_draw::{AirLiquids, Shape};
use super::drips::HOP_LIFT;
use super::drops::{Drop, Drops, GRAVITY, SheetFeed, drop_cap};
use super::layer::{FILM, LayerFrame, LiquidLayer, MOST_CARRIERS, PlaneTile, TEXEL, TILE, column};
use super::{LiquidLanding, LiquidMover, LiquidMovers, MoverPart};
use crate::effects::particle_frame::Blast;
use crate::effects::particle_throw::{between, in_cone, next_unit};
use crate::modern::modern_level;
use crate::world::frame_facts::FrameFacts;

pub(crate) const MOST_KICKS: u32 = 8;
/// A probe's words after the reach words: wave, emptied volume times `EMPTIED_SCALE`, top kind word, floor.
pub(crate) const PROBE_WORDS: u32 = 4;
/// Constants here mirror `liquid_layer.wesl`.
pub(crate) const REFILL: f32 = 3.0;
pub const THROWN: f32 = 0.4;
const BLAST: u32 = 0;
const MOVER: u32 = 1;
const TRAIL: u32 = 2;
const IMPULSE: u32 = 3;
const PICK: u32 = 4;
const SLOT_WAIT: u32 = 4;
const STAND_IN: f32 = 6.0;
const STAND_IN_REACH: f32 = 96.0;
const PLANE_BELOW: f32 = TEXEL;
const BELOW: f32 = 24.0;
const MOST_RECENT: usize = 32;
const CRATER_GROWTH: f32 = 768.0;
const LEAST_CRATER: f32 = 7.0;
const MOST_CRATER: f32 = 64.0;
const PROBE_WAIT: f32 = 0.5;
const EMPTIED_SCALE: f32 = 256.0;
const LEAST_THROWN: f32 = 0.5;
const IMPULSE_SPEED: f32 = 60.0;
const IMPULSE_INTO: f32 = 200.0;
const IMPULSE_LIFE: f32 = 0.2;
const IMPULSE_VOLUME: f32 = 4.0;
const IMPULSE_WEIGHT: [f32; 2] = [0.3, 1.5];
const MOST_IMPULSE_PUSH: f32 = 400.0;
const IMPULSE_RADIAL: f32 = 0.3;
const IMPULSE_CRATER: [f32; 2] = [2.0, 6.0];
const IMPULSE_REACH: f32 = 3.0;
const STILL_SLIDE: f32 = 20.0;
const IMPULSE_MERGE: f32 = 4.0;
const MOST_IMPULSES: usize = 24;
const SPLASHBACK_SPEED: f32 = 150.0;
const WET_REACH: f32 = 10.0;
const WET_SECONDS: f32 = 1.5;
const MOST_WET: usize = 256;
const SPLASHBACK_SHARE: f32 = 0.15;
const SPLASHBACK_ENERGY: f32 = 20_000.0;
const SPLASHBACK_DROPS: [f32; 2] = [4.0, 12.0];
const SPLASHBACK_RADIUS: [f32; 2] = [0.3, 0.6];
const SPLASHBACK_PACE: [f32; 2] = [0.3, 0.6];
const SPLASHBACK_CONE: f32 = 35.0;
const CROWN_SPEED: f32 = 400.0;
const SPLASHBACK_RATE: usize = 60;
const DROP_VOLUME: f32 = 3.0;
const SPLASH_DROPS: [f32; 2] = [4.0, 24.0];
const CROWN_SHARE: f32 = 0.3;
const SPLASH_RADIUS: [f32; 2] = [0.3, 0.8];
const SPLASH_SPEED: [f32; 2] = [150.0, 400.0];
const SPLASH_CONE: f32 = 30.0;
const SPLASH_LEAN: f32 = 0.9;
const ALONG: f32 = 0.5;
const CROWN: SheetFeed = SheetFeed {
    shape: Shape::Sheet,
    spread: 25.0,
    speed: [0.8, 1.2],
    length: [4.0, 10.0],
    width: [3.0, 6.0],
    life: [0.4, 0.8],
    gravity: [GRAVITY; 2],
    drag: [0.3, 0.8],
};
const BLOODY: f32 = 0.15;
/// A kind word is `fire * KINDS + kind + share * SHARE_SCALE`.
const KINDS: u32 = 16;
const SHARE_SCALE: f32 = 0.98;
const RESTING: f32 = 15.0;
const MOVER_REACH: f32 = 2.5;
const TOUCH: f32 = 8.0;
const TRAIL_SPACING: f32 = 1.5;
const LEAST_TRAIL: f32 = 8.0;
const MOST_TRAIL: usize = 32;
const FALL_SPEED: f32 = 150.0;
const FALL_REACH: f32 = 3.0;
const FALL_PUSH: f32 = 0.5;
const MOST_FALLS: usize = 4;
pub(super) const MOST_MOVE: f32 = 64.0;

/// Must match `Kick` in `liquid_layer.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub struct Kick {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub reach: f32,
    pub crater: f32,
    pub push: f32,
    pub way_x: f32,
    pub way_y: f32,
    pub age: f32,
    pub wave: u32,
    pub probe: u32,
    pub kind: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Blow {
    at: Vector,
    reach: f32,
    crater: f32,
    push: f32,
    way: [f32; 2],
    born: f32,
    wave: u32,
    probe: u32,
    kind: u32,
}

impl Blow {
    fn of(blast: &Blast, born: f32, wave: u32, probe: u32) -> Self {
        let crater = (blast.radius * blast.radius / CRATER_GROWTH).max(LEAST_CRATER).min(0.5 * blast.radius).min(MOST_CRATER);
        Self { at: blast.at, reach: blast.radius, crater, push: blast.push, way: [blast.way.x, blast.way.y], born, wave, probe, kind: BLAST }
    }

    fn kick(&self, [x, y]: [f32; 2], z: f32, [way_x, way_y]: [f32; 2], now: f32) -> Kick {
        Kick { x: x / TEXEL, y: y / TEXEL, z, reach: self.reach / TEXEL, crater: self.crater / TEXEL, push: self.push, way_x, way_y, age: now - self.born, wave: self.wave, probe: self.probe, kind: self.kind }
    }

    fn on_tile(&self, corner: Vector, [lo, hi]: [f32; 2], lift: f32, now: f32) -> Option<Kick> {
        let z = self.at.z + lift;
        let gap = (self.at.x - self.at.x.clamp(corner.x, corner.x + TILE)).hypot(self.at.y - self.at.y.clamp(corner.y, corner.y + TILE));
        let above = if self.kind == PICK { self.reach + TOUCH } else { self.reach };
        (gap < self.reach && z > lo - BELOW && z < hi + above).then(|| self.kick([self.at.x - corner.x, self.at.y - corner.y], z, self.way, now))
    }

    fn columns(&self) -> [i32; 4] {
        let reach = Vector::new(self.reach, self.reach, 0.0);
        let ([x0, y0], [x1, y1]) = (column(self.at - reach), column(self.at + reach));
        [x0.saturating_sub(1), y0.saturating_sub(1), x1.saturating_add(1), y1.saturating_add(1)]
    }

    fn on_plane(&self, tile: &PlaneTile, now: f32) -> Option<Kick> {
        let [x, y, rise] = [tile.along, tile.across, tile.normal].map(|axis| (self.at - tile.corner).dot(axis));
        let gap = (x - x.clamp(0.0, TILE)).hypot(y - y.clamp(0.0, TILE));
        let way = Vector::new(self.way[0], self.way[1], 0.0);
        (gap < self.reach && rise > -PLANE_BELOW && rise < self.reach).then(|| self.kick([x, y], self.at.dot(tile.normal) + tile.shift, [way.dot(tile.along), way.dot(tile.across)], now))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Impulse {
    feeder: Option<ObjectId>,
    blow: Blow,
    slide: Vector,
    into: f32,
    volume: f32,
}

impl Impulse {
    fn new(at: Vector, slide: Vector, into: f32, volume: f32, born: f32) -> Self {
        let speed = slide.x.hypot(slide.y);
        let weight = (volume / IMPULSE_VOLUME).clamp(IMPULSE_WEIGHT[0], IMPULSE_WEIGHT[1]);
        let push = (speed.min(MOST_IMPULSE_PUSH) + IMPULSE_RADIAL * into.clamp(0.0, MOST_IMPULSE_PUSH)) * weight;
        let crater = (2.0 * volume.sqrt()).clamp(IMPULSE_CRATER[0], IMPULSE_CRATER[1]);
        let way = if speed < STILL_SLIDE { [0.0; 2] } else { [slide.x / speed, slide.y / speed] };
        let blow = Blow { at, reach: IMPULSE_REACH * crater, crater, push, way, born, wave: 0, probe: 0, kind: IMPULSE };
        Self { feeder: None, blow, slide, into, volume }
    }

    fn merged(&self, other: &Self) -> Self {
        let volume = self.volume + other.volume;
        let slide = (self.slide * self.volume + other.slide * other.volume) / volume;
        Self::new(self.blow.at, slide, (self.into * self.volume + other.into * other.volume) / volume, volume, self.blow.born)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Body {
    at: Vector,
    mark: Vector,
    fell: bool,
}

#[derive(Resource, Default)]
pub struct Kicks {
    recent: Vec<Blow>,
    pending: Vec<Blow>,
    movers: Vec<Blow>,
    picks: Vec<Blow>,
    trail: Vec<Blow>,
    falls: Vec<Blow>,
    impulses: Vec<Impulse>,
    load_slots: FxHashMap<u64, u32>,
    freed: Vec<(u32, u64, u32)>,
    frame: u32,
    wet: Vec<(Vector, f32)>,
    splashed_back: Vec<f32>,
    bodies: FxHashMap<u64, Body>,
    moved_at: f32,
    wave: u32,
    seed: u32,
}

impl Kicks {
    pub(super) fn strike(&mut self, blasts: &[Blast], now: f32) {
        self.recent.retain(|blow| (blow.born..blow.born + REFILL).contains(&now));
        self.pending.retain(|blow| (blow.born..blow.born + PROBE_WAIT).contains(&now));
        self.impulses.retain(|impulse| (impulse.blow.born..impulse.blow.born + IMPULSE_LIFE).contains(&now));
        for blow in &mut self.recent {
            blow.wave = 0;
        }
        let falls = std::mem::take(&mut self.falls);
        let hits = blasts.iter().filter(|blast| blast.radius > 0.0 && blast.push > 0.0).map(|blast| Blow::of(blast, now, 0, 0));
        let mut struck = hits.chain(falls).take(MOST_KICKS as usize).peekable();
        if struck.peek().is_none() {
            return;
        }
        self.wave = self.wave.wrapping_add(1).max(1);
        for (probe, blow) in struck.enumerate() {
            let blow = Blow { wave: self.wave, probe: probe as u32, ..blow };
            self.recent.push(blow);
            self.pending.push(blow);
        }
        let over = self.recent.len().saturating_sub(MOST_RECENT);
        self.recent.drain(..over);
    }

    pub(super) fn move_bodies(&mut self, movers: &[LiquidMover], now: f32, floor: impl Fn(Vector, f32) -> Option<f32>) {
        self.frame = self.frame.wrapping_add(1);
        let seconds = now - self.moved_at;
        if seconds == 0.0 {
            return;
        }
        self.moved_at = now;
        self.movers.clear();
        self.picks.clear();
        self.falls.clear();
        self.trail.retain(|blow| (blow.born..blow.born + REFILL).contains(&now));
        self.seat(movers);
        let last = std::mem::take(&mut self.bodies);
        let steps: Vec<_> = movers
            .iter()
            .map(|mover| {
                let (at, radius) = contact(mover, &floor)?;
                let was = last.get(&mover.key).filter(|was| seconds > 0.0 && (at - was.at).size() < MOST_MOVE);
                Some((at, radius, was.map(|&was| (was, (at - was.at) / seconds))))
            })
            .collect();
        let pelvises: FxHashSet<u64> = movers.iter().filter(|mover| mover.part == MoverPart::Pelvis).map(|mover| mover.body).collect();
        let moving: FxHashSet<u64> = movers
            .iter()
            .zip(&steps)
            .filter(|(mover, step)| (mover.part == MoverPart::Pelvis || !pelvises.contains(&mover.body)) && step.and_then(|(_, _, was)| was).is_some_and(|(_, velocity)| velocity.x.hypot(velocity.y) >= RESTING))
            .map(|(mover, _)| mover.body)
            .collect();
        for (mover, step) in movers.iter().zip(steps) {
            let key = mover.key;
            let Some((at, radius, was)) = step else { continue };
            let mut body = Body { at, mark: at, fell: false };
            let touching = touched_floor(&floor, at, radius).is_some();
            let picking = touching && mover.part != MoverPart::Head && moving.contains(&mover.body);
            if let Some(&probe) = self.load_slots.get(&key).filter(|_| picking) {
                self.picks.push(Blow { at, reach: radius, crater: radius, push: 0.0, way: [0.0; 2], born: now, wave: 0, probe, kind: PICK });
            }
            if let Some((was, velocity)) = was {
                let (speed, flat) = (velocity.size(), velocity.x.hypot(velocity.y));
                let falling = -velocity.z > FALL_SPEED;
                if touching && flat >= RESTING {
                    let pushing = Blow { at, reach: MOVER_REACH * radius, crater: radius, push: flat, way: [velocity.x / flat, velocity.y / flat], born: now, wave: 0, probe: 0, kind: MOVER };
                    self.movers.push(pushing);
                    body.mark = was.mark;
                    if (at.x - was.mark.x).hypot(at.y - was.mark.y) >= (TRAIL_SPACING * radius).max(LEAST_TRAIL) {
                        self.trail.push(Blow { push: 0.0, kind: TRAIL, ..pushing });
                        body.mark = at;
                    }
                }
                body.fell = falling && (was.fell || (touching && self.falls.len() < MOST_FALLS));
                if body.fell && !was.fell {
                    let way = [velocity.x / speed, velocity.y / speed];
                    self.falls.push(Blow { at, reach: FALL_REACH * radius, crater: radius, push: FALL_PUSH * speed, way, born: now, wave: 0, probe: 0, kind: BLAST });
                }
            }
            self.bodies.insert(key, body);
        }
        let over = self.trail.len().saturating_sub(MOST_TRAIL);
        self.trail.drain(..over);
    }

    fn seat(&mut self, movers: &[LiquidMover]) {
        self.freed.retain(|&(_, _, at)| self.frame.wrapping_sub(at) < SLOT_WAIT);
        for (key, slot) in self.load_slots.extract_if(|key, _| !movers.iter().any(|mover| mover.key == *key)) {
            self.freed.push((slot, key, self.frame));
        }
        let mut used = self.load_slots.values().chain(self.freed.iter().map(|(slot, _, _)| slot)).fold(0_u64, |used, &slot| used | (1_u64 << slot));
        for mover in movers.iter().filter(|mover| mover.part != MoverPart::Head) {
            let Entry::Vacant(vacant) = self.load_slots.entry(mover.key) else { continue };
            let slot = (!used).trailing_zeros();
            if slot >= MOST_CARRIERS {
                break;
            }
            used |= 1_u64 << slot;
            vacant.insert(slot);
        }
    }

    pub(super) fn carriers(&self) -> impl Iterator<Item = (u32, u64)> + '_ {
        self.load_slots.iter().map(|(&key, &slot)| (slot, key)).chain(self.freed.iter().map(|&(slot, key, _)| (slot, key)))
    }

    pub(super) fn impulse(&mut self, at: Vector, slide: Vector, into: f32, volume: f32, now: f32) {
        self.push_impulse(None, at, slide, into, volume, now);
    }

    pub(super) fn jet(&mut self, hit: &p2_handoff::FluidHit, slide: Vector, into: f32, rate: f32, now: f32) {
        // A continuous jet refreshes one push, so its strength does not depend on the tick length.
        self.impulses.retain(|impulse| impulse.feeder != Some(hit.feeder));
        self.push_impulse(Some(hit.feeder), hit.at, slide, into, rate * IMPULSE_VOLUME * 0.5, now);
    }

    fn push_impulse(&mut self, feeder: Option<ObjectId>, at: Vector, slide: Vector, into: f32, volume: f32, now: f32) {
        if volume <= 0.0 || (slide.x.hypot(slide.y) <= IMPULSE_SPEED && into <= IMPULSE_INTO) {
            return;
        }
        let landed = Impulse { feeder, ..Impulse::new(at, slide, into, volume, now) };
        match self.impulses.iter_mut().find(|near| near.feeder == feeder && near.blow.born == now && (near.blow.at - at).size() < IMPULSE_MERGE) {
            Some(near) => *near = near.merged(&landed),
            None => self.impulses.push(landed),
        }
        let over = self.impulses.len().saturating_sub(MOST_IMPULSES);
        self.impulses.drain(..over);
    }

    pub(super) fn splash_back(&mut self, landing: &LiquidLanding, at: Vector, now: f32, drops: &mut Drops, cap: usize) -> f32 {
        if landing.volume <= 0.0 {
            return landing.volume;
        }
        self.wet.retain(|&(_, when)| (0.0..WET_SECONDS).contains(&(now - when)));
        self.splashed_back.retain(|&when| (0.0..1.0).contains(&(now - when)));
        let wet = self.wet.iter().any(|&(spot, _)| (spot - at).size() < WET_REACH);
        self.wet.push((at, now));
        let over = self.wet.len().saturating_sub(MOST_WET);
        self.wet.drain(..over);
        let into = -landing.velocity.dot(landing.normal);
        let crowned = into > CROWN_SPEED;
        let count = (0.5 * landing.volume * into * into / SPLASHBACK_ENERGY).round().clamp(SPLASHBACK_DROPS[0], SPLASHBACK_DROPS[1]) as usize;
        let pieces = count + usize::from(crowned);
        let room = cap.saturating_sub(drops.list.len()).min(SPLASHBACK_RATE.saturating_sub(self.splashed_back.len()));
        if !wet || into <= SPLASHBACK_SPEED || pieces > room {
            return landing.volume;
        }
        self.splashed_back.extend(std::iter::repeat_n(now, pieces));
        let thrown = SPLASHBACK_SHARE * landing.volume;
        let volume = thrown / pieces as f32;
        let speed = landing.velocity.length();
        let from = landing.at + landing.normal * HOP_LIFT;
        let bounce = (landing.velocity + landing.normal * (2.0 * into)).normalize_or(landing.normal);
        let source = Entity::PLACEHOLDER.to_bits();
        if crowned {
            let torn = drops.list.len();
            drops.tear(&CROWN, from, landing.normal * (SPLASHBACK_PACE[1] * speed), landing.kind, source, cap);
            if let Some(sheet) = drops.list.get_mut(torn) {
                sheet.volume = volume;
            }
        }
        for _ in 0..count {
            let [size, pace] = [(); 2].map(|()| next_unit(&mut self.seed));
            let velocity = in_cone(bounce, SPLASHBACK_CONE, &mut self.seed) * (between(SPLASHBACK_PACE, pace) * speed);
            drops.throw(Drop { bounces: 1, ..Drop::thrown(from, velocity, between(SPLASHBACK_RADIUS, size * size), landing.kind, volume, source) }, cap);
        }
        landing.volume - thrown
    }

    pub(super) fn hand(&self, tiles: impl Iterator<Item = (Vector, [f32; 2], u32)>, planes: impl Iterator<Item = PlaneTile>, lift: f32, now: f32, frame: &mut LayerFrame) {
        frame.kicks.clear();
        let on_floors = self.recent.iter().chain(&self.movers).chain(&self.trail).chain(&self.picks).chain(self.impulses.iter().map(|impulse| &impulse.blow));
        let near: Vec<(&Blow, [i32; 4])> = on_floors.map(|blow| (blow, blow.columns())).collect();
        for (corner, span, slot) in tiles {
            let [x, y] = column(corner + Vector::new(0.5 * TILE, 0.5 * TILE, 0.0));
            let reaching = near.iter().filter(|(_, [x0, y0, x1, y1])| (*x0..=*x1).contains(&x) && (*y0..=*y1).contains(&y));
            give(frame, slot, reaching.filter_map(|(blow, _)| blow.on_tile(corner, span, lift, now)));
        }
        for tile in planes {
            give(frame, tile.slot, self.recent.iter().filter_map(|blow| blow.on_plane(&tile, now)));
        }
    }

    fn splash(&mut self, probed: &[(u32, [u32; PROBE_WORDS as usize])], origin: Vec3, drops: &mut Drops, cap: usize) {
        for &(probe, [wave, emptied, record, floor]) in probed {
            let Some(found) = self.pending.iter().position(|blow| (blow.wave, blow.probe) == (wave, probe)) else { continue };
            let blow = self.pending.swap_remove(found);
            let floor = f32::from_bits(floor);
            let rise = blow.at.z + origin.y - floor;
            let strength = 1.0 - rise.max(0.0) / blow.reach;
            let thrown = THROWN * emptied as f32 / EMPTIED_SCALE;
            let Some(kind) = splashed(f32::from_bits(record)).filter(|_| thrown > LEAST_THROWN && strength > 0.0 && rise >= -BELOW) else { continue };
            let room = cap.saturating_sub(drops.list.len()).max(1);
            let count = ((thrown / DROP_VOLUME).round().clamp(SPLASH_DROPS[0], SPLASH_DROPS[1]) as usize).min(room);
            let cap = drops.list.len() + count;
            let (volume, sheets) = (thrown / count as f32, (count as f32 * CROWN_SHARE).round() as usize);
            let ground = Vec3::new(blow.at.x + origin.x, floor + FILM + HOP_LIFT, blow.at.y + origin.z);
            let way = Vec3::new(blow.way[0], 0.0, blow.way[1]) * ALONG;
            let source = Entity::PLACEHOLDER.to_bits();
            for made in 0..count {
                let [turn, out, size, speed] = [(); 4].map(|()| next_unit(&mut self.seed));
                let outward = Vec3::new((turn * TAU).cos(), 0.0, (turn * TAU).sin());
                let axis = (Vec3::Y + outward * (SPLASH_LEAN * out)).normalize();
                let fast = between(SPLASH_SPEED, speed) * strength;
                let from = ground + outward * (blow.crater * out.sqrt());
                if made < sheets {
                    let torn = drops.list.len();
                    drops.tear(&CROWN, from, (axis + way) * fast, kind, source, cap);
                    if let Some(sheet) = drops.list.get_mut(torn) {
                        sheet.volume = volume;
                    }
                } else {
                    let velocity = (in_cone(axis, SPLASH_CONE, &mut self.seed) + way) * fast;
                    drops.throw(Drop { bounces: 1, ..Drop::thrown(from, velocity, between(SPLASH_RADIUS, size * size), kind, volume, source) }, cap);
                }
            }
        }
    }
}

fn contact(mover: &LiquidMover, floor: impl Fn(Vector, f32) -> Option<f32>) -> Option<(Vector, f32)> {
    if mover.seen || mover.part != MoverPart::Pelvis {
        return Some((mover.at, mover.radius));
    }
    floor(mover.at, STAND_IN_REACH).filter(|&z| z <= mover.at.z).map(|z| (Vector::new(mover.at.x, mover.at.y, z + STAND_IN), STAND_IN))
}

pub(super) fn touched_floor(floor: impl Fn(Vector, f32) -> Option<f32>, at: Vector, radius: f32) -> Option<f32> {
    floor(at, radius + TOUCH).filter(|&z| (-radius..radius + TOUCH).contains(&(at.z - z)))
}

fn give(frame: &mut LayerFrame, slot: u32, kicks: impl Iterator<Item = Kick>) {
    let first = frame.kicks.len();
    let Some(slot) = frame.slots.get_mut(slot as usize) else { return };
    frame.kicks.extend(kicks);
    (slot.first_kick, slot.kicks) = (first as u32, (frame.kicks.len() - first) as u32);
}

pub(super) fn splashed(record: f32) -> Option<FluidType> {
    let kind = FluidType::from_byte((record.floor() as u32 % KINDS) as u8)?;
    let bloody = record.fract() / SHARE_SCALE >= BLOODY;
    Some(match kind {
        FluidType::Puke if bloody => FluidType::BloodyPuke,
        FluidType::Urine if bloody => FluidType::BloodyUrine,
        other => other,
    })
}

/// Movers must be published in a fixed order against this system, or a frame reads two moves or none.
pub fn body_kicks(movers: Res<LiquidMovers>, facts: Res<FrameFacts>, layer: Res<LiquidLayer>, mut kicks: ResMut<Kicks>, mut times: Option<ResMut<FrameTimes>>) {
    let _span = times.as_deref_mut().map(|times| times.span("liquids: body kicks"));
    let lift = facts.origin.y;
    kicks.move_bodies(&movers.0, facts.level_time, |at, reach| layer.floor_at(at, lift, reach));
}

pub(super) fn splash_kicks(settings: Option<Res<Settings>>, facts: Res<FrameFacts>, mut layer: ResMut<LiquidLayer>, mut kicks: ResMut<Kicks>, air: Option<ResMut<AirLiquids>>, mut times: Option<ResMut<FrameTimes>>) {
    let _span = times.as_deref_mut().map(|times| times.span("liquids: splashes"));
    let probed = std::mem::take(&mut layer.probed);
    let level = modern_level(settings.as_deref(), ModernLevel::Liquids);
    if let Some(mut air) = air.filter(|_| level > 0 && facts.in_play) {
        kicks.splash(&probed, facts.origin, &mut air.drops, drop_cap(level));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::liquids::Side;
    use crate::effects::liquids::layer::{LayerSlot, MOST_SLOTS};
    use crate::gpu::shaders::shader_const;

    const LAYER: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));

    fn fields(source: &str, name: &str) -> Vec<String> {
        let body = source.split(&format!("struct {name} {{")).nth(1).and_then(|rest| rest.split('}').next()).unwrap_or_default();
        body.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("//")).map(|line| line.trim_end_matches(',').to_owned()).collect()
    }

    fn blast(at: Vector, radius: f32, push: f32) -> Blast {
        Blast { at, radius, push, way: Vector::ZERO }
    }

    fn blood_word() -> u32 {
        (f32::from((31 * 32 + 5) * KINDS as u16) + f32::from(FluidType::Blood as u8) + 0.98).to_bits()
    }

    fn body_at(x: f32, z: f32) -> [LiquidMover; 1] {
        [LiquidMover { key: 7, body: 1, at: Vector::new(x, 0.0, z), radius: 4.0, seen: true, part: MoverPart::Limb }]
    }

    #[test]
    fn the_shader_knows_the_kicks() {
        assert_eq!(shader_const(LAYER, "REFILL") as f32, REFILL);
        assert_eq!(shader_const(LAYER, "THROWN") as f32, THROWN);
        assert_eq!(shader_const(LAYER, "EMPTIED_SCALE") as f32, EMPTIED_SCALE);
        assert_eq!(["BLAST", "MOVER", "TRAIL", "IMPULSE", "PICK"].map(|name| shader_const(LAYER, name) as u32), [BLAST, MOVER, TRAIL, IMPULSE, PICK]);
        assert_eq!(shader_const(LAYER, "BLOODY") as f32, BLOODY);
        assert_eq!(shader_const(LAYER, "KICK_BELOW") as f32 * TEXEL, BELOW);
        assert_eq!((shader_const(LAYER, "PROBES_FROM") as u32, shader_const(LAYER, "MOST_PROBES") as u32), (MOST_SLOTS, MOST_KICKS));
        assert_eq!((shader_const(LAYER, "KINDS") as u32, shader_const(LAYER, "SHARE_SCALE") as f32), (KINDS, SHARE_SCALE));
        let kick = ["x: f32", "y: f32", "z: f32", "reach: f32", "crater: f32", "push: f32", "way_x: f32", "way_y: f32", "age: f32", "wave: u32", "probe: u32", "kind: u32"];
        assert_eq!(fields(LAYER, "Kick"), kick);
        assert_eq!(Kick::min_size().get(), 4 * kick.len() as u64);
        let last = ["first_kick: u32", "kicks: u32", "plane: u32", "down: f32"].map(str::to_owned);
        assert_eq!(fields(LAYER, "Slot").last_chunk::<4>().cloned(), Some(last));
        assert_eq!(LayerSlot::min_size().get(), 4 * 18);
    }

    #[test]
    fn a_shot_digs_a_crater_big_enough_to_see_and_an_explosion_a_wide_one() {
        let crater = |radius: f32| Blow::of(&blast(Vector::ZERO, radius, 450.0), 0.0, 1, 0).crater;
        assert_eq!(crater(48.0), LEAST_CRATER);
        assert_eq!(crater(10.0), 5.0, "never past half its reach");
        assert!((crater(200.0) / 200.0 - 0.26).abs() < 0.01);
        assert_eq!(crater(800.0), MOST_CRATER);
    }

    #[test]
    fn a_blast_strikes_once_and_lingers_while_held_puddles_refill() {
        let mut kicks = Kicks::default();
        let many: Vec<Blast> = (0..10).map(|k| blast(Vector::new(k as f32, 0.0, 0.0), 48.0, 450.0)).collect();
        kicks.strike(&many, 1.0);
        assert_eq!(kicks.recent.len(), MOST_KICKS as usize);
        assert!(kicks.recent.iter().enumerate().all(|(probe, blow)| blow.wave == 1 && blow.probe == probe as u32));
        kicks.strike(&[blast(Vector::ZERO, 0.0, 450.0)], 1.1);
        assert!(kicks.recent.len() == MOST_KICKS as usize && kicks.recent.iter().all(|blow| blow.wave == 0), "struck once; a blast with no reach is none");
        assert_eq!(kicks.pending.len(), MOST_KICKS as usize);
        kicks.strike(&[], 1.0 + PROBE_WAIT + 0.01);
        assert!(kicks.pending.is_empty() && !kicks.recent.is_empty());
        kicks.strike(&[], 1.0 + REFILL + 0.01);
        assert!(kicks.recent.is_empty());
        kicks.wave = u32::MAX;
        kicks.strike(&many[..1], 0.0);
        assert_eq!(kicks.recent[0].wave, 1, "a wave is never 0");
    }

    #[test]
    fn a_kick_is_handed_in_their_own_texels_to_the_tiles_whose_floor_it_reaches() {
        let mut kicks = Kicks::default();
        kicks.strike(&[blast(Vector::new(300.0, 10.0, 5.0), 48.0, 450.0)], 2.0);
        let mut frame = LayerFrame { slots: vec![LayerSlot::default(); 5], ..LayerFrame::default() };
        let ground = [0.0, 0.0];
        let tiles: [(Vector, [f32; 2], u32); 5] = [
            (Vector::new(256.0, 0.0, 0.0), ground, 0),
            (Vector::new(0.0, 0.0, 0.0), ground, 1),
            (Vector::new(512.0, 0.0, 0.0), ground, 2),
            (Vector::new(256.0, 0.0, 0.0), [100.0, 120.0], 3),
            (Vector::new(256.0, 0.0, 0.0), [-200.0, -150.0], 4),
        ];
        kicks.hand(tiles.into_iter(), std::iter::empty(), 1.0, 2.5, &mut frame);
        let handed: Vec<u32> = frame.slots.iter().map(|slot| slot.kicks).collect();
        assert_eq!(handed, [1, 1, 0, 0, 0], "beside it too; not beyond its reach, above it or far below");
        assert_eq!((frame.slots[0].first_kick, frame.slots[1].first_kick, frame.kicks.len()), (0, 1, 2));
        let kick = frame.kicks[0];
        assert_eq!((kick.x, kick.y, kick.z, kick.reach, kick.crater, kick.age, kick.wave, kick.kind), (22.0, 5.0, 6.0, 24.0, LEAST_CRATER / TEXEL, 0.5, 1, BLAST));
        assert_eq!(frame.kicks[1].x, 150.0);
    }

    #[test]
    fn a_blast_beside_a_wall_reaches_its_tile_in_the_walls_texels_and_a_landing_does_not() {
        let mut kicks = Kicks::default();
        kicks.strike(&[blast(Vector::new(90.0, 20.0, 30.0), 48.0, 450.0)], 2.0);
        kicks.impulse(Vector::new(90.0, 20.0, 0.0), Vector::new(100.0, 0.0, 0.0), 0.0, IMPULSE_VOLUME, 2.0);
        let wall = |corner: Vector, normal: Vector, slot: u32| PlaneTile { corner, along: Vector::new(0.0, 1.0, 0.0), across: Vector::new(0.0, 0.0, 1.0), normal, shift: 50.0, slot };
        let east = Vector::new(1.0, 0.0, 0.0);
        let planes = [wall(Vector::new(100.0, 0.0, 0.0), east * -1.0, 1), wall(Vector::new(200.0, 0.0, 0.0), east, 2), wall(Vector::new(100.0, 300.0, 0.0), east * -1.0, 3)];
        let mut frame = LayerFrame { slots: vec![LayerSlot::default(); 4], ..LayerFrame::default() };
        kicks.hand([(Vector::ZERO, [0.0, 0.0], 0)].into_iter(), planes.into_iter(), 0.0, 2.5, &mut frame);
        let handed: Vec<u32> = frame.slots.iter().map(|slot| slot.kicks).collect();
        assert_eq!(handed, [2, 1, 0, 0], "the floor takes the blast and the landing, the wall only the blast; none behind a wall or far along it");
        let kick = frame.kicks[frame.slots[1].first_kick as usize];
        assert_eq!((kick.x, kick.y, kick.z, kick.reach, kick.crater, kick.kind), (10.0, 15.0, -40.0, 24.0, LEAST_CRATER / TEXEL, BLAST));
    }

    #[test]
    fn a_sliding_landing_pushes_along_its_slide_for_a_moment() {
        let mut kicks = Kicks::default();
        let mut frame = LayerFrame { slots: vec![LayerSlot::default(); 1], ..LayerFrame::default() };
        let floor = || [(Vector::ZERO, [0.0, 0.0], 0)].into_iter();
        let at = Vector::new(10.0, 20.0, 0.0);
        kicks.impulse(at, Vector::new(0.0, 40.0, 0.0), 100.0, IMPULSE_VOLUME, 1.0);
        assert!(kicks.impulses.is_empty(), "too slow along the floor and into it");
        kicks.impulse(at, Vector::new(0.0, 200.0, 0.0), 100.0, IMPULSE_VOLUME, 1.0);
        kicks.strike(&[], 1.0);
        kicks.hand(floor(), std::iter::empty(), 0.0, 1.0, &mut frame);
        let [kick] = frame.kicks[..] else { panic!("{:?}", frame.kicks) };
        assert_eq!((kick.kind, kick.x, kick.y, kick.way_x, kick.way_y, kick.crater, kick.reach), (IMPULSE, 5.0, 10.0, 0.0, 1.0, 2.0, 6.0));
        assert!((kick.push - (200.0 + IMPULSE_RADIAL * 100.0)).abs() < 1e-3, "{}", kick.push);
        let later = 1.0 + IMPULSE_LIFE + 0.01;
        kicks.strike(&[], later);
        kicks.hand(floor(), std::iter::empty(), 0.0, later, &mut frame);
        assert!(frame.kicks.is_empty());
    }

    #[test]
    fn landings_close_together_in_one_frame_push_as_one() {
        let mut kicks = Kicks::default();
        let at = Vector::new(10.0, 20.0, 0.0);
        kicks.impulse(at, Vector::new(100.0, 0.0, 0.0), 0.0, 2.0, 1.0);
        kicks.impulse(at + Vector::new(3.0, 0.0, 0.0), Vector::ZERO, 300.0, 2.0, 1.0);
        let [merged] = kicks.impulses[..] else { panic!("{:?}", kicks.impulses) };
        assert_eq!(merged.blow, Impulse::new(at, Vector::new(50.0, 0.0, 0.0), 150.0, 4.0, 1.0).blow);
        kicks.impulse(at, Vector::ZERO, 300.0, 2.0, 1.1);
        assert_eq!(kicks.impulses.len(), 2, "a later frame's landing pushes on its own");
        assert_eq!(kicks.impulses[1].blow.way, [0.0; 2], "one striking straight down pushes only outward");
        for k in 0..30 {
            kicks.impulse(Vector::new(100.0 * k as f32, 0.0, 0.0), Vector::new(100.0, 0.0, 0.0), 0.0, 1.0, 1.2);
        }
        assert_eq!(kicks.impulses.len(), MOST_IMPULSES);
        assert_eq!((kicks.impulses[0].blow.at.x, kicks.impulses[MOST_IMPULSES - 1].blow.at.x), (600.0, 2900.0), "the oldest are dropped");
    }

    #[test]
    fn a_fast_landing_on_wet_ground_splashes_back_part_of_itself_and_keeps_its_volume() {
        let mut kicks = Kicks::default();
        let landing = |speed: f32| LiquidLanding { at: Vec3::new(5.0, 3.0, 6.0), normal: Vec3::Y, kind: FluidType::Blood, volume: 4.0, velocity: Vec3::new(100.0, -speed, 0.0) };
        let at = Vector::new(5.0, 6.0, 3.0);
        let mut splash = |speed: f32, now: f32| {
            let mut drops = Drops::default();
            let fed = kicks.splash_back(&landing(speed), at, now, &mut drops, usize::MAX);
            let thrown: f32 = drops.list.iter().map(|drop| drop.volume).sum();
            assert!((fed + thrown - 4.0).abs() < 1e-4, "{fed} fed, {thrown} thrown");
            drops.list
        };
        assert!(splash(300.0, 1.0).is_empty(), "dry ground");
        assert!(splash(100.0, 1.0).is_empty(), "too slow");
        let thrown = splash(300.0, 1.1);
        assert_eq!(thrown.len(), 9);
        let speed = landing(300.0).velocity.length();
        for drop in &thrown {
            assert!(drop.bounces == 1 && drop.sheet.is_none() && drop.kind == FluidType::Blood && drop.velocity.y > 0.0, "{drop:?}");
            assert!((SPLASHBACK_PACE[0] * speed - 1e-3..=SPLASHBACK_PACE[1] * speed + 1e-3).contains(&drop.velocity.length()), "{drop:?}");
            assert!((drop.volume - SPLASHBACK_SHARE * 4.0 / 9.0).abs() < 1e-5 && (SPLASHBACK_RADIUS[0]..=SPLASHBACK_RADIUS[1]).contains(&drop.radius));
        }
        let crowned: Vec<usize> = (0..10).map(|k| splash(500.0, 1.2 + 0.01 * k as f32).len()).collect();
        assert_eq!(crowned, [13, 13, 13, 0, 0, 0, 0, 0, 0, 0], "at most SPLASHBACK_RATE pieces a second, never part of a splash");
        let later = splash(500.0, 2.5);
        assert_eq!((later.len(), later.iter().filter(|drop| drop.sheet.is_some()).count()), (13, 1));
    }

    fn kicked(reach: f32, crater: f32, rise: f32) -> (f32, f32) {
        let side = reach.ceil() as i32 + 1;
        let (mut emptied, mut rim) = (0.0, 0.0);
        for (x, y) in (-side..side).flat_map(|y| (-side..side).map(move |x| (x, y))) {
            let away = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, 0.0);
            let (d, far) = (away.length(), away.with_z(rise).length());
            if far >= reach {
                continue;
            }
            let hole = crater * (1.0 - far / reach);
            if d <= hole {
                emptied += 1.0;
            } else {
                rim += (1.0 - THROWN) * hole * crater / (reach * far);
            }
        }
        (emptied, rim)
    }

    #[test]
    fn the_rim_and_the_thrown_drops_keep_the_craters_volume() {
        for (radius, rise) in [(400.0, 0.0), (400.0, 80.0), (200.0, 40.0)] {
            let mut kicks = Kicks::default();
            kicks.strike(&[blast(Vector::new(0.0, 0.0, rise), radius, 450.0)], 0.0);
            let blow = kicks.recent[0];
            let (emptied, rim) = kicked(blow.reach / TEXEL, blow.crater / TEXEL, rise / TEXEL);
            let area = TEXEL * TEXEL;
            let mut drops = Drops::default();
            kicks.splash(&[(0, [1, (emptied * area * EMPTIED_SCALE) as u32, blood_word(), 0.0_f32.to_bits()])], Vec3::ZERO, &mut drops, usize::MAX);
            let thrown: f32 = drops.list.iter().map(|drop| drop.volume).sum();
            assert!(((rim * area + thrown) / (emptied * area) - 1.0).abs() < 0.01, "{radius} {rise}: {emptied} texels emptied, {rim} in the rim, {thrown} thrown");
            assert_eq!(drops.list.len(), SPLASH_DROPS[1] as usize);
        }
    }

    #[test]
    fn a_deep_pool_throws_round_drops_and_crown_sheets_and_a_thin_one_nothing() {
        let mut kicks = Kicks::default();
        let struck = [Vector::new(10.0, 20.0, 2.0), Vector::new(90.0, 20.0, 2.0), Vector::new(170.0, 20.0, -2.0 * BELOW)];
        kicks.strike(&struck.map(|at| blast(at, 48.0, 1500.0)), 0.0);
        let probe = |emptied: f32| [1, (emptied * EMPTIED_SCALE) as u32, blood_word(), 0.0_f32.to_bits()];
        let mut drops = Drops::default();
        let probed = [(0, probe(20.0)), (1, probe(1.0)), (0, probe(20.0)), (2, probe(20.0))];
        kicks.splash(&probed, Vec3::ZERO, &mut drops, usize::MAX);
        assert_eq!(drops.list.len(), SPLASH_DROPS[0] as usize, "a shot's crater throws the fewest, a probe answers once and the room beneath splashes nothing");
        let thrown = THROWN * 20.0;
        let sheets = drops.list.iter().filter(|drop| drop.sheet.is_some()).count();
        assert_eq!((sheets, drops.list.iter().filter(|drop| drop.bounces == 1).count()), (1, 3));
        for drop in &drops.list {
            assert!(drop.kind == FluidType::Blood && (drop.volume * drops.list.len() as f32 - thrown).abs() < 1e-3, "{drop:?}");
            assert!(drop.velocity.y > 0.0 && (drop.at.y - (FILM + HOP_LIFT)).abs() < 1e-4 && drop.at.distance(Vec3::new(10.0, drop.at.y, 20.0)) <= LEAST_CRATER + 1e-4);
        }
        assert!(kicks.pending.is_empty(), "the thin pool's probe was answered too");
    }

    #[test]
    fn a_splash_is_the_liquid_the_pool_holds() {
        let word = |kind: FluidType, share: f32| f32::from(kind as u8) + share * SHARE_SCALE;
        assert_eq!(splashed(word(FluidType::Puke, 0.5)), Some(FluidType::BloodyPuke));
        assert_eq!(splashed(word(FluidType::Puke, 0.05)), Some(FluidType::Puke));
        assert_eq!(splashed(word(FluidType::Urine, 0.2)), Some(FluidType::BloodyUrine));
        assert_eq!(splashed(word(FluidType::Gas, 0.0) + 16.0 * 40.0), Some(FluidType::Gas), "a burning pool splashes its fuel");
        assert_eq!(splashed(0.0), None);
    }

    #[test]
    fn a_still_part_lying_on_the_floor_pushes_and_picks_nothing() {
        let mut kicks = Kicks::default();
        let lying = [LiquidMover { part: MoverPart::Torso, ..body_at(10.0, 4.0)[0] }];
        for step in 1..=10 {
            kicks.move_bodies(&lying, step as f32 / 60.0, |_, _| Some(0.0));
            assert!(kicks.movers.is_empty() && kicks.picks.is_empty(), "{:?}", kicks.picks);
        }
    }

    #[test]
    fn a_moving_bodys_planted_foot_picks_up_on_the_floor_only_and_a_standing_bodys_does_not() {
        let mut kicks = Kicks::default();
        let mut frame = LayerFrame { slots: vec![LayerSlot::default(); 2], ..LayerFrame::default() };
        let wall = PlaneTile { corner: Vector::new(14.0, -100.0, -100.0), along: Vector::new(0.0, 1.0, 0.0), across: Vector::new(0.0, 0.0, 1.0), normal: Vector::new(-1.0, 0.0, 0.0), shift: 0.0, slot: 1 };
        let foot = LiquidMover { part: MoverPart::Foot(Side::Left), ..body_at(10.0, 4.0)[0] };
        let standing = [LiquidMover { key: 9, body: 2, ..foot }, LiquidMover { key: 10, body: 2, part: MoverPart::Pelvis, ..body_at(10.0, 40.0)[0] }];
        for step in 1..=10 {
            let now = step as f32 / 60.0;
            let pelvis = LiquidMover { key: 8, part: MoverPart::Pelvis, ..body_at(100.0 * now, 40.0)[0] };
            kicks.move_bodies(&[foot, pelvis, standing[0], standing[1]], now, |_, _| Some(0.0));
            kicks.strike(&[], now);
            kicks.hand([(Vector::ZERO, [0.0, 0.0], 0)].into_iter(), [wall].into_iter(), 0.5, now, &mut frame);
            let handed: Vec<u32> = frame.slots.iter().map(|slot| slot.kicks).collect();
            assert_eq!(handed, [u32::from(step > 1), 0], "its body moves from the second tick");
        }
        let kick = frame.kicks[0];
        assert_eq!((kick.x, kick.y, kick.z, kick.reach, kick.crater, kick.push, kick.way_x, kick.way_y), (5.0, 0.0, 4.5, 2.0, 2.0, 0.0, 0.0, 0.0));
        assert_eq!((kick.age, kick.wave, kick.probe, kick.kind), (0.0, 0, 0, PICK));
    }

    #[test]
    fn a_head_pushes_but_never_picks() {
        let mut kicks = Kicks::default();
        for step in 0..=10 {
            let now = 1.0 + step as f32 / 60.0;
            kicks.move_bodies(&[LiquidMover { part: MoverPart::Head, ..body_at(100.0 * (now - 1.0), 4.0)[0] }], now, |_, _| Some(0.0));
            assert!(kicks.picks.is_empty(), "{:?}", kicks.picks);
        }
        assert_eq!(kicks.movers.len(), 1);
    }

    #[test]
    fn a_part_keeps_its_load_slot_and_a_freed_slot_keeps_its_key_while_it_waits_four_frames() {
        let mut kicks = Kicks::default();
        let mut held = |frame: u16, keys: &[u64]| {
            let movers: Vec<LiquidMover> = keys.iter().map(|&key| LiquidMover { key, ..body_at(0.0, 40.0)[0] }).collect();
            kicks.move_bodies(&movers, f32::from(frame) / 60.0, |_, _| None);
            let mut held: Vec<(u32, u64)> = kicks.carriers().collect();
            held.sort_unstable();
            held
        };
        for frame in 1..=3 {
            assert_eq!(held(frame, &[1, 2]), [(0, 1), (1, 2)]);
        }
        assert_eq!(held(4, &[2]), [(0, 1), (1, 2)]);
        for frame in 5..=6 {
            assert_eq!(held(frame, &[2, 3]), [(0, 1), (1, 2), (2, 3)]);
        }
        assert_eq!(held(7, &[2, 3, 4]), [(0, 1), (1, 2), (2, 3), (3, 4)]);
        assert_eq!(held(8, &[2, 3, 4, 5]), [(0, 5), (1, 2), (2, 3), (3, 4)]);
    }

    #[test]
    fn a_hidden_bodys_pelvis_stands_in_for_its_feet_on_the_floor_below_it() {
        let mut kicks = Kicks::default();
        let floor = |at: Vector, reach: f32| (at.z <= reach).then_some(0.0);
        let hidden = |x: f32| LiquidMover { key: 8, radius: 9.0, seen: false, part: MoverPart::Pelvis, ..body_at(x, 40.0)[0] };
        for step in 0..=10 {
            let now = 1.0 + step as f32 / 60.0;
            let pelvis = hidden(100.0 * (now - 1.0));
            kicks.move_bodies(&[pelvis, LiquidMover { key: 9, seen: true, ..pelvis }], now, floor);
        }
        let [pushing] = kicks.movers[..] else { panic!("{:?}", kicks.movers) };
        assert_eq!((pushing.at.z, pushing.crater, pushing.kind), (STAND_IN, STAND_IN, MOVER));
        let [pick] = kicks.picks[..] else { panic!("{:?}", kicks.picks) };
        assert_eq!((pick.at.z, pick.crater, pick.probe, pick.kind), (STAND_IN, STAND_IN, 0, PICK));
    }

    #[test]
    fn a_wading_body_pushes_the_liquid_and_marks_its_groove_at_its_spacing() {
        let mut kicks = Kicks::default();
        let speed = 100.0;
        for step in 0..=60 {
            let now = 1.0 + step as f32 / 60.0;
            kicks.move_bodies(&body_at(speed * (now - 1.0), 4.0), now, |_, _| Some(0.0));
        }
        let [pushing] = kicks.movers[..] else { panic!("{:?}", kicks.movers) };
        assert_eq!((pushing.kind, pushing.reach, pushing.crater, pushing.way), (MOVER, 10.0, 4.0, [1.0, 0.0]));
        assert!((pushing.push - speed).abs() < 0.1, "{}", pushing.push);
        let marks: Vec<f32> = kicks.trail.iter().map(|blow| blow.at.x).collect();
        assert_eq!(marks.len(), 12, "{marks:?}");
        assert!(kicks.trail.iter().all(|blow| blow.kind == TRAIL && blow.push == 0.0));
        assert!(marks.windows(2).all(|pair| (LEAST_TRAIL..LEAST_TRAIL + 1.0).contains(&(pair[1] - pair[0]))), "{marks:?}");
        let mut frame = LayerFrame { slots: vec![LayerSlot::default(); 1], ..LayerFrame::default() };
        kicks.hand([(Vector::ZERO, [0.0, 0.0], 0)].into_iter(), std::iter::empty(), 0.0, 2.0, &mut frame);
        let kinds = frame.kicks.iter().fold([0; 5], |mut kinds, kick| {
            kinds[kick.kind as usize] += 1;
            kinds
        });
        assert_eq!(kinds, [0, 1, 12, 0, 1]);
    }

    #[test]
    fn sustained_jets_do_not_stack_or_consume_nearby_drop_impulses() {
        let mut kicks = Kicks::default();
        let mut hit = p2_handoff::FluidHit { feeder: ObjectId::from_index(1), kind: FluidType::Urine, at: Vector::ZERO, normal: Vector::new(0.0, 0.0, 1.0), seconds: 0.01, quantity: 1.0 };
        for i in 0..165 {
            hit.at.x = i as f32;
            kicks.jet(&hit, Vector::ZERO, 300.0, 1.0, i as f32);
        }
        kicks.impulse(hit.at, Vector::ZERO, 300.0, 1.0, 164.0);
        hit.feeder = ObjectId::from_index(2);
        kicks.jet(&hit, Vector::ZERO, 300.0, 1.0, 164.0);
        assert_eq!(kicks.impulses.len(), 3);
        assert_eq!(kicks.impulses[0].blow.at, hit.at);
        assert_eq!(kicks.impulses[0].blow.push, kicks.impulses[2].blow.push);
    }

    #[test]
    fn a_body_falling_fast_onto_the_floor_splashes_once() {
        let mut kicks = Kicks::default();
        let mut struck = Vec::new();
        for step in 0..30 {
            let now = 1.0 + step as f32 / 60.0;
            let z = (40.0 - 300.0 * (now - 1.0)).max(4.0);
            kicks.move_bodies(&body_at(0.0, z), now, |_, _| Some(0.0));
            let falls = kicks.falls.len();
            kicks.strike(&[], now);
            if falls > 0 {
                struck.extend(kicks.recent.iter().copied());
            }
        }
        let [blow] = struck[..] else { panic!("{struck:?}") };
        assert_eq!((blow.kind, blow.crater, blow.reach, blow.probe, blow.wave), (BLAST, 4.0, 12.0, 0, 1));
        assert!((blow.push - FALL_PUSH * 300.0).abs() < 1.0, "{}", blow.push);
    }
}
