use std::f32::consts::{PI, TAU};

use bevy::math::Vec3;
use p2_handoff::FluidType;
use rustc_hash::FxHashMap;

use super::air_draw::{DROP_WORDS, Shape, bead_of, drop_record};
use super::drips::{HOP, HOP_LIFT, gradient1};
use super::drops::{Drop, Drops, Feed, GRAVITY, Link, Splashdown, due};
use crate::effects::particle_throw::between;

const PARCELS_LEAST: f32 = 60.0;
const PARCELS_PER_LEVEL: f32 = 12.0;
const PARCELS_MOST: f32 = 180.0;
const STREAM_RADIUS: f32 = 0.5;
const STREAM_THINNEST: f32 = 0.2;
const STREAM_THICKEST: f32 = 0.8;
const STREAM_POUR: f32 = 40.0;
const BREAKS: [f32; 2] = [0.22, 0.35];
const BEAD: [f32; 2] = [0.4, 1.8];
const NECKING: f32 = 0.35;
const NECKING_SHARE: f32 = 0.4;
const NECK_WAVE: f32 = 9.0;
const LINK_GAP: f32 = 0.05;
const WANDER: f32 = 0.35;
const WANDER_RATE: f32 = 2.5;
const WANDER_SEEDS: [u32; 3] = [0x68e3_1da4, 0xb529_7a4d, 0x1b56_c4e9];
const HOPS: f32 = 14.0;
const BLOOMS: f32 = 4.0;
const HOP_RADIUS: [f32; 2] = [0.25, 0.5];
const HOP_LIFE: [f32; 2] = [0.3, 0.45];
const HOP_UP: f32 = 75.0;
const HOP_KEEP: f32 = 0.15;
const HOP_SCATTER: f32 = 35.0;
const SPLASH_ROOM: f32 = 0.75;
const SPURT_ROOM: f32 = 0.7;

#[derive(Default)]
pub(super) struct Spurt {
    owed: f32,
    serial: u32,
    travelled: f32,
    hops_owed: f32,
    blooms_owed: f32,
    pub(super) nozzle: Option<Vec3>,
}

pub(super) struct Nozzle {
    pub(crate) source: u64,
    pub(crate) kind: FluidType,
    pub(crate) from: Vec3,
    pub(crate) velocity: [Vec3; 2],
    pub(crate) gravity: f32,
    pub(crate) clock: f32,
}

pub(super) fn parcel_rate(level: u8) -> f32 {
    (PARCELS_LEAST + PARCELS_PER_LEVEL * f32::from(level)).min(PARCELS_MOST)
}

pub(super) fn spurt(state: &mut Spurt, drops: &mut Drops, nozzle: &Nozzle, rate: f32, seconds: f32, cap: usize) {
    state.nozzle = Some(nozzle.from);
    let room = (SPURT_ROOM * cap as f32) as usize;
    let count = due(&mut state.owed, rate, seconds).min(room.saturating_sub(drops.list.len()));
    if count == 0 {
        return;
    }
    let share = seconds / count as f32;
    let [low, high] = nozzle.velocity;
    let (middle, half) = ((low + high) * 0.5, (high - low) * 0.5);
    for made in 0..count {
        let lead = seconds * (count - made) as f32 / count as f32;
        let born = (nozzle.clock - lead) * WANDER_RATE;
        let wander = WANDER_SEEDS.map(|seed| gradient1(born, nozzle.source as u32 ^ seed));
        let velocity = middle + half * Vec3::from_array(wander) * WANDER;
        let speed = velocity.length();
        let body = PI * STREAM_RADIUS * STREAM_RADIUS * speed * share;
        let wave = NECK_WAVE * STREAM_RADIUS;
        state.travelled = (state.travelled + speed * share).rem_euclid(wave);
        state.serial = state.serial.wrapping_add(1);
        let link = Link { serial: state.serial, share, body, breaks: between(BREAKS, drops.unit()), phase: TAU * state.travelled / wave };
        let crest = 0.5 + 0.5 * link.phase.sin();
        let radius = STREAM_RADIUS * between(BEAD, crest * crest * crest);
        let drop = Drop::thrown(nozzle.from, velocity, radius, nozzle.kind, STREAM_POUR * share, nozzle.source);
        drops.throw(Drop { age: lead - seconds, gravity: nozzle.gravity, link: Some(link), ..drop }, cap);
    }
}

pub(super) fn splash(state: &mut Spurt, drops: &mut Drops, down: &Splashdown, cap: usize) -> f32 {
    let hops = due(&mut state.hops_owed, HOPS, down.share);
    let blooms = due(&mut state.blooms_owed, BLOOMS, down.share);
    if drops.list.len() as f32 >= SPLASH_ROOM * cap as f32 {
        return down.volume;
    }
    let bounce = down.velocity - 2.0 * down.velocity.dot(down.normal) * down.normal;
    let out = down.normal * HOP_UP + bounce * HOP_KEEP;
    let feed = Feed {
        source: down.source,
        kind: down.kind,
        from: down.at + down.normal * HOP_LIFT,
        velocity: [out - HOP_SCATTER, out + HOP_SCATTER],
        radius: HOP_RADIUS,
        life: HOP_LIFE,
        gravity: GRAVITY,
        pours: false,
    };
    let first = drops.list.len();
    drops.throw_from(&feed, 1.0, hops, 0.0, cap);
    for _ in 0..blooms {
        drops.tear(&HOP, down.at + down.normal * HOP_LIFT, down.normal, down.kind, down.source, cap);
    }
    let thrown = &mut drops.list[first..];
    let share = down.volume / thrown.len().max(1) as f32;
    thrown.iter_mut().for_each(|piece| piece.volume = share);
    if thrown.is_empty() { down.volume } else { 0.0 }
}

fn parcels_joined(older: &Drop, newer: &Drop) -> bool {
    let (Some(old), Some(new)) = (older.link, newer.link) else { return false };
    new.serial == old.serial.wrapping_add(1) && older.age < old.breaks && newer.age < new.breaks && older.age - newer.age <= LINK_GAP
}

fn tube_radius(drop: &Drop, link: Link, spacing: f32) -> f32 {
    let even = (link.body / (PI * spacing.max(1e-3))).sqrt().clamp(STREAM_THINNEST, STREAM_THICKEST);
    let late = ((drop.age / link.breaks.max(1e-3) - (1.0 - NECKING_SHARE)) / NECKING_SHARE).clamp(0.0, 1.0);
    (even * (1.0 + NECKING * late * late * (3.0 - 2.0 * late) * link.phase.sin())).min(STREAM_THICKEST)
}

pub(super) fn chain_records(list: &[Drop], light: impl Fn(u64) -> Vec3, nozzle: impl Fn(u64) -> Option<Vec3>, records: &mut Vec<[u32; DROP_WORDS]>) {
    let mut chains: FxHashMap<u64, Vec<&Drop>> = FxHashMap::default();
    for drop in list.iter().filter(|drop| drop.link.is_some()) {
        chains.entry(drop.source).or_default().push(drop);
    }
    for (source, chain) in chains {
        let shown = light(source);
        let last = chain.len() - 1;
        let to_nozzle = nozzle(source).filter(|_| chain[last].link.is_some_and(|link| chain[last].age < link.breaks && chain[last].age <= LINK_GAP));
        let next = |index: usize| (index < last && parcels_joined(chain[index], chain[index + 1])).then(|| chain[index + 1].at).or(to_nozzle.filter(|_| index == last));
        let radii: Vec<Option<f32>> = (0..chain.len())
            .map(|index| {
                let behind = (index > 0 && parcels_joined(chain[index - 1], chain[index])).then(|| chain[index - 1].at);
                let (sum, sides) = [behind, next(index)].into_iter().flatten().fold((0.0, 0u8), |(sum, sides), at| (sum + at.distance(chain[index].at), sides + 1));
                let link = chain[index].link?;
                (sides > 0).then(|| tube_radius(chain[index], link, sum / f32::from(sides)))
            })
            .collect();
        for (index, drop) in chain.iter().enumerate() {
            let Some(radius) = radii[index] else {
                records.push(bead_of(drop, shown));
                continue;
            };
            let Some(ahead) = next(index) else { continue };
            let ahead_radius = if index == last { STREAM_RADIUS } else { radii[index + 1].unwrap_or(radius) };
            let seed = drop.link.map_or(0.0, |link| (link.serial as f32 * 0.618_034).fract());
            records.push(drop_record(drop.at, ahead - drop.at, shown, Shape::Segment.look(radius, drop.kind, ahead_radius), seed, drop.age, drop.life));
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/effects/liquids/spurt.rs"]
mod tests;
