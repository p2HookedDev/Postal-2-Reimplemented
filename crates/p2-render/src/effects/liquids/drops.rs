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
    if !total.is_finite() {
        *owed = 0.0;
        return 0;
    }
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
        for made in 0..count.min(cap.saturating_sub(self.list.len())) {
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
#[path = "../../../../p2-tests/unit/p2-render/effects/liquids/drops.rs"]
mod tests;
