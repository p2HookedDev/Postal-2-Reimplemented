use std::f32::consts::PI;

use bevy::math::Vec3;
use bevy::tasks::ComputeTaskPool;
use p2_handoff::FluidType;

use super::LiquidLanding;
use super::air_draw::Shape;
use super::drips::HOP_LIFT;
use crate::effects::particle_throw::{between, in_cone, next_unit};

pub(crate) const GRAVITY: f32 = 950.0;
pub(crate) const HIT_GRAVITY: f32 = 0.5 * GRAVITY;
const DROPS_PER_LEVEL: usize = 128;
const MOST_DROPS: usize = 1024;
pub(super) const MOST_AGE: f32 = 4.0;
const HOP_SPEED: f32 = 120.0;
const HOP_POUR: f32 = 0.6;
const HOP_SHRINK: f32 = 0.74;
const HOP_SLIDE: f32 = 0.55;
const HOP_REBOUND: f32 = 0.25;
const BODY_GRACE: f32 = 0.1;
const BODY_SLIDE: f32 = 0.7;
const BODY_REBOUND: f32 = 0.2;
const BODY_CONTACTS: u8 = 6;
const BODY_BOX_SLACK: f32 = 1.0;
const PARALLEL_DROPS: usize = 64;
const HOP_SHARE: f32 = 0.2;
const CARRIER_HOPS: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Carrier {
    Shown,
    Lump,
    Landed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Drop {
    pub(crate) at: Vec3,
    pub(crate) velocity: Vec3,
    pub(crate) radius: f32,
    pub(crate) age: f32,
    pub(crate) life: f32,
    pub(crate) gravity: f32,
    pub(crate) drag: f32,
    pub(crate) kind: FluidType,
    pub(crate) volume: f32,
    pub(crate) source: u64,
    pub(crate) sheet: Option<Sheet>,
    pub(crate) link: Option<Link>,
    pub(crate) bounces: u8,
    pub(crate) body_contacts: u8,
    pub(crate) carrier: Carrier,
}

impl Drop {
    pub(crate) fn thrown(at: Vec3, velocity: Vec3, radius: f32, kind: FluidType, volume: f32, source: u64) -> Self {
        Self { at, velocity, radius, age: 0.0, life: MOST_AGE, gravity: GRAVITY, drag: 0.0, kind, volume, source, sheet: None, link: None, bounces: 0, body_contacts: 0, carrier: Carrier::Shown }
    }

    pub(crate) fn carrier(at: Vec3, velocity: Vec3, kind: FluidType, volume: f32, source: u64) -> Self {
        let drop = Self::thrown(at, velocity, sphere_radius(volume), kind, volume, source);
        Self { life: 0.0, bounces: CARRIER_HOPS, body_contacts: BODY_CONTACTS, carrier: Carrier::Lump, ..drop }
    }

    fn rounded(&self) -> Self {
        Self::thrown(self.at, self.velocity, sphere_radius(self.volume), self.kind, self.volume, self.source)
    }

    fn dry(&self) -> bool {
        self.sheet.is_some() && self.volume <= 0.0
    }

    fn stain(&mut self, at: Vec3, normal: Vec3, volume: f32, splats: &mut Vec<SplatLanding>) {
        if self.carrier == Carrier::Lump {
            splats.push(SplatLanding { at, normal, volume });
            self.carrier = Carrier::Landed;
        }
    }

    fn lives(&self) -> bool {
        self.age < self.life || (self.volume > 0.0 && self.age < MOST_AGE)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Link {
    pub(crate) serial: u32,
    pub(crate) share: f32,
    pub(crate) body: f32,
    pub(crate) breaks: f32,
    pub(crate) phase: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Splashdown {
    pub(crate) at: Vec3,
    pub(crate) normal: Vec3,
    pub(crate) velocity: Vec3,
    pub(crate) kind: FluidType,
    pub(crate) source: u64,
    pub(crate) share: f32,
    pub(crate) volume: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SplatLanding {
    pub(crate) at: Vec3,
    pub(crate) normal: Vec3,
    pub(crate) volume: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Sheet {
    pub(crate) aim: Vec3,
    pub(crate) length: f32,
    pub(crate) width: f32,
    pub(crate) seed: f32,
    pub(crate) shape: Shape,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SheetFeed {
    pub(crate) shape: Shape,
    pub(crate) spread: f32,
    pub(crate) speed: [f32; 2],
    pub(crate) length: [f32; 2],
    pub(crate) width: [f32; 2],
    pub(crate) life: [f32; 2],
    pub(crate) gravity: [f32; 2],
    pub(crate) drag: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Feed {
    pub(crate) source: u64,
    pub(crate) kind: FluidType,
    pub(crate) from: Vec3,
    pub(crate) velocity: [Vec3; 2],
    pub(crate) radius: [f32; 2],
    pub(crate) life: [f32; 2],
    pub(crate) gravity: f32,
    pub(crate) pours: bool,
}

pub(crate) fn drop_cap(level: u8) -> usize {
    (DROPS_PER_LEVEL * usize::from(level)).min(MOST_DROPS)
}

pub(crate) fn sphere_volume(radius: f32) -> f32 {
    4.0 / 3.0 * PI * radius.powi(3)
}

pub(super) fn sphere_radius(volume: f32) -> f32 {
    (3.0 * volume / (4.0 * PI)).cbrt()
}

pub(crate) fn due(owed: &mut f32, per_second: f32, seconds: f32) -> usize {
    let total = *owed + per_second.max(0.0) * seconds;
    let count = total.floor();
    *owed = total - count;
    count as usize
}

#[derive(Default)]
pub(crate) struct Drops {
    pub(crate) list: Vec<Drop>,
    pub(crate) splashdowns: Vec<Splashdown>,
    pub(crate) splats: Vec<SplatLanding>,
    seed: u32,
    met: Vec<Option<(Vec3, Vec3)>>,
}

impl Drops {
    pub(crate) fn throw(&mut self, drop: Drop, cap: usize) {
        if self.list.len() < cap {
            self.list.push(drop);
        }
    }

    pub(crate) fn unit(&mut self) -> f32 {
        next_unit(&mut self.seed)
    }

    pub(crate) fn throw_from(&mut self, feed: &Feed, strength: f32, count: usize, seconds: f32, cap: usize) {
        let [low, high] = feed.velocity;
        for made in 0..count {
            let [a, b, c, d, e] = [(); 5].map(|()| next_unit(&mut self.seed));
            let velocity = (low + (high - low) * Vec3::new(a, b, c)) * strength;
            let lead = seconds * (count - made) as f32 / count as f32;
            let radius = feed.radius[0] + (feed.radius[1] - feed.radius[0]) * d * d;
            let volume = if feed.pours { sphere_volume(radius) } else { 0.0 };
            let life = feed.life[0] + (feed.life[1] - feed.life[0]) * e;
            self.throw(Drop { life, gravity: feed.gravity, ..Drop::thrown(feed.from + velocity * lead, velocity, radius, feed.kind, volume, feed.source) }, cap);
        }
    }

    pub(crate) fn tear(&mut self, feed: &SheetFeed, from: Vec3, launch: Vec3, kind: FluidType, source: u64, cap: usize) {
        let [one, seed] = [(); 2].map(|()| next_unit(&mut self.seed));
        let aim = in_cone(launch.normalize_or(Vec3::Y), feed.spread, &mut self.seed);
        let sheet = Sheet { aim, length: between(feed.length, one), width: between(feed.width, one), seed, shape: feed.shape };
        let velocity = aim * (launch.length() * between(feed.speed, one));
        let drop = Drop::thrown(from, velocity, 0.0, kind, 0.0, source);
        self.throw(Drop { life: between(feed.life, one), gravity: between(feed.gravity, one), drag: between(feed.drag, one), sheet: Some(sheet), ..drop }, cap);
    }

    pub(crate) fn step(&mut self, seconds: f32, hit: impl Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)> + Sync, bodies: &[(Vec3, f32)], landed: &mut Vec<LiquidLanding>) {
        let Self { list, splashdowns, splats, met, .. } = self;
        trace_all(list.as_slice(), seconds, &hit, met);
        let mut traced = met.iter();
        let around = bodies.iter().map(|&(centre, body)| (centre - body, centre + body)).reduce(|(lo, hi), (low, high)| (lo.min(low), hi.max(high)));
        list.retain_mut(|drop| {
            drop.age += seconds;
            let (moved, to) = step_end(drop, drop.age, seconds);
            let gravity = Vec3::NEG_Y * drop.gravity;
            let dry = drop.dry();
            let met = traced.next().copied().flatten();
            let near = around.is_some_and(|(lo, hi)| {
                let reach = drop.radius + BODY_BOX_SLACK;
                drop.at.min(to).cmple(hi + reach).all() && drop.at.max(to).cmpge(lo - reach).all()
            });
            let feels = !dry && near && drop.age >= BODY_GRACE && drop.body_contacts < BODY_CONTACTS;
            let body = if feels { first_body(drop.at, to, drop.radius, bodies) } else { None };
            if let Some((share, centre, reach)) = body.filter(|&(share, ..)| met.is_none_or(|(at, _)| share * share * drop.at.distance_squared(to) < drop.at.distance_squared(at))) {
                let normal = (drop.at.lerp(to, share) - centre).normalize_or(Vec3::Y);
                let velocity = drop.velocity + gravity * (moved * share);
                let into = normal * velocity.dot(normal).min(0.0);
                drop.velocity = (velocity - into) * BODY_SLIDE - into * BODY_REBOUND;
                if drop.sheet.is_some() {
                    *drop = Drop { age: drop.age, ..drop.rounded() };
                }
                drop.at = centre + normal * (reach + drop.radius + HOP_LIFT);
                drop.body_contacts += 1;
                return drop.lives();
            }
            let Some((at, normal)) = met else {
                (drop.at, drop.velocity) = (to, (drop.velocity + gravity * moved) * (1.0 - drop.drag * moved).max(0.0));
                if drop.age >= drop.life && drop.sheet.is_some() && drop.volume > 0.0 {
                    *drop = drop.rounded();
                }
                return drop.lives();
            };
            let into = normal * drop.velocity.dot(normal);
            if drop.volume > 0.0 && drop.bounces > 0 && into.length() > HOP_SPEED {
                let poured = drop.volume * HOP_POUR;
                landed.push(LiquidLanding { at, normal, kind: drop.kind, volume: poured, velocity: drop.velocity });
                drop.stain(at, normal, poured, splats);
                drop.volume -= poured;
                drop.radius *= HOP_SHRINK;
                drop.velocity = (drop.velocity - into) * HOP_SLIDE - into * HOP_REBOUND;
                drop.at = at + normal * HOP_LIFT;
                drop.bounces -= 1;
                return drop.lives();
            }
            let hops = drop.link.map_or(0.0, |_| drop.volume * HOP_SHARE);
            if drop.volume > hops {
                landed.push(LiquidLanding { at, normal, kind: drop.kind, volume: drop.volume - hops, velocity: drop.velocity });
                drop.stain(at, normal, drop.volume - hops, splats);
            }
            if let Some(link) = drop.link {
                splashdowns.push(Splashdown { at, normal, velocity: drop.velocity, kind: drop.kind, source: drop.source, share: link.share, volume: hops });
            }
            false
        });
    }
}

fn step_end(drop: &Drop, age: f32, seconds: f32) -> (f32, Vec3) {
    let moved = seconds.min(age);
    (moved, drop.at + drop.velocity * moved + Vec3::NEG_Y * drop.gravity * (0.5 * moved * moved))
}

fn trace_all(list: &[Drop], seconds: f32, hit: &(impl Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)> + Sync), met: &mut Vec<Option<(Vec3, Vec3)>>) {
    let trace = |drop: &Drop| if drop.dry() { None } else { hit(drop.at, step_end(drop, drop.age + seconds, seconds).1) };
    met.clear();
    let Some(pool) = ComputeTaskPool::try_get().filter(|_| list.len() >= PARALLEL_DROPS) else {
        met.extend(list.iter().map(&trace));
        return;
    };
    met.resize(list.len(), None);
    let share = list.len().div_ceil(pool.thread_num().max(1));
    let trace = &trace;
    pool.scope(|scope| {
        for (met, drops) in met.chunks_mut(share).zip(list.chunks(share)) {
            scope.spawn(async move { met.iter_mut().zip(drops).for_each(|(met, drop)| *met = trace(drop)) });
        }
    });
}

fn first_body(from: Vec3, to: Vec3, radius: f32, bodies: &[(Vec3, f32)]) -> Option<(f32, Vec3, f32)> {
    let way = to - from;
    let (middle, half, along) = (from + way * 0.5, 0.5 * way.length(), way.length_squared());
    bodies
        .iter()
        .filter(|&&(centre, body)| middle.distance_squared(centre) <= (half + body + radius).powi(2))
        .filter_map(|&(centre, body)| {
            let off = from - centre;
            let (closing, outside) = (off.dot(way), off.length_squared() - (body + radius).powi(2));
            let crossing = closing * closing - along * outside;
            (outside > 0.0 && closing < 0.0 && crossing >= 0.0).then(|| ((-closing - crossing.sqrt()) / along, centre, body))
        })
        .filter(|&(share, ..)| share <= 1.0)
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor(from: Vec3, to: Vec3) -> Option<(Vec3, Vec3)> {
        (from.y > 0.0 && to.y <= 0.0).then(|| (from.lerp(to, from.y / (from.y - to.y)), Vec3::Y))
    }

    fn falling(at: Vec3, velocity: Vec3, volume: f32) -> Drops {
        Drops { list: vec![Drop::thrown(at, velocity, 0.5, FluidType::Blood, volume, 1)], ..Drops::default() }
    }

    const BODY: [(Vec3, f32); 1] = [(Vec3::new(0.0, 20.0, 0.0), 5.0)];

    fn past_grace(at: Vec3, velocity: Vec3) -> Drops {
        let mut drops = falling(at, velocity, 2.0);
        drops.list[0].age = 2.0 * BODY_GRACE;
        drops
    }

    fn run(drops: &mut Drops, steps: usize) -> Vec<LiquidLanding> {
        let mut landed = Vec::new();
        for _ in 0..steps {
            drops.step(1.0 / 60.0, floor, &BODY, &mut landed);
        }
        landed
    }

    #[test]
    fn a_drop_falls_under_gravity_and_dies_out_of_the_world() {
        let mut drops = falling(Vec3::ZERO, Vec3::ZERO, 1.0);
        let mut landed = Vec::new();
        for _ in 0..5 {
            drops.step(0.1, |_, _| None, &[], &mut landed);
        }
        let drop = drops.list[0];
        assert!((drop.at.y + 0.5 * GRAVITY * 0.25).abs() < 1e-2, "{}", drop.at.y);
        assert!((drop.velocity.y + GRAVITY * 0.5).abs() < 1e-2);
        for _ in 0..40 {
            drops.step(0.1, |_, _| None, &[], &mut landed);
        }
        assert!(drops.list.is_empty() && landed.is_empty());
    }

    #[test]
    fn a_stream_parcel_keeps_a_share_of_its_volume_for_its_splashdown() {
        let link = Link { serial: 1, share: 0.1, body: 1.0, breaks: 0.2, phase: 0.0 };
        let mut drops = Drops { list: vec![Drop { link: Some(link), ..Drop::thrown(Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -300.0, 0.0), 0.5, FluidType::Blood, 5.0, 1) }], ..Drops::default() };
        let mut landed = Vec::new();
        drops.step(0.1, floor, &[], &mut landed);
        let ([landing], [down]) = (&landed[..], &drops.splashdowns[..]) else { panic!("{landed:?}") };
        assert!((down.volume - 5.0 * HOP_SHARE).abs() < 1e-6 && (landing.volume + down.volume - 5.0).abs() < 1e-6, "{landing:?} {down:?}");
    }

    #[test]
    fn a_landing_pours_once_and_leaves_nothing_behind() {
        let mut drops = falling(Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -300.0, 0.0), 2.0);
        let mut landed = Vec::new();
        drops.step(0.1, floor, &[], &mut landed);
        assert_eq!(landed.len(), 1);
        assert!(landed[0].at.y.abs() < 1e-4, "{}", landed[0].at.y);
        assert_eq!((landed[0].normal, landed[0].volume), (Vec3::Y, 2.0));
        assert!(drops.list.is_empty());
    }

    #[test]
    fn a_fast_drop_leaves_most_of_itself_where_it_hits_and_hops_on_with_the_rest() {
        let hopper = Drop { bounces: 1, ..Drop::thrown(Vec3::new(0.0, 10.0, 0.0), Vec3::new(200.0, -300.0, 0.0), 0.5, FluidType::Blood, 5.0, 1) };
        let mut drops = Drops { list: vec![hopper], ..Drops::default() };
        let mut landed = Vec::new();
        drops.step(0.1, floor, &[], &mut landed);
        let [first] = landed[..] else { panic!("{landed:?}") };
        let [hop] = drops.list[..] else { panic!("{:?}", drops.list) };
        assert_eq!((first.volume, hop.volume + first.volume, hop.bounces), (5.0 * HOP_POUR, 5.0, 0));
        assert!(hop.velocity.x > 0.0 && hop.velocity.y > 0.0 && (hop.at.y - HOP_LIFT).abs() < 1e-4 && (hop.radius - 0.5 * HOP_SHRINK).abs() < 1e-6, "{hop:?}");
        for _ in 0..100 {
            drops.step(0.01, floor, &[], &mut landed);
        }
        assert!(drops.list.is_empty() && landed.len() == 2, "{landed:?}");
        assert_eq!(landed.iter().map(|landing| landing.volume).sum::<f32>(), 5.0);
    }

    #[test]
    fn a_slow_drop_lands_whole_though_it_may_bounce() {
        let slow = Drop { bounces: 1, ..Drop::thrown(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, -100.0, 0.0), 0.5, FluidType::Blood, 2.0, 1) };
        let mut drops = Drops { list: vec![slow], ..Drops::default() };
        let mut landed = Vec::new();
        drops.step(0.05, floor, &[], &mut landed);
        assert!(drops.list.is_empty() && landed.len() == 1 && landed[0].volume == 2.0, "{landed:?}");
    }

    #[test]
    fn a_sheet_that_carries_volume_lands_and_pours_it() {
        let feed = SheetFeed { shape: Shape::Sheet, spread: 0.0, speed: [1.0; 2], length: [10.0; 2], width: [4.0; 2], life: [0.3; 2], gravity: [0.0; 2], drag: [0.0; 2] };
        let mut drops = Drops::default();
        drops.tear(&feed, Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_Y * 100.0, FluidType::Blood, 1, usize::MAX);
        for drop in &mut drops.list {
            drop.volume = 2.0;
        }
        let mut landed = Vec::new();
        drops.step(0.1, floor, &[], &mut landed);
        assert!(drops.list.is_empty() && landed.len() == 1 && landed[0].volume == 2.0 && landed[0].at.y.abs() < 1e-4, "{landed:?}");
    }

    #[test]
    fn a_sheet_that_carries_volume_and_ends_in_the_air_lands_as_a_drop() {
        let feed = SheetFeed { shape: Shape::Sheet, spread: 0.0, speed: [1.0; 2], length: [10.0; 2], width: [4.0; 2], life: [0.1; 2], gravity: [0.0; 2], drag: [0.0; 2] };
        let mut drops = Drops::default();
        drops.tear(&feed, Vec3::new(0.0, 30.0, 0.0), Vec3::Y * 100.0, FluidType::Blood, 1, usize::MAX);
        for drop in &mut drops.list {
            drop.volume = 2.0;
        }
        let mut landed = Vec::new();
        for _ in 0..120 {
            drops.step(1.0 / 60.0, floor, &[], &mut landed);
        }
        assert!(drops.list.is_empty() && landed.len() == 1 && landed[0].volume == 2.0, "{landed:?}");
    }

    #[test]
    fn a_drop_that_is_only_seen_pours_nothing() {
        let mut drops = falling(Vec3::new(0.0, 0.5, 0.0), Vec3::ZERO, 0.0);
        let mut landed = Vec::new();
        drops.step(0.05, floor, &[], &mut landed);
        assert!(drops.list.is_empty() && landed.is_empty());
    }

    #[test]
    fn only_a_stream_parcel_that_lands_splashes_and_it_brings_its_share() {
        let link = Link { serial: 3, share: 0.01, body: 2.0, breaks: 0.2, phase: 0.0 };
        let parcel = Drop { link: Some(link), ..Drop::thrown(Vec3::new(1.0, 1.0, 0.0), Vec3::NEG_Y * 100.0, 0.8, FluidType::Blood, 0.4, 7) };
        let plain = Drop::thrown(Vec3::new(-1.0, 1.0, 0.0), Vec3::NEG_Y * 100.0, 0.8, FluidType::Blood, 0.4, 7);
        let mut drops = Drops { list: vec![parcel, plain], ..Drops::default() };
        let mut landed = Vec::new();
        drops.step(0.05, floor, &[], &mut landed);
        assert_eq!(landed.len(), 2);
        let [down] = drops.splashdowns[..] else { panic!("{:?}", drops.splashdowns) };
        assert!(down.at.distance(Vec3::X) < 1e-4 && down.normal == Vec3::Y && down.source == 7 && down.share == 0.01);
    }

    #[test]
    fn a_drop_born_partway_through_a_step_moves_only_for_the_time_since() {
        let late = Drop { age: -0.075, gravity: 0.0, ..Drop::thrown(Vec3::ZERO, Vec3::X * 100.0, 0.5, FluidType::Blood, 0.0, 1) };
        let mut drops = Drops { list: vec![late], ..Drops::default() };
        drops.step(0.1, |_, _| None, &[], &mut Vec::new());
        assert!((drops.list[0].at.x - 2.5).abs() < 1e-3 && (drops.list[0].age - 0.025).abs() < 1e-5, "{:?}", drops.list[0]);
    }

    #[test]
    fn the_drops_keep_to_their_cap() {
        assert_eq!((drop_cap(0), drop_cap(1), drop_cap(10)), (0, 128, MOST_DROPS));
        let mut owed = 0.0;
        assert_eq!((0..4).map(|_| due(&mut owed, 10.0, 0.05)).sum::<usize>(), 2);
        let feed = Feed { source: 1, kind: FluidType::Blood, from: Vec3::ZERO, velocity: [Vec3::X; 2], radius: [0.5, 1.0], life: [0.3, 0.5], gravity: GRAVITY, pours: true };
        let mut drops = Drops::default();
        drops.throw_from(&feed, 1.0, 10, 0.1, 4);
        assert_eq!(drops.list.len(), 4);
        assert!(drops.list.iter().all(|drop| drop.volume >= sphere_volume(0.5) && drop.at.x > 0.0 && (0.3..=0.5).contains(&drop.life)));
    }

    #[test]
    fn a_drop_ends_at_its_life_and_falls_at_its_own_gravity() {
        let seen = Drop { life: 0.3, gravity: HIT_GRAVITY, ..Drop::thrown(Vec3::ZERO, Vec3::ZERO, 0.5, FluidType::Blood, 0.0, 1) };
        let pouring = Drop::thrown(Vec3::ZERO, Vec3::ZERO, 0.5, FluidType::Blood, 1.0, 1);
        let mut drops = Drops { list: vec![seen, pouring], ..Drops::default() };
        let mut landed = Vec::new();
        drops.step(0.2, |_, _| None, &[], &mut landed);
        assert!((drops.list[0].velocity.y + HIT_GRAVITY * 0.2).abs() < 1e-3 && (drops.list[1].velocity.y + GRAVITY * 0.2).abs() < 1e-3);
        drops.step(0.2, |_, _| None, &[], &mut landed);
        assert_eq!(drops.list.len(), 1);
        assert_eq!(drops.list[0].volume, 1.0);
    }

    #[test]
    fn a_sheet_is_big_fast_and_long_lived_together_and_pours_nothing() {
        let feed = SheetFeed { shape: Shape::Sheet, spread: 0.0, speed: [0.5, 1.0], length: [10.0, 20.0], width: [4.0, 8.0], life: [0.2, 0.5], gravity: [100.0, 200.0], drag: [1.0, 2.0] };
        let mut drops = Drops::default();
        for _ in 0..40 {
            drops.tear(&feed, Vec3::ZERO, Vec3::X * 30.0, FluidType::Blood, 1, usize::MAX);
        }
        let share = |value: f32, [low, high]: [f32; 2]| (value - low) / (high - low);
        for drop in &drops.list {
            let Some(sheet) = drop.sheet else { panic!("a torn drop is a sheet") };
            let one = share(sheet.length, feed.length);
            let all = [share(sheet.width, feed.width), share(drop.velocity.length() / 30.0, feed.speed), share(drop.life, feed.life), share(drop.gravity, feed.gravity), share(drop.drag, feed.drag)];
            assert!((0.0..=1.0).contains(&one) && all.iter().all(|other| (other - one).abs() < 1e-3), "{one} {all:?}");
            assert!(sheet.aim.distance(Vec3::X) < 1e-5 && drop.volume == 0.0 && (0.0..1.0).contains(&sheet.seed));
        }
    }

    #[test]
    fn drag_slows_a_drop_by_its_share_a_second() {
        let slowed = Drop { gravity: 0.0, drag: 2.0, ..Drop::thrown(Vec3::ZERO, Vec3::X * 100.0, 0.5, FluidType::Blood, 0.0, 1) };
        let mut drops = Drops { list: vec![slowed], ..Drops::default() };
        drops.step(0.1, |_, _| None, &[], &mut Vec::new());
        assert!((drops.list[0].velocity.x - 80.0).abs() < 1e-3, "{}", drops.list[0].velocity.x);
    }

    #[test]
    fn a_sheet_sinks_into_the_floor_and_lives_out_its_life() {
        let feed = SheetFeed { shape: Shape::Sheet, spread: 0.0, speed: [1.0; 2], length: [10.0; 2], width: [4.0; 2], life: [0.3; 2], gravity: [0.0; 2], drag: [0.0; 2] };
        let mut drops = Drops::default();
        drops.tear(&feed, Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_Y * 100.0, FluidType::Blood, 1, usize::MAX);
        let mut landed = Vec::new();
        drops.step(0.1, floor, &[], &mut landed);
        assert!(drops.list.len() == 1 && drops.list[0].at.y < 0.0 && landed.is_empty());
        drops.step(0.25, floor, &[], &mut landed);
        assert!(drops.list.is_empty() && landed.is_empty());
    }

    #[test]
    fn a_drop_glances_off_a_body_without_pouring_then_pours_all_of_itself_on_the_floor() {
        let mut drops = past_grace(Vec3::new(1.0, 40.0, 0.0), Vec3::NEG_Y * 100.0);
        let mut landed = Vec::new();
        for _ in 0..30 {
            drops.step(1.0 / 60.0, floor, &BODY, &mut landed);
            if drops.list.first().is_some_and(|drop| drop.body_contacts > 0) {
                break;
            }
        }
        let [off] = drops.list[..] else { panic!("{landed:?}") };
        assert!(landed.is_empty() && off.body_contacts == 1 && off.velocity.x > 0.0 && off.velocity.y > 0.0 && off.at.distance(BODY[0].0) > BODY[0].1 + off.radius, "{off:?}");
        landed.extend(run(&mut drops, 120));
        assert!(drops.list.is_empty() && landed.len() == 1 && landed[0].volume == 2.0 && landed[0].at.y.abs() < 1e-3, "{landed:?}");
    }

    #[test]
    fn a_drop_born_inside_a_body_passes_out_of_it() {
        let mut drops = past_grace(BODY[0].0 + Vec3::Y * 3.0, Vec3::NEG_Y * 300.0);
        let landed = run(&mut drops, 30);
        assert!(drops.list.is_empty() && landed.len() == 1 && landed[0].volume == 2.0 && landed[0].velocity.y < -300.0, "{landed:?}");
    }

    #[test]
    fn a_young_drop_passes_through_a_body() {
        let mut drops = falling(Vec3::new(0.0, 30.0, 0.0), Vec3::NEG_Y * 1000.0, 2.0);
        let landed = run(&mut drops, 3);
        assert!(drops.list.is_empty() && landed.len() == 1 && landed[0].volume == 2.0 && landed[0].velocity.y < -1000.0, "{landed:?}");
    }

    #[test]
    fn a_drop_resting_on_a_still_body_gives_up_and_pours_on_the_floor() {
        let mut drops = past_grace(BODY[0].0 + Vec3::Y * 6.0, Vec3::ZERO);
        let (mut landed, mut most) = (Vec::new(), 0);
        for _ in 0..120 {
            drops.step(1.0 / 60.0, floor, &BODY, &mut landed);
            most = drops.list.first().map_or(most, |drop| drop.body_contacts);
        }
        assert!(most == BODY_CONTACTS && drops.list.is_empty() && landed.len() == 1 && landed[0].volume == 2.0, "{most} {landed:?}");
    }

    #[test]
    fn the_level_wins_when_it_is_nearer_than_a_body() {
        let below = [(Vec3::new(0.0, -10.0, 0.0), 5.0)];
        let mut drops = past_grace(Vec3::new(0.0, 2.0, 0.0), Vec3::NEG_Y * 1200.0);
        let mut landed = Vec::new();
        drops.step(1.0 / 60.0, floor, &below, &mut landed);
        assert!(drops.list.is_empty() && landed.len() == 1 && landed[0].volume == 2.0 && landed[0].at.y.abs() < 1e-4, "{landed:?}");
    }

    #[test]
    fn a_body_nearer_than_the_level_wins() {
        let above = [(Vec3::new(0.0, 6.0, 0.0), 5.0)];
        let mut drops = past_grace(Vec3::new(0.0, 13.0, 0.0), Vec3::NEG_Y * 1200.0);
        let mut landed = Vec::new();
        drops.step(1.0 / 60.0, floor, &above, &mut landed);
        let [off] = drops.list[..] else { panic!("{landed:?}") };
        assert!(landed.is_empty() && off.body_contacts == 1 && off.velocity.y > 0.0 && off.at.y > 11.5, "{off:?}");
    }

    #[test]
    fn a_drop_a_body_holds_past_its_life_still_pours_on_the_floor() {
        let mut drops = past_grace(BODY[0].0 + Vec3::Y * 6.0, Vec3::ZERO);
        drops.list[0].life = 2.5 * BODY_GRACE;
        let landed = run(&mut drops, 120);
        assert!(drops.list.is_empty() && landed.len() == 1 && landed[0].volume == 2.0, "{landed:?}");
    }

    #[test]
    fn a_carrier_lays_one_splat_where_it_first_lands_and_its_hops_only_pour() {
        let carrier = Drop::carrier(Vec3::new(0.0, 10.0, 0.0), Vec3::new(300.0, -400.0, 0.0), FluidType::Blood, 6.0, 1);
        assert!(carrier.life == 0.0 && carrier.bounces == CARRIER_HOPS && (sphere_volume(carrier.radius) - 6.0).abs() < 1e-4, "{carrier:?}");
        let mut drops = Drops { list: vec![carrier], ..Drops::default() };
        let landed = run(&mut drops, 240);
        let [splat] = drops.splats[..] else { panic!("{:?}", drops.splats) };
        assert!(drops.list.is_empty() && landed.len() > 1 && splat.at.y.abs() < 1e-3 && splat.normal == Vec3::Y, "{landed:?}");
        assert_eq!((splat.volume, splat.at.x), (landed[0].volume, landed[0].at.x));
        assert!((landed.iter().map(|landing| landing.volume).sum::<f32>() - 6.0).abs() < 1e-4);
    }

    #[test]
    fn a_carrier_passes_through_a_body_and_a_shown_drop_lays_no_splat() {
        let mut drops = Drops { list: vec![Drop { age: 2.0 * BODY_GRACE, ..Drop::carrier(Vec3::new(1.0, 40.0, 0.0), Vec3::NEG_Y * 100.0, FluidType::Blood, 2.0, 1) }], ..Drops::default() };
        let landed = run(&mut drops, 120);
        assert!((landed[0].at.x - 1.0).abs() < 1e-4 && drops.splats.len() == 1, "{landed:?}");
        assert!((landed.iter().map(|landing| landing.volume).sum::<f32>() - 2.0).abs() < 1e-4);
        let mut shown = falling(Vec3::new(0.0, 10.0, 0.0), Vec3::NEG_Y * 300.0, 2.0);
        assert!(run(&mut shown, 10).len() == 1 && shown.splats.is_empty());
    }

    #[test]
    fn a_wet_sheet_runs_off_a_body_as_a_drop_and_a_dry_one_passes_through() {
        let feed = SheetFeed { shape: Shape::Sheet, spread: 0.0, speed: [1.0; 2], length: [10.0; 2], width: [4.0; 2], life: [1.0; 2], gravity: [0.0; 2], drag: [0.0; 2] };
        let mut drops = Drops::default();
        for _ in 0..2 {
            drops.tear(&feed, Vec3::new(0.0, 30.5, 0.0), Vec3::NEG_Y * 100.0, FluidType::Blood, 1, usize::MAX);
        }
        for drop in &mut drops.list {
            drop.age = 2.0 * BODY_GRACE;
        }
        drops.list[0].volume = 2.0;
        let landed = run(&mut drops, 6);
        let [wet, dry] = drops.list[..] else { panic!("{:?}", drops.list) };
        assert!(landed.is_empty() && wet.sheet.is_none() && wet.volume == 2.0 && wet.body_contacts == 1 && wet.at.distance(BODY[0].0) > BODY[0].1 + wet.radius, "{wet:?}");
        assert!(dry.sheet.is_some() && dry.at.distance(BODY[0].0) < BODY[0].1, "{dry:?}");
    }
}
