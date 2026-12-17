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
mod tests {
    use super::*;
    use crate::effects::liquids::LiquidLanding;

    const STEP: f32 = 1.0 / 60.0;

    fn floor(from: Vec3, to: Vec3) -> Option<(Vec3, Vec3)> {
        (from.y > 0.0 && to.y <= 0.0).then(|| (from.lerp(to, from.y / (from.y - to.y)), Vec3::Y))
    }

    fn neck() -> Nozzle {
        Nozzle { source: 9, kind: FluidType::Blood, from: Vec3::new(0.0, 6.0, 0.0), velocity: [Vec3::new(330.0, 330.0, -10.0), Vec3::new(350.0, 350.0, 10.0)], gravity: 2000.0, clock: 0.0 }
    }

    fn pour(drops: &mut Drops, state: &mut Spurt, frames: usize, cap: usize) -> Vec<LiquidLanding> {
        let mut landed = Vec::new();
        for frame in 0..frames {
            spurt(state, drops, &Nozzle { clock: frame as f32 * STEP, ..neck() }, parcel_rate(10), STEP, cap);
            drops.step(STEP, floor, &[], &mut landed);
        }
        landed
    }

    fn shapes(records: &[[u32; DROP_WORDS]], shape: Shape) -> usize {
        records.iter().filter(|record| f32::from_bits(record[14]) == f32::from(shape as u8)).count()
    }

    #[test]
    fn the_stream_follows_the_retail_arc_and_pours_its_rate_where_it_lands() {
        let (mut drops, mut state) = (Drops::default(), Spurt::default());
        let landed = pour(&mut drops, &mut state, 120, usize::MAX);
        let poured: f32 = landed.iter().map(|landing| landing.volume).sum();
        assert!(poured > 0.7 * STREAM_POUR && poured < 2.0 * STREAM_POUR, "{poured}");
        let flight = (340.0 + (340.0_f32 * 340.0 + 2.0 * 2000.0 * 6.0).sqrt()) / 2000.0;
        let reach = 340.0 * flight;
        assert!(landed.iter().all(|landing| (landing.at.x - reach).abs() < 0.12 * reach && landing.at.y.abs() < 1e-3), "{reach}");
        assert_eq!(drops.splashdowns.len(), landed.len(), "every parcel that lands splashes");
    }

    #[test]
    fn the_newest_parcels_are_one_tube_from_the_nozzle_and_old_ones_fall_as_drops() {
        let (mut drops, mut state) = (Drops::default(), Spurt::default());
        pour(&mut drops, &mut state, 20, usize::MAX);
        let mut records = Vec::new();
        chain_records(&drops.list, |_| Vec3::ONE, |_| state.nozzle, &mut records);
        assert!(shapes(&records, Shape::Segment) > 10, "{}", records.len());
        let from_nozzle = records.iter().find(|record| {
            let way = Vec3::new(f32::from_bits(record[4]), f32::from_bits(record[5]), f32::from_bits(record[6]));
            (Vec3::new(f32::from_bits(record[0]), f32::from_bits(record[1]), f32::from_bits(record[2])) + way).distance(neck().from) < 1e-4
        });
        assert!(from_nozzle.is_some_and(|record| f32::from_bits(record[15]) == STREAM_RADIUS), "the stream starts at the nozzle");
        for record in &records {
            let [near, far] = [f32::from_bits(record[12]), f32::from_bits(record[15])];
            assert!(f32::from_bits(record[14]) != f32::from(Shape::Segment as u8) || [near, far].iter().all(|r| (STREAM_THINNEST * (1.0 - NECKING)..=STREAM_THICKEST).contains(r)), "{near} {far}");
        }
        for drop in &mut drops.list {
            drop.age = BREAKS[1];
        }
        records.clear();
        chain_records(&drops.list, |_| Vec3::ONE, |_| None, &mut records);
        assert_eq!((shapes(&records, Shape::Segment), shapes(&records, Shape::Fall)), (0, drops.list.len()), "a broken stream is drops");
        let [least, most] = [0.0, 1.0].map(|crest| STREAM_RADIUS * between(BEAD, crest));
        assert!(records.iter().all(|record| (least..=most).contains(&f32::from_bits(record[12]))), "it beads by the necking wave");
    }

    #[test]
    fn at_the_cap_the_stream_thins_instead_of_losing_a_parcel_mid_chain() {
        let (mut drops, mut state) = (Drops::default(), Spurt::default());
        pour(&mut drops, &mut state, 6, 12);
        assert!(drops.list.len() <= 12);
        let serials: Vec<u32> = drops.list.iter().filter_map(|drop| drop.link.map(|link| link.serial)).collect();
        assert!(serials.windows(2).all(|pair| pair[1] == pair[0] + 1), "{serials:?}");
        spurt(&mut state, &mut drops, &neck(), parcel_rate(1), 0.0, usize::MAX);
        assert_eq!(state.nozzle, Some(neck().from), "paused, it pours nothing but stays joined to the nozzle");
    }

    #[test]
    fn a_spacing_bunched_by_the_pulse_bulges_the_tube_and_a_spread_one_thins_it() {
        let link = Link { serial: 1, share: 1.0 / 150.0, body: PI * STREAM_RADIUS * STREAM_RADIUS * 340.0 / 150.0, breaks: 0.2, phase: 0.0 };
        let drop = Drop { link: Some(link), ..Drop::thrown(Vec3::ZERO, Vec3::X, 1.0, FluidType::Blood, 0.0, 1) };
        let even = tube_radius(&drop, link, 340.0 / 150.0);
        assert!((even - STREAM_RADIUS).abs() < 1e-4, "{even}");
        assert!(tube_radius(&drop, link, 0.5) > 1.5 * STREAM_RADIUS && tube_radius(&drop, link, 0.01) == STREAM_THICKEST);
        assert_eq!(tube_radius(&drop, link, 100.0), STREAM_THINNEST);
        let late = Drop { age: 0.2, ..drop };
        let crest = Link { phase: PI / 2.0, ..link };
        assert!((tube_radius(&late, crest, 340.0 / 150.0) - (1.0 + NECKING) * STREAM_RADIUS).abs() < 1e-4);
    }

    #[test]
    fn a_landing_splashes_a_few_hops_and_a_bloom_a_second_that_pour_nothing() {
        let (mut drops, mut state) = (Drops::default(), Spurt::default());
        let down = Splashdown { at: Vec3::ZERO, normal: Vec3::Y, velocity: Vec3::new(300.0, -400.0, 0.0), kind: FluidType::Blood, source: 9, share: 0.25, volume: 0.0 };
        for _ in 0..4 {
            splash(&mut state, &mut drops, &down, usize::MAX);
        }
        let blooms = drops.list.iter().filter(|drop| drop.sheet.is_some_and(|sheet| sheet.shape == Shape::Bloom)).count();
        assert_eq!((drops.list.len() - blooms, blooms), (HOPS as usize, BLOOMS as usize));
        assert!(drops.list.iter().all(|drop| drop.volume == 0.0 && drop.velocity.y > 0.0));
        let full = drops.list.len();
        splash(&mut state, &mut drops, &Splashdown { share: 1.0, ..down }, full);
        assert_eq!(drops.list.len(), full, "no splash at the cap");
    }

    #[test]
    fn the_hops_carry_the_parcels_splash_share_and_what_they_cannot_take_lands() {
        let link = Link { serial: 1, share: 1.0, body: 1.0, breaks: 0.2, phase: 0.0 };
        let parcel = Drop { link: Some(link), ..Drop::thrown(Vec3::new(0.0, 10.0, 0.0), Vec3::new(100.0, -300.0, 0.0), 0.5, FluidType::Blood, 5.0, 9) };
        let (mut drops, mut state) = (Drops::default(), Spurt::default());
        drops.list.push(parcel);
        let mut landed = Vec::new();
        drops.step(0.1, floor, &[], &mut landed);
        let [down] = drops.splashdowns[..] else { panic!("{:?}", drops.splashdowns) };
        let left = splash(&mut state, &mut drops, &down, usize::MAX);
        let carried: f32 = drops.list.iter().map(|piece| piece.volume).sum();
        let poured: f32 = landed.iter().map(|landing| landing.volume).sum();
        assert!(drops.list.len() > 1 && left == 0.0 && drops.list.iter().all(|piece| piece.volume > 0.0), "{left} {:?}", drops.list);
        assert!((poured + carried - 5.0).abs() < 1e-5, "{poured} + {carried}");
        let full = drops.list.len();
        assert_eq!(splash(&mut state, &mut drops, &down, full), down.volume, "a splash the cap stops lands its share");
        assert_eq!(drops.list.len(), full);
        for _ in 0..600 {
            drops.step(1.0 / 60.0, floor, &[], &mut landed);
        }
        let poured: f32 = landed.iter().map(|landing| landing.volume).sum();
        assert!(drops.list.is_empty() && (poured - 5.0).abs() < 1e-4, "every hop lands its share, past its life too: {poured}");
    }

    #[test]
    fn parcels_leave_room_under_the_cap_for_their_splashes() {
        let (mut drops, mut state) = (Drops::default(), Spurt::default());
        spurt(&mut state, &mut drops, &neck(), parcel_rate(10), 1.0, 100);
        assert_eq!(drops.list.len(), 70);
        spurt(&mut state, &mut drops, &neck(), parcel_rate(10), 1.0, 100);
        assert_eq!(drops.list.len(), 70, "full at the spurt's share of the cap");
    }

}
