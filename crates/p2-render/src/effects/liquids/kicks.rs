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
#[path = "../../../../p2-tests/unit/p2-render/effects/liquids/kicks.rs"]
mod tests;
