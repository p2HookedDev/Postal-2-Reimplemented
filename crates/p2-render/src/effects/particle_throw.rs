use bevy::asset::Handle;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::Resource;
use bevy::image::Image;
use bevy::math::{Vec3, Vec4};
use p2_bevy_assets::to_bevy;
use p2_math::Vector;
use p2_particles::{DirectionUsage, DrawStyle, EmitterProperties, SpriteParticle};
use p2_handoff::{FluidType, ObjectId, PersonHit};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::effects::debris::{PieceBirth, PieceBirths, PieceKind};
use crate::effects::gpu_particles::{Droplet, MIST, STREAK, TEXTURE_SLOTS, UNLIT, UNPUSHED, pool_size};
use crate::effects::liquids::{LiquidSpray, SprayForm};
use crate::effects::particle_frame::DrawnParticles;

const SOURCES_KEPT: usize = 4096;
const LIFE_LEAST: f32 = 0.7;
const LIFE_SPREAD: f32 = 0.6;
const DROPLET_GRAVITY: f32 = 800.0;

pub(crate) const METRE: f32 = 52.5;
const BIG_HIT: f32 = 15.0;
const LEAST_DAMAGE: f32 = 5.0;
const MOST_DAMAGE: f32 = 100.0;
const BODY_MOST: f32 = 0.8;
const HIT_REACH: f32 = 48.0;
const EXIT: f32 = 16.0;
const HIT_MEMORY: f32 = 0.25;
const RADIAL: f32 = 0.35;
const WAYLESS: f32 = 20.0;
const MIST_SECONDS: f32 = 0.5;
const MIST_HALF: [f32; 2] = [0.15 * METRE, 0.3 * METRE];
const MIST_DRIFT: f32 = 0.5 * METRE;
const STREAKS: [f32; 2] = [24.0, 120.0];
const RADIAL_STREAKS: [f32; 2] = [180.0, 360.0];
const BACK_SHARE: f32 = 0.2;
const CONE: [f32; 2] = [17.5, 12.5];
const SMALL_HIT_SPEED: [f32; 2] = [4.0 * METRE, 10.0 * METRE];
const BIG_HIT_SPEED: [f32; 2] = [8.0 * METRE, 18.0 * METRE];
const STREAK_SPEED: [f32; 2] = [1.0 * METRE, 6.0 * METRE];
const STREAK_SMALL_HIT: f32 = 0.7;
const STREAK_SECONDS: [f32; 2] = [0.3, 0.7];
const STREAK_HALF: [f32; 2] = [0.0025 * METRE, 0.01 * METRE];
const STREAK_DRAG: [f32; 2] = [0.3, 2.0];
const STREAK_GRAVITY: [f32; 2] = [3.0 * METRE, 4.5 * METRE];
const SHEETS: [f32; 2] = [2.0, 4.0];
const HEAVY_LIFE: [f32; 2] = [0.35, 0.5];
const SHEET_CONE: f32 = 45.0;
const BLOOM_LIFT: f32 = 3.0;
const HEAVY: [f32; 2] = [1.0, 4.0];
const RADIAL_HEAVY: [f32; 2] = [5.0, 12.0];
const HEAVY_SPEED: [f32; 2] = [0.2, 0.35];
const HEAVY_RADIUS: [f32; 2] = [0.08, 0.2];
const LUMP_BLOOD: f32 = 6.0;
const BLOWOUT_SECONDS: [f32; 2] = [0.1, 0.2];
const BLOWOUT_MIST_HALF: f32 = 0.4 * METRE;
const BLOWOUT_CONE: f32 = 120.0;
const BLOWOUT_SPEED: [f32; 2] = [2.0 * METRE, 8.0 * METRE];
const SPATTER_CONE: f32 = 110.0;
const SPATTER_SPEED: [f32; 2] = [6.0 * METRE, 13.0 * METRE];
const SPATTER_RADIUS: [f32; 2] = [0.06, 0.12];
const SPATTER_LIFE: [f32; 2] = [0.15, 0.3];
const GIB_HEAVY_SPEED: [f32; 2] = [3.0 * METRE, 7.0 * METRE];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Throws {
    Droplets,
    Pieces(PieceKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gore {
    Retail,
    Extra,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wet {
    Dry,
    Lump,
    Brain,
    Gib,
}

struct Blowout {
    specks: f32,
    sheets: u32,
    spatter: u32,
    heavies: u32,
}

const HEAD_BLOWOUT: Blowout = Blowout { specks: 160.0, sheets: 8, spatter: 24, heavies: 0 };
const GIB_BLOWOUT: Blowout = Blowout { specks: 240.0, sheets: 12, spatter: 32, heavies: 12 };

impl Wet {
    fn blowout(self) -> Option<&'static Blowout> {
        match self {
            Self::Brain => Some(&HEAD_BLOWOUT),
            Self::Gib => Some(&GIB_BLOWOUT),
            Self::Dry | Self::Lump => None,
        }
    }
}

const PIECE_WORDS: [(&str, Throws); 6] = [
    ("glassshards", Throws::Pieces(PieceKind::Flat)),
    ("plywoodparts", Throws::Pieces(PieceKind::Flat)),
    ("skullchunks", Throws::Pieces(PieceKind::Lump)),
    (BRAIN_WORD, Throws::Pieces(PieceKind::Lump)),
    ("chunk", Throws::Droplets),
    ("concrete", Throws::Droplets),
];
const SPARK_WORD: &str = "softwhitedot";
const FUSE_WORD: &str = "sparkler";
const BRAIN_WORD: &str = "brainchunks";
const SPARK: Throws = Throws::Pieces(PieceKind::Spark);

fn detail_of(texture: &str, props: &EmitterProperties) -> Option<Throws> {
    let texture = texture.to_ascii_lowercase();
    if texture.contains(FUSE_WORD) {
        return Some(SPARK);
    }
    if texture.contains(SPARK_WORD) {
        return (props.use_direction_as != DirectionUsage::None).then_some(SPARK);
    }
    let lies = matches!(props.use_direction_as, DirectionUsage::Normal | DirectionUsage::UpAndNormal | DirectionUsage::RightAndNormal);
    let blended = matches!(props.draw_style, DrawStyle::AlphaBlend | DrawStyle::AlphaModulate);
    if !blended || lies {
        return None;
    }
    PIECE_WORDS.iter().find(|(word, _)| texture.contains(word)).map(|&(_, throws)| throws)
}

#[derive(Clone, Copy)]
struct Throw {
    per_level: f32,
    speed: f32,
    seconds: f32,
    size: [f32; 2],
    least: f32,
    most: f32,
    fling: [f32; 2],
}

const CHUNK: Throw = Throw { per_level: 0.6, speed: 160.0, seconds: 8.0, size: [0.2, 0.45], least: 0.3, most: 3.0, fling: [0.5, 1.2] };
const BLOOD_CHUNK: Throw = Throw { seconds: 0.38, size: [0.03, 0.06], least: 0.08, most: 0.25, ..CHUNK };

pub(crate) const LONGEST_DROPLET_LIFE: f32 = CHUNK.seconds * (LIFE_LEAST + LIFE_SPREAD);

fn throw_of(throws: Throws) -> Throw {
    match throws {
        Throws::Droplets => CHUNK,
        Throws::Pieces(PieceKind::Flat) => Throw { per_level: 0.8, speed: 200.0, seconds: 30.0, size: [0.5, 1.0], least: 0.3, most: 6.0, fling: [0.5, 1.2] },
        Throws::Pieces(PieceKind::Spark) => Throw { per_level: 0.8, speed: 300.0, seconds: 1.0, size: [0.4, 0.7], least: 0.3, most: 3.0, fling: [0.5, 1.2] },
        Throws::Pieces(PieceKind::Lump | PieceKind::Chunk) => Throw { per_level: 0.5, seconds: 15.0, size: [0.4, 0.8], most: 7.0, fling: [0.8, 1.3], ..CHUNK },
    }
}

const FULL_LEVELS: f32 = 5.0;
const PAST_FULL: f32 = 0.4;

fn amount(level: u8) -> f32 {
    let level = f32::from(level);
    level.min(FULL_LEVELS) + (level - FULL_LEVELS).max(0.0) * PAST_FULL
}

fn droplets_per_sprite(level: u8, throws: Throws) -> u32 {
    (amount(level) * throw_of(throws).per_level).ceil() as u32
}

#[derive(Clone, Copy)]
struct Source {
    throws: Throws,
    slot: u32,
    blood: bool,
    seen: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Companion {
    Brain,
    Mesh,
}

#[derive(Resource, Default)]
pub(crate) struct Spawner {
    map: u32,
    sources: FxHashMap<(Entity, u32), Source>,
    companions: FxHashMap<(Entity, u32), Companion>,
    pub(crate) textures: Vec<Handle<Image>>,
    pub(crate) sprays: Vec<LiquidSpray>,
    hits: Vec<RecentHit>,
    seed: u32,
}

pub(crate) fn next_unit(seed: &mut u32) -> f32 {
    let mut x = (*seed).max(1);
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *seed = x;
    (x >> 8) as f32 / 16_777_216.0
}

fn thrown(sprite: &SpriteParticle, throw: &Throw, step: f32, seed: &mut u32) -> (Vec3, Vec3, f32) {
    let here = Vec3::from(to_bevy(sprite.location));
    let moved = here - Vec3::from(to_bevy(sprite.previous));
    let jitter = Vec3::new(next_unit(seed), next_unit(seed), next_unit(seed)) * 2.0 - Vec3::ONE;
    let own = if step > 1e-4 { moved / step } else { Vec3::ZERO };
    let own = if own.length() > 20.0 { own.clamp_length_max(900.0) } else { (Vec3::Y + jitter).normalize_or(Vec3::Y) * throw.speed };
    let velocity = own * (throw.fling[0] + (throw.fling[1] - throw.fling[0]) * next_unit(seed)) + jitter * 0.35 * own.length();
    let at = here + jitter * (sprite.size[0] * 0.3).min(4.0);
    let half = (sprite.size[0] * (throw.size[0] + (throw.size[1] - throw.size[0]) * next_unit(seed))).clamp(throw.least, throw.most);
    (at, velocity, half)
}

fn sprite_rgb(sprite: &SpriteParticle) -> Vec3 {
    let [r, g, b, _] = sprite.color.map(|c| f32::from(c) / 255.0);
    Vec3::new(r, g, b)
}

fn droplet(sprite: &SpriteParticle, chunk: &Throw, slot: u32, origin: Vec3, step: f32, light: Vec4, seed: &mut u32) -> Droplet {
    let (at, velocity, half) = thrown(sprite, chunk, step, seed);
    let seconds = chunk.seconds * (LIFE_LEAST + LIFE_SPREAD * next_unit(seed));
    let turn = next_unit(seed) * std::f32::consts::TAU;
    Droplet {
        place: (at + origin).extend(0.0),
        velocity: velocity.extend(seconds),
        colour: sprite_rgb(sprite).extend(half),
        rect: Vec4::from_array(sprite.uv),
        shape: Vec4::new(slot as f32, 0.0, turn, DROPLET_GRAVITY),
        rest: Vec4::ZERO,
        light,
    }
}

pub(crate) fn between([low, high]: [f32; 2], t: f32) -> f32 {
    low + (high - low) * t
}

#[derive(Clone, Copy, Debug)]
struct RecentHit {
    person: ObjectId,
    at: Vec3,
    momentum: Vec3,
    damage: f32,
    spread: f32,
    age: f32,
    sprayed: bool,
    headshot: bool,
}

enum Claim {
    Fresh(RecentHit),
    Sprayed,
    Unknown,
}

fn claim(hits: &mut [RecentHit], at: Vec3) -> Claim {
    let near = |hit: &RecentHit| hit.at.distance(at) < HIT_REACH + hit.spread;
    let fresh = hits.iter_mut().filter(|hit| !hit.sprayed && near(hit)).min_by(|a, b| a.at.distance(at).total_cmp(&b.at.distance(at)));
    if let Some(hit) = fresh {
        hit.sprayed = true;
        return Claim::Fresh(*hit);
    }
    if hits.iter().any(near) { Claim::Sprayed } else { Claim::Unknown }
}

#[derive(Clone, Copy, Debug)]
struct Burst {
    axis: Vec3,
    radial: bool,
    back: bool,
    big: f32,
}

fn burst_of(sprites: &[&SpriteParticle], step: f32, hit: Option<&RecentHit>) -> Burst {
    let (mut sum, mut speed) = (Vec3::ZERO, 0.0);
    for sprite in sprites {
        let moved = Vec3::from(to_bevy(sprite.location)) - Vec3::from(to_bevy(sprite.previous));
        let own = if step > 1e-4 { moved / step } else { Vec3::ZERO };
        (sum, speed) = (sum + own, speed + own.length());
    }
    let count = sprites.len() as f32;
    let radial = hit.is_none() && sprites.len() >= 4 && speed >= WAYLESS * count && sum.length() < RADIAL * speed;
    let flat = Vec3::new(sum.x, 0.0, sum.z);
    let level = if flat.length() < WAYLESS * count { Vec3::ZERO } else { flat.normalize() };
    let (axis, back, big) = match hit {
        Some(hit) => {
            let big = if hit.headshot { 1.0 } else { BODY_MOST * ((hit.damage / LEAST_DAMAGE).ln() / (MOST_DAMAGE / LEAST_DAMAGE).ln()).clamp(0.0, 1.0) };
            (hit.momentum.normalize_or(level), hit.momentum != Vec3::ZERO, big)
        }
        None => (level, false, ((count - 1.0) / BIG_HIT).clamp(0.0, 1.0)),
    };
    Burst { axis: if radial { Vec3::ZERO } else { axis }, radial, back: back && !radial, big }
}

pub(crate) fn in_cone(axis: Vec3, degrees: f32, seed: &mut u32) -> Vec3 {
    let cos = 1.0 - next_unit(seed) * (1.0 - degrees.to_radians().cos());
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let turn = next_unit(seed) * std::f32::consts::TAU;
    let (a, b) = axis.any_orthonormal_pair();
    axis * cos + (a * turn.cos() + b * turn.sin()) * sin
}

struct Hit {
    at: Vec3,
    colour: Vec3,
    light: Vec4,
    burst: Burst,
    source: u64,
}

fn mist(at: Vec3, drift: Vec3, seconds: f32, colour: Vec3, light: Vec4, half: f32, seed: &mut u32) -> Droplet {
    Droplet {
        place: at.extend(0.0),
        velocity: drift.extend(seconds),
        colour: colour.extend(half),
        rect: Vec4::ZERO,
        shape: Vec4::new(0.0, MIST, next_unit(seed) * std::f32::consts::TAU, 0.0),
        rest: Vec4::new(0.0, 0.0, 0.0, UNPUSHED),
        light,
    }
}

fn speck(from: Vec3, velocity: Vec3, seconds: f32, colour: Vec3, light: Vec4, one: f32) -> Droplet {
    Droplet {
        place: from.extend(0.0),
        velocity: velocity.extend(seconds),
        colour: colour.extend(between(STREAK_HALF, one)),
        rect: Vec4::new(between(STREAK_DRAG, one), 0.0, 0.0, 0.0),
        shape: Vec4::new(0.0, STREAK, 0.0, between(STREAK_GRAVITY, one)),
        rest: Vec4::new(0.0, 0.0, 0.0, UNPUSHED),
        light,
    }
}

fn spray(hit: &Hit, level: u8, seed: &mut u32, droplets: &mut Vec<Droplet>, sprays: &mut Vec<LiquidSpray>) {
    let Hit { at, colour, light, burst, source } = *hit;
    let big = burst.big;
    let (streaks, heavies) = if burst.radial { (RADIAL_STREAKS, RADIAL_HEAVY) } else { (STREAKS, HEAVY) };
    let cone = if burst.axis == Vec3::ZERO { 180.0 } else { between(CONE, big) };
    let axis = burst.axis.normalize_or(Vec3::Y);
    let speed = [between([SMALL_HIT_SPEED[0], BIG_HIT_SPEED[0]], big), between([SMALL_HIT_SPEED[1], BIG_HIT_SPEED[1]], big)];
    let exit = if burst.back { at + axis * EXIT } else { at };
    let drift = (if burst.back { -axis } else { burst.axis }) * MIST_DRIFT;
    droplets.push(mist(at, drift, MIST_SECONDS, colour, light, between(MIST_HALF, big), seed));
    let streaks = (between(streaks, big) * amount(level) / 5.0).round().max(1.0) as u32;
    let back = if burst.back { (streaks as f32 * BACK_SHARE).round() as u32 } else { 0 };
    let hit_speed = between([STREAK_SMALL_HIT, 1.0], big);
    for index in 0..streaks {
        let (way, from) = if index < back { (-axis, at) } else { (axis, exit) };
        let one = next_unit(seed);
        let velocity = in_cone(way, cone, seed) * between(STREAK_SPEED, one) * hit_speed;
        droplets.push(speck(from, velocity, between(STREAK_SECONDS, one), colour, light, one));
    }
    for _ in 0..between(heavies, big).round() as u32 {
        let velocity = in_cone(axis, cone, seed) * between(speed, next_unit(seed)) * between(HEAVY_SPEED, next_unit(seed));
        let form = SprayForm::Drop { velocity, radius: between(HEAVY_RADIUS, next_unit(seed)), life: between(HEAVY_LIFE, next_unit(seed)) };
        sprays.push(LiquidSpray { at: exit, form, kind: FluidType::Blood, source });
    }
    let sheet_way = if burst.back { -axis } else { axis };
    for _ in 0..between(SHEETS, big).round() as u32 {
        let form = SprayForm::Sheet { way: in_cone(sheet_way, SHEET_CONE.max(cone), seed) };
        sprays.push(LiquidSpray { at, form, kind: FluidType::Blood, source });
    }
    sprays.push(LiquidSpray { at: at + sheet_way * BLOOM_LIFT, form: SprayForm::Bloom { way: sheet_way }, kind: FluidType::Blood, source });
}

impl Spawner {
    fn slot_of(&mut self, image: &Handle<Image>) -> Option<u32> {
        let slot = self.textures.iter().position(|held| held.id() == image.id()).or_else(|| {
            (self.textures.len() < TEXTURE_SLOTS).then(|| {
                self.textures.push(image.clone());
                self.textures.len() - 1
            })
        })?;
        Some(slot as u32)
    }

    pub(crate) fn forget(&mut self) {
        self.sources.clear();
        self.companions.clear();
        self.textures.clear();
        self.hits.clear();
    }

    fn hear(&mut self, hits: &[PersonHit], step: f32) {
        for hit in &mut self.hits {
            hit.age += step;
        }
        self.hits.retain(|hit| hit.age < HIT_MEMORY);
        let first = self.hits.len();
        for hit in hits.iter().filter(|hit| hit.damage > 0.0) {
            let (at, momentum) = (Vec3::from(to_bevy(hit.at)), Vec3::from(to_bevy(hit.momentum)));
            match self.hits[first..].iter_mut().find(|kept| kept.person == hit.person) {
                Some(kept) => {
                    let centre = (kept.at * kept.damage + at * hit.damage) / (kept.damage + hit.damage);
                    kept.spread = (kept.spread + kept.at.distance(centre)).max(at.distance(centre));
                    kept.at = centre;
                    kept.momentum += momentum;
                    kept.damage += hit.damage;
                    kept.headshot |= hit.headshot;
                }
                None => self.hits.push(RecentHit { person: hit.person, at, momentum, damage: hit.damage, spread: 0.0, age: 0.0, sprayed: false, headshot: hit.headshot }),
            }
        }
    }

    pub(crate) fn note(&mut self, drawn: &DrawnParticles) {
        if self.map != drawn.level {
            self.map = drawn.level;
            self.forget();
        }
        for key in &drawn.cleared {
            self.sources.remove(key);
            self.companions.remove(key);
        }
        for look in &drawn.born {
            let key = (look.parent, look.order);
            let seen = look.after_serial.max(self.sources.remove(&key).map_or(0, |held| held.seen));
            let name = look.name.to_ascii_lowercase();
            if name.contains(BRAIN_WORD) {
                self.companions.insert(key, Companion::Brain);
            } else {
                self.companions.remove(&key);
            }
            if let Some(throws) = detail_of(&look.name, &look.props)
                && let Some(slot) = self.slot_of(&look.image)
            {
                let blood = throws == Throws::Droplets && name.contains("blood");
                self.sources.insert(key, Source { throws, slot, blood, seen });
            }
        }
        for look in &drawn.born_meshes {
            let key = (look.parent, look.order);
            self.sources.remove(&key);
            self.companions.insert(key, Companion::Mesh);
        }
    }

    fn wet(&self, parent: Entity, order: u32, orders: u32, source: Source) -> Wet {
        let beside = |companion| (0..orders).any(|at| self.companions.get(&(parent, at)) == Some(&companion));
        match source.throws {
            Throws::Pieces(PieceKind::Lump) if self.companions.get(&(parent, order)) == Some(&Companion::Brain) => Wet::Brain,
            Throws::Pieces(PieceKind::Lump) if beside(Companion::Brain) => Wet::Lump,
            Throws::Droplets if source.blood && beside(Companion::Mesh) => Wet::Gib,
            _ => Wet::Dry,
        }
    }

    #[expect(clippy::too_many_arguments, reason = "the sprite and what its pieces take from it")]
    fn pieces(&mut self, kind: PieceKind, slot: u32, sprite: &SpriteParticle, parent: Entity, count: u32, step: f32, light: Vec4, births: &mut PieceBirths) -> Option<(Vec3, Vec3)> {
        let image = self.textures.get(slot as usize).filter(|_| count > 0)?.clone();
        let throw = throw_of(Throws::Pieces(kind));
        let tint = sprite_rgb(sprite) * light.truncate();
        let mut first = None;
        for _ in 0..count {
            let (at, velocity, half) = thrown(sprite, &throw, step, &mut self.seed);
            first.get_or_insert((at, velocity));
            births.1.push((births.0.len(), sprite_rgb(sprite).extend(light.w)));
            births.0.push(PieceBirth {
                kind,
                place: Vector::from(to_bevy(at)),
                velocity: Vector::from(to_bevy(velocity)),
                half,
                uv: sprite.uv,
                image: image.clone(),
                tint,
                parent,
                seconds: throw.seconds,
            });
        }
        first
    }

    fn blow_out(&mut self, blowout: &Blowout, at: Vec3, colour: Vec3, light: Vec4, level: u8, source: u64) -> Vec<Droplet> {
        let seed = &mut self.seed;
        let mut made = vec![mist(at, Vec3::ZERO, BLOWOUT_SECONDS[1], colour, light, BLOWOUT_MIST_HALF, seed)];
        for _ in 0..(blowout.specks * amount(level) / 5.0).round() as u32 {
            let one = next_unit(seed);
            made.push(speck(at, in_cone(Vec3::Y, BLOWOUT_CONE, seed) * between(BLOWOUT_SPEED, one), between(BLOWOUT_SECONDS, one), colour, light, one));
        }
        for _ in 0..blowout.sheets {
            self.sprays.push(LiquidSpray { at, form: SprayForm::Burst { way: in_cone(Vec3::Y, BLOWOUT_CONE, seed) }, kind: FluidType::Blood, source });
        }
        let drops = [(blowout.spatter, SPATTER_SPEED, SPATTER_RADIUS, SPATTER_LIFE), (blowout.heavies, GIB_HEAVY_SPEED, HEAVY_RADIUS, HEAVY_LIFE)];
        for (count, speed, radius, life) in drops {
            for _ in 0..count {
                let velocity = in_cone(Vec3::Y, SPATTER_CONE, seed) * between(speed, next_unit(seed));
                let form = SprayForm::Drop { velocity, radius: between(radius, next_unit(seed)), life: between(life, next_unit(seed)) };
                self.sprays.push(LiquidSpray { at, form, kind: FluidType::Blood, source });
            }
        }
        made
    }

    #[expect(clippy::too_many_arguments, reason = "the frame's facts the throw reads")]
    pub(crate) fn throw(
        &mut self,
        drawn: &DrawnParticles,
        level: u8,
        gore: Gore,
        origin: Option<Vec3>,
        step: f32,
        hits: &[PersonHit],
        light_at: impl Fn(Entity) -> Vec4,
        births: &mut PieceBirths,
    ) -> Vec<Droplet> {
        self.hear(hits, step);
        let cap = pool_size(level) as usize;
        let mut newborn = Vec::new();
        for slot in &drawn.actors {
            let eligible = slot.drawn && slot.overlay.is_none() && slot.puddle_seed.is_none();
            for (order, emitter) in slot.emitters.iter().enumerate() {
                let key = (slot.parent, order as u32);
                let Some(source) = self.sources.get_mut(&key) else { continue };
                let before = source.seen;
                let Some(newest) = emitter.sprites.iter().map(|sprite| sprite.serial).max().filter(|&newest| newest > before) else { continue };
                source.seen = newest;
                let source = *source;
                let Some(origin) = origin.filter(|_| eligible) else { continue };
                let count = droplets_per_sprite(level, source.throws);
                let wet = if gore == Gore::Extra { self.wet(slot.parent, key.1, slot.emitters.len() as u32, source) } else { Wet::Dry };
                let fresh: Vec<&SpriteParticle> = emitter.sprites.iter().filter(|sprite| sprite.serial > before).collect();
                let centre = fresh.iter().map(|sprite| Vec3::from(to_bevy(sprite.location))).sum::<Vec3>() / fresh.len().max(1) as f32;
                let light = light_at(slot.parent);
                if let Some(blowout) = wet.blowout().filter(|_| before == 0)
                    && let Some(first) = fresh.first()
                {
                    let made = self.blow_out(blowout, centre + origin, sprite_rgb(first), light, level, slot.parent.to_bits());
                    let room = cap - newborn.len().min(cap);
                    newborn.extend(made.into_iter().take(room));
                }
                if source.blood && before == 0 {
                    let claimed = claim(&mut self.hits, centre);
                    if let Some(first) = fresh.first().filter(|_| !matches!(claimed, Claim::Sprayed)) {
                        let person = if let Claim::Fresh(hit) = &claimed { Some(hit) } else { None };
                        let hit = Hit { at: centre + origin, colour: sprite_rgb(first), light, burst: burst_of(&fresh, step, person), source: slot.parent.to_bits() };
                        let mut made = Vec::new();
                        spray(&hit, level, &mut self.seed, &mut made, &mut self.sprays);
                        let room = cap - newborn.len().min(cap);
                        newborn.extend(made.into_iter().take(room));
                    }
                }
                for sprite in fresh {
                    let launch = match source.throws {
                        Throws::Pieces(kind) => {
                            let light = if kind == PieceKind::Spark { UNLIT } else { light };
                            self.pieces(kind, source.slot, sprite, slot.parent, count, step, light, births)
                        }
                        Throws::Droplets => {
                            let room = count.min((cap - newborn.len().min(cap)) as u32);
                            let chunk = if source.blood { BLOOD_CHUNK } else { CHUNK };
                            for _ in 0..room {
                                let mut made = droplet(sprite, &chunk, source.slot, origin, step, light, &mut self.seed);
                                if source.blood {
                                    made.rest.w = UNPUSHED;
                                }
                                newborn.push(made);
                            }
                            if wet == Wet::Gib {
                                let lumps = droplets_per_sprite(level, Throws::Pieces(PieceKind::Lump));
                                self.pieces(PieceKind::Lump, source.slot, sprite, slot.parent, lumps, step, light, births)
                            } else {
                                None
                            }
                        }
                    };
                    if let Some((at, velocity)) = launch.filter(|_| wet != Wet::Dry) {
                        let form = SprayForm::Carrier { velocity, volume: LUMP_BLOOD };
                        self.sprays.push(LiquidSpray { at: at + origin, form, kind: FluidType::Blood, source: slot.parent.to_bits() });
                    }
                }
            }
        }
        if self.sources.len() + self.companions.len() > SOURCES_KEPT {
            let live: FxHashSet<Entity> = drawn.actors.iter().map(|slot| slot.parent).collect();
            self.sources.retain(|(parent, _), _| live.contains(parent));
            self.companions.retain(|(parent, _), _| live.contains(parent));
        }
        newborn
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/effects/particle_throw.rs"]
mod tests;
