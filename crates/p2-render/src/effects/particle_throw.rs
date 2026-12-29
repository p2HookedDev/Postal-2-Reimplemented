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
    wet: Wet,
}

#[derive(Resource, Default)]
pub(crate) struct Spawner {
    map: u32,
    sources: FxHashMap<(Entity, u32), Source>,
    seen: FxHashMap<(Entity, u32), u32>,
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
        self.seen.clear();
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
        let heads: FxHashSet<Entity> = drawn.born.iter().filter(|look| look.name.to_ascii_lowercase().contains(BRAIN_WORD)).map(|look| look.parent).collect();
        let gibs: FxHashSet<Entity> = drawn.born_meshes.iter().map(|look| look.parent).collect();
        for look in &drawn.born {
            if let Some(throws) = detail_of(&look.name, &look.props)
                && let Some(slot) = self.slot_of(&look.image)
            {
                let name = look.name.to_ascii_lowercase();
                let blood = throws == Throws::Droplets && name.contains("blood");
                let wet = match throws {
                    Throws::Pieces(PieceKind::Lump) if name.contains(BRAIN_WORD) => Wet::Brain,
                    Throws::Pieces(PieceKind::Lump) if heads.contains(&look.parent) => Wet::Lump,
                    Throws::Droplets if blood && gibs.contains(&look.parent) => Wet::Gib,
                    _ => Wet::Dry,
                };
                self.sources.insert((look.parent, look.order), Source { throws, slot, blood, wet });
            }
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
                let Some(&source) = self.sources.get(&key) else { continue };
                let before = self.seen.get(&key).copied().unwrap_or(0);
                let Some(newest) = emitter.sprites.iter().map(|sprite| sprite.serial).max().filter(|&newest| newest > before) else { continue };
                self.seen.insert(key, newest);
                let Some(origin) = origin.filter(|_| eligible) else { continue };
                let count = droplets_per_sprite(level, source.throws);
                let wet = if gore == Gore::Extra { source.wet } else { Wet::Dry };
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
        if self.sources.len() > SOURCES_KEPT {
            let live: FxHashSet<Entity> = drawn.actors.iter().map(|slot| slot.parent).collect();
            self.sources.retain(|(parent, _), _| live.contains(parent));
            self.seen.retain(|(parent, _), _| live.contains(parent));
        }
        newborn
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::particle_frame::{DrawnActor, DrawnEmitter, EmitterLook, MeshEmitterLook};

    const SHARD: Throws = Throws::Pieces(PieceKind::Flat);
    const HEAD: Throws = Throws::Pieces(PieceKind::Lump);

    #[test]
    fn a_blood_hits_specks_and_mist_take_the_blood_ramp() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/gpu_particles.wesl"));
        assert!(shader.contains("blood_body(STREAK_DEPTH) * lit(in)") && shader.contains("blood_body(mix(MIST_THINNEST, 1.0, density)) * lit(in)"));
    }

    fn drawn_as(draw_style: DrawStyle, use_direction_as: DirectionUsage) -> EmitterProperties {
        EmitterProperties { draw_style, use_direction_as, ..EmitterProperties::default() }
    }

    #[test]
    fn chunks_and_sparks_are_told_by_the_scripts_textures() {
        let blended = drawn_as(DrawStyle::AlphaBlend, DirectionUsage::None);
        for chunk in ["nathans.Skins.bloodchunks1", "nathans.Skins.darkchunks", "nathans.Skins.concrete1"] {
            assert_eq!(detail_of(chunk, &blended), Some(Throws::Droplets), "{chunk}");
        }
        for head in ["nathans.Skins.skullchunks", "nathans.Skins.brainchunks"] {
            assert_eq!(detail_of(head, &blended), Some(HEAD), "{head}");
        }
        for shard in ["nathans.Skins.glassshards", "AW_Textures.plywoodparts_AW", "nathans.Skins.plywoodparts"] {
            assert_eq!(detail_of(shard, &blended), Some(SHARD), "{shard}");
        }
        assert_eq!(detail_of("nathans.Skins.glassshards", &drawn_as(DrawStyle::AlphaModulate, DirectionUsage::None)), Some(SHARD));
        assert_eq!(detail_of("AW_Textures.plywoodparts_AW", &drawn_as(DrawStyle::AlphaBlend, DirectionUsage::Right)), Some(SHARD));
        assert_eq!(detail_of("nathans.Skins.bloodchunks1", &drawn_as(DrawStyle::Translucent, DirectionUsage::None)), None);
        assert_eq!(detail_of("nathans.Skins.concrete1", &drawn_as(DrawStyle::AlphaModulate, DirectionUsage::None)), Some(Throws::Droplets));
        assert_eq!(detail_of("nathans.Skins.kevlar_chunks", &blended), Some(Throws::Droplets));
        assert_eq!(detail_of("nathans.Skins.glassshards", &drawn_as(DrawStyle::AlphaBlend, DirectionUsage::Normal)), None, "a shard lying where it fell");
        assert_eq!(detail_of("xPatchTex.FX.fusesparkler", &drawn_as(DrawStyle::Brighten, DirectionUsage::None)), Some(SPARK));
        assert_eq!(detail_of("nathans.Skins.bloodimpacts", &blended), None);
        assert_eq!(detail_of("nathans.Skins.smoke5", &blended), None);
        let dot = "nathans.Skins.softwhitedot";
        assert_eq!(detail_of(dot, &drawn_as(DrawStyle::Translucent, DirectionUsage::Up)), Some(SPARK));
        assert_eq!(detail_of(dot, &drawn_as(DrawStyle::Translucent, DirectionUsage::None)), None);
    }

    #[test]
    fn droplets_grow_with_the_level_and_stop_at_zero() {
        for throws in [Throws::Droplets, SHARD, SPARK] {
            assert_eq!(droplets_per_sprite(0, throws), 0);
            assert!(droplets_per_sprite(1, throws) >= 1);
            assert!(droplets_per_sprite(10, throws) > droplets_per_sprite(5, throws));
        }
        assert!(droplets_per_sprite(10, SHARD) > droplets_per_sprite(10, Throws::Droplets));
    }

    #[test]
    fn the_amount_climbs_slower_past_level_five() {
        assert_eq!((amount(0), amount(1), amount(5)), (0.0, 1.0, 5.0));
        assert!((amount(10) - 7.0).abs() < 1e-5, "level 10 throws 70% of twice level 5");
        assert!(amount(6) > amount(5) && amount(6) - amount(5) < amount(5) - amount(4));
    }

    #[test]
    fn a_ninth_texture_finds_no_slot() {
        let mut spawner = Spawner::default();
        let mut images = bevy::asset::Assets::<Image>::default();
        let held: Vec<Handle<Image>> = (0..9).map(|_| images.add(Image::default())).collect();
        let slots: Vec<Option<u32>> = held.iter().map(|image| spawner.slot_of(image)).collect();
        assert_eq!(slots[..8], [0, 1, 2, 3, 4, 5, 6, 7].map(Some));
        assert_eq!(slots[8], None);
        assert_eq!(spawner.slot_of(&held[3]), Some(3));
    }

    fn rising_sprite() -> SpriteParticle {
        let nowhere = Vector::new(0.0, 0.0, 0.0);
        SpriteParticle {
            location: Vector::new(0.0, 0.0, 4.0),
            previous: nowhere,
            size: [5.0, 5.0],
            up: nowhere,
            right: nowhere,
            color: [255; 4],
            uv: [0.0, 0.25, 1.0, 0.5],
            blend: None,
            serial: 1,
        }
    }

    #[test]
    fn a_shard_is_larger_and_longer_lived_than_a_chunk() {
        let sprite = rising_sprite();
        let half = |throws| thrown(&sprite, &throw_of(throws), 0.02, &mut 7).2;
        let (chunk, shard) = (half(Throws::Droplets), half(SHARD));
        assert!(shard > chunk, "half size {shard} against {chunk}");
        assert!(shard <= throw_of(SHARD).most);
        let chunk_life = droplet(&sprite, &CHUNK, 0, Vec3::ZERO, 0.02, UNLIT, &mut 7).velocity.w;
        assert!(throw_of(SHARD).seconds > 20.0 && throw_of(SHARD).seconds > chunk_life, "lifetime against {chunk_life}");
    }

    #[test]
    fn a_droplet_keeps_its_sprites_motion_and_texture_cell() {
        let light = Vec4::new(1.0, 0.5, 0.0, 0.5);
        let made = droplet(&rising_sprite(), &CHUNK, 2, Vec3::ZERO, 0.02, light, &mut 7);
        assert!(made.velocity.y > 0.0, "a sprite moving up throws upward: {made:?}");
        assert_eq!(made.rect, Vec4::new(0.0, 0.25, 1.0, 0.5));
        assert_eq!(made.shape.x, 2.0);
        assert!((0.3..=3.0).contains(&made.colour.w));
        assert_eq!(made.shape.w, DROPLET_GRAVITY);
        assert_eq!(made.colour.truncate(), Vec3::ONE, "the white sprite's own colour; the room's light stays apart");
        assert_eq!(made.light, light, "the room's light and the sun's share go to the shader as given");
        assert_eq!(made.rest, Vec4::ZERO, "a droplet is born in the air");
    }

    #[test]
    fn no_droplet_outlives_the_longest_life() {
        let mut seed = 3;
        for _ in 0..1000 {
            let made = droplet(&rising_sprite(), &CHUNK, 0, Vec3::ZERO, 0.02, UNLIT, &mut seed);
            assert!(made.velocity.w < LONGEST_DROPLET_LIFE, "lifetime {}", made.velocity.w);
            let blood = droplet(&rising_sprite(), &BLOOD_CHUNK, 0, Vec3::ZERO, 0.02, UNLIT, &mut seed);
            assert!(blood.velocity.w < 0.5 && blood.colour.w <= 0.25, "a blood chunk is a fine, short spatter: {blood:?}");
        }
    }

    #[test]
    fn a_shard_throws_pieces_and_a_chunk_droplets() {
        let mut spawner = Spawner::default();
        let mut images = bevy::asset::Assets::<Image>::default();
        spawner.textures.push(images.add(Image::default()));
        let parent = Entity::PLACEHOLDER;
        spawner.sources.insert((parent, 0), Source { throws: SHARD, slot: 0, blood: false, wet: Wet::Dry });
        spawner.sources.insert((parent, 1), Source { throws: Throws::Droplets, slot: 0, blood: false, wet: Wet::Dry });
        let emitter = || DrawnEmitter { sprites: vec![rising_sprite()], ..DrawnEmitter::default() };
        let actor = DrawnActor { parent, drawn: true, emitters: vec![emitter(), emitter()], ..DrawnActor::default() };
        let drawn = DrawnParticles { actors: vec![actor], ..DrawnParticles::default() };
        let mut births = PieceBirths::default();
        let droplets = spawner.throw(&drawn, 5, Gore::Retail, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut births);
        assert_eq!(droplets.len() as u32, droplets_per_sprite(5, Throws::Droplets), "only the chunk throws droplets");
        assert_eq!(births.0.len() as u32, droplets_per_sprite(5, SHARD));
        assert!(births.0.iter().all(|birth| birth.half > 0.0 && birth.uv == [0.0, 0.25, 1.0, 0.5] && birth.velocity.z > 0.0), "a rising sprite throws upward in Unreal axes");
        assert!(births.0.iter().all(|birth| birth.kind == PieceKind::Flat && birth.seconds == throw_of(SHARD).seconds));
        assert!(births.1.len() == births.0.len() && births.1.iter().enumerate().all(|(at, &(index, sun))| index == at && sun == Vec4::new(1.0, 1.0, 1.0, 0.0)), "each piece names its place, its white sprite and no sun");
    }

    #[test]
    fn sparks_throw_pieces_and_no_droplets() {
        let mut spawner = Spawner::default();
        let mut images = bevy::asset::Assets::<Image>::default();
        spawner.textures.push(images.add(Image::default()));
        spawner.sources.insert((Entity::PLACEHOLDER, 0), Source { throws: SPARK, slot: 0, blood: false, wet: Wet::Dry });
        let emitter = DrawnEmitter { sprites: vec![rising_sprite()], ..DrawnEmitter::default() };
        let actor = DrawnActor { parent: Entity::PLACEHOLDER, drawn: true, emitters: vec![emitter], ..DrawnActor::default() };
        let drawn = DrawnParticles { actors: vec![actor], ..DrawnParticles::default() };
        let mut births = PieceBirths::default();
        let droplets = spawner.throw(&drawn, 5, Gore::Retail, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut births);
        assert!(droplets.is_empty());
        assert_eq!(births.0.len() as u32, droplets_per_sprite(5, SPARK));
        assert!(births.0.iter().all(|birth| birth.kind == PieceKind::Spark && birth.seconds == throw_of(SPARK).seconds));
    }

    #[test]
    fn a_heads_skull_and_brain_throw_lumps_and_its_blood_droplets() {
        let mut world = bevy::ecs::world::World::new();
        let head = world.spawn_empty().id();
        let mut images = bevy::asset::Assets::<Image>::default();
        let image = images.add(Image::default());
        let look = |order, name: &str| EmitterLook {
            parent: head,
            order,
            image: image.clone(),
            props: drawn_as(DrawStyle::AlphaBlend, DirectionUsage::None),
            name: name.to_owned(),
            fogless: false,
        };
        let born = vec![look(0, "nathans.Skins.skullchunks"), look(1, "nathans.Skins.brainchunks"), look(2, "nathans.Skins.bloodchunks1")];
        let mut spawner = Spawner::default();
        spawner.note(&DrawnParticles { born, ..DrawnParticles::default() });
        let emitter = || DrawnEmitter { sprites: vec![rising_sprite()], ..DrawnEmitter::default() };
        let actor = DrawnActor { parent: head, drawn: true, emitters: vec![emitter(), emitter(), emitter()], ..DrawnActor::default() };
        let drawn = DrawnParticles { actors: vec![actor], ..DrawnParticles::default() };
        let mut births = PieceBirths::default();
        let droplets = spawner.throw(&drawn, 5, Gore::Retail, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut births);
        let chunks = droplets.iter().filter(|droplet| droplet.shape.y == 0.0).count() as u32;
        assert_eq!(chunks, droplets_per_sprite(5, Throws::Droplets), "the blood throws droplets, its spray besides");
        assert_eq!(births.0.len() as u32, 2 * droplets_per_sprite(5, HEAD));
        assert!(births.0.iter().all(|birth| birth.kind == PieceKind::Lump && birth.seconds == throw_of(HEAD).seconds));
        assert!(spawner.sprays.iter().all(|spray| !matches!(spray.form, SprayForm::Carrier { .. } | SprayForm::Burst { .. })), "retail gore adds nothing");
    }

    fn look_of(parent: Entity, order: u32, name: &str, image: &Handle<Image>) -> EmitterLook {
        EmitterLook { parent, order, image: image.clone(), props: drawn_as(DrawStyle::AlphaBlend, DirectionUsage::None), name: name.to_owned(), fogless: false }
    }

    fn carriers(spawner: &Spawner) -> Vec<(Vec3, Vec3)> {
        spawner.sprays.iter().filter_map(|spray| if let SprayForm::Carrier { velocity, volume } = spray.form { (volume == LUMP_BLOOD).then_some((spray.at, velocity)) } else { None }).collect()
    }

    fn bursts(spawner: &Spawner) -> usize {
        spawner.sprays.iter().filter(|spray| matches!(spray.form, SprayForm::Burst { .. })).count()
    }

    #[test]
    fn an_exploded_heads_lumps_carry_blood_where_they_fly_and_its_brain_blows_out_once() {
        let mut world = bevy::ecs::world::World::new();
        let (head, shot) = (world.spawn_empty().id(), world.spawn_empty().id());
        let mut images = bevy::asset::Assets::<Image>::default();
        let image = images.add(Image::default());
        let born = vec![look_of(head, 0, "nathans.Skins.skullchunks", &image), look_of(head, 1, "nathans.Skins.brainchunks", &image), look_of(shot, 0, "nathans.Skins.skullchunks", &image)];
        let mut spawner = Spawner::default();
        spawner.note(&DrawnParticles { born, ..DrawnParticles::default() });
        let drawn_with = |serial| {
            let emitter = || DrawnEmitter { sprites: vec![SpriteParticle { serial, ..rising_sprite() }], ..DrawnEmitter::default() };
            let actor = |parent, emitters| DrawnActor { parent, drawn: true, emitters, ..DrawnActor::default() };
            DrawnParticles { actors: vec![actor(head, vec![emitter(), emitter()]), actor(shot, vec![emitter()])], ..DrawnParticles::default() }
        };
        let mut births = PieceBirths::default();
        let origin = Vec3::new(5.0, 0.0, 0.0);
        let droplets = spawner.throw(&drawn_with(1), 5, Gore::Extra, Some(origin), 0.02, &[], |_| UNLIT, &mut births);
        let per_sprite = droplets_per_sprite(5, HEAD) as usize;
        assert_eq!(births.0.len(), 3 * per_sprite);
        let firsts = [0, per_sprite].map(|at| (Vec3::from(to_bevy(births.0[at].place)) + origin, Vec3::from(to_bevy(births.0[at].velocity))));
        let carried = carriers(&spawner);
        assert!(carried.len() == 2 && carried.iter().zip(firsts).all(|(&(at, velocity), first)| at.distance(first.0) < 1e-3 && velocity.distance(first.1) < 1e-3), "the head's lumps only, a head shot's skull carries none: {carried:?}");
        assert_eq!(bursts(&spawner), HEAD_BLOWOUT.sheets as usize);
        assert_eq!(droplets.iter().filter(|droplet| droplet.shape.y == MIST).count(), 1);
        spawner.sprays.clear();
        spawner.throw(&drawn_with(2), 5, Gore::Extra, Some(origin), 0.02, &[], |_| UNLIT, &mut births);
        assert!(carriers(&spawner).len() == 2 && bursts(&spawner) == 0, "later sprites carry, the blowout was once");
    }

    #[test]
    fn a_blown_up_bodys_chunks_lie_as_lumps_and_carry_blood_with_the_extra_gore_only() {
        let mut world = bevy::ecs::world::World::new();
        let body = world.spawn_empty().id();
        let mut images = bevy::asset::Assets::<Image>::default();
        let image = images.add(Image::default());
        let thrown_with = |gore| {
            let meat = MeshEmitterLook { parent: body, order: 1, sections: Vec::new(), props: EmitterProperties::default() };
            let mut spawner = Spawner::default();
            spawner.note(&DrawnParticles { born: vec![look_of(body, 0, "nathans.Skins.bloodchunks1", &image)], born_meshes: vec![meat], ..DrawnParticles::default() });
            let emitter = DrawnEmitter { sprites: vec![rising_sprite()], ..DrawnEmitter::default() };
            let drawn = DrawnParticles { actors: vec![DrawnActor { parent: body, drawn: true, emitters: vec![emitter], ..DrawnActor::default() }], ..DrawnParticles::default() };
            let mut births = PieceBirths::default();
            spawner.throw(&drawn, 5, gore, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut births);
            (births, carriers(&spawner).len(), bursts(&spawner))
        };
        let (births, carried, burst) = thrown_with(Gore::Retail);
        assert!(births.0.is_empty() && carried == 0 && burst == 0);
        let (births, carried, burst) = thrown_with(Gore::Extra);
        assert!(births.0.len() as u32 == droplets_per_sprite(5, HEAD) && births.0.iter().all(|birth| birth.kind == PieceKind::Lump && birth.seconds == throw_of(HEAD).seconds));
        assert_eq!((carried, burst), (1, GIB_BLOWOUT.sheets as usize));
    }

    #[test]
    fn a_blowout_is_brief_and_its_spatter_and_heavy_drops_carry_blood_from_its_middle() {
        let mut spawner = Spawner::default();
        let made = spawner.blow_out(&GIB_BLOWOUT, Vec3::ONE, Vec3::ONE, UNLIT, 5, 7);
        assert_eq!(made.iter().filter(|droplet| droplet.shape.y == MIST).count(), 1);
        assert_eq!(made.iter().filter(|droplet| droplet.shape.y == STREAK).count(), GIB_BLOWOUT.specks as usize);
        assert!(made.iter().all(|droplet| droplet.velocity.w <= BLOWOUT_SECONDS[1] && droplet.place.truncate() == Vec3::ONE), "gone within a fifth of a second");
        let drops: Vec<f32> = spawner.sprays.iter().filter_map(|spray| if let SprayForm::Drop { velocity, .. } = spray.form { Some(velocity.length()) } else { None }).collect();
        assert_eq!(drops.len() as u32, GIB_BLOWOUT.spatter + GIB_BLOWOUT.heavies);
        assert!(drops[..GIB_BLOWOUT.spatter as usize].iter().all(|&speed| speed >= SPATTER_SPEED[0] - 1e-3), "spatter fast enough to reach the walls");
        assert!(spawner.sprays.iter().all(|spray| spray.at == Vec3::ONE && spray.source == 7 && spray.kind == FluidType::Blood));
    }

    #[test]
    fn a_blood_bursts_first_frame_sprays_once_along_its_hit() {
        let mut spawner = Spawner::default();
        let mut images = bevy::asset::Assets::<Image>::default();
        spawner.textures.push(images.add(Image::default()));
        spawner.sources.insert((Entity::PLACEHOLDER, 0), Source { throws: Throws::Droplets, slot: 0, blood: true, wet: Wet::Dry });
        spawner.sources.insert((Entity::PLACEHOLDER, 1), Source { throws: Throws::Droplets, slot: 0, blood: true, wet: Wet::Dry });
        let drawn_with = |serial| {
            let emitter = || DrawnEmitter { sprites: vec![SpriteParticle { serial, ..rising_sprite() }], ..DrawnEmitter::default() };
            DrawnParticles { actors: vec![DrawnActor { parent: Entity::PLACEHOLDER, drawn: true, emitters: vec![emitter(), emitter()], ..DrawnActor::default() }], ..DrawnParticles::default() }
        };
        let shot = Vector::new(900.0, 0.0, 0.0);
        let hits = [PersonHit { person: ObjectId::from_index(1), at: Vector::new(0.0, 10.0, 4.0), momentum: shot, damage: 20.0, alive: true, headshot: false }];
        let droplets = spawner.throw(&drawn_with(1), 5, Gore::Retail, Some(Vec3::ZERO), 0.02, &hits, |_| UNLIT, &mut PieceBirths::default());
        let way = Vec3::from(to_bevy(shot)).normalize();
        let streaks: Vec<&Droplet> = droplets.iter().filter(|droplet| droplet.shape.y == STREAK).collect();
        assert_eq!(droplets.iter().filter(|droplet| droplet.shape.y == MIST).count(), 1, "the hit's second emitter sprays nothing more");
        assert!(streaks.iter().filter(|streak| streak.velocity.truncate().dot(way) > 0.0).count() > streaks.len() / 2, "the shot's way, not the sprite's rise");
        assert!(droplets.iter().filter(|droplet| droplet.shape.y == 0.0).all(|chunk| chunk.rest.w == UNPUSHED && chunk.velocity.w < 0.5));
        let heavies: Vec<Vec3> = spawner.sprays.iter().filter_map(|spray| if let SprayForm::Drop { velocity, .. } = spray.form { Some(velocity) } else { None }).collect();
        let sheets: Vec<Vec3> = spawner.sprays.iter().filter_map(|spray| if let SprayForm::Sheet { way } = spray.form { Some(way) } else { None }).collect();
        let blooms = spawner.sprays.iter().filter(|spray| matches!(spray.form, SprayForm::Bloom { way: toward } if toward.dot(way) < 0.0)).count();
        assert!(spawner.sprays.iter().all(|spray| spray.kind == FluidType::Blood));
        assert!(!heavies.is_empty() && heavies.iter().all(|velocity| velocity.dot(way) > 0.0));
        assert!((2..=4).contains(&sheets.len()) && sheets.iter().all(|sheet| sheet.dot(way) < 0.0), "sheets torn out of the wound the shooter sees");
        assert_eq!(blooms, 1);
        assert!(streaks.iter().all(|streak| (STREAK_DRAG[0]..=STREAK_DRAG[1]).contains(&streak.rect.x) && (STREAK_GRAVITY[0]..=STREAK_GRAVITY[1]).contains(&streak.shape.w)));
        let taken = std::mem::take(&mut spawner.sprays).len();
        let later = spawner.throw(&drawn_with(2), 5, Gore::Retail, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut PieceBirths::default());
        assert!(taken > 0 && later.iter().all(|droplet| droplet.shape.y == 0.0) && spawner.sprays.is_empty(), "only the first burst sprays");
    }

    #[test]
    fn a_hits_burst_follows_its_momentum_and_grows_with_its_damage() {
        let sprite = rising_sprite();
        let way = Vec3::from(to_bevy(Vector::new(0.0, 900.0, 0.0))).normalize();
        let sprayed = |damage| {
            let hit = RecentHit { person: ObjectId::from_index(1), at: Vec3::ZERO, momentum: way * 900.0, damage, spread: 0.0, age: 0.0, sprayed: false, headshot: false };
            let burst = burst_of(&[&sprite], 0.02, Some(&hit));
            assert!(burst.axis.distance(way) < 1e-5 && burst.back && !burst.radial, "{burst:?}");
            let (mut made, mut heavy) = (Vec::new(), Vec::new());
            spray(&Hit { at: Vec3::ZERO, colour: Vec3::ONE, light: UNLIT, burst, source: 0 }, 5, &mut 11, &mut made, &mut heavy);
            let ahead = made.iter().filter(|droplet| droplet.shape.y == STREAK && droplet.velocity.truncate().dot(way) > 0.0);
            assert!(ahead.clone().count() > 0 && ahead.into_iter().all(|streak| streak.place.truncate().distance(way * EXIT) < 1e-4), "the main spray leaves past the body");
            made.into_iter().filter(|droplet| droplet.shape.y == STREAK).map(|streak| streak.velocity.truncate()).collect::<Vec<_>>()
        };
        let (pistol, shotgun) = (sprayed(10.0), sprayed(60.0));
        assert!(shotgun.len() > pistol.len(), "{} streaks against {}", shotgun.len(), pistol.len());
        let back = pistol.iter().filter(|velocity| velocity.dot(way) < 0.0).count();
        assert_eq!(back, (pistol.len() as f32 * BACK_SHARE).round() as usize, "a fifth goes back toward the shooter");
        let leading = |streaks: &[Vec3]| streaks.iter().map(|velocity| velocity.dot(way)).fold(0.0, f32::max);
        assert!(leading(&shotgun) > leading(&pistol));
    }

    fn sprayed_of(burst: Burst, mut seed: u32) -> Vec<Droplet> {
        let (mut made, mut sprays) = (Vec::new(), Vec::new());
        spray(&Hit { at: Vec3::ZERO, colour: Vec3::ONE, light: UNLIT, burst, source: 0 }, 5, &mut seed, &mut made, &mut sprays);
        made
    }

    #[test]
    fn one_draw_makes_a_speck_big_fast_long_lived_and_dragged() {
        let made = sprayed_of(Burst { axis: Vec3::X, radial: false, back: true, big: 0.5 }, 5);
        let mut specks: Vec<&Droplet> = made.iter().filter(|droplet| droplet.shape.y == STREAK).collect();
        specks.sort_by(|a, b| a.velocity.truncate().length().total_cmp(&b.velocity.truncate().length()));
        let rising = |of: fn(&Droplet) -> f32| specks.windows(2).all(|pair| of(pair[0]) <= of(pair[1]) + 1e-4);
        assert!(specks.len() > 10 && rising(|speck| speck.colour.w) && rising(|speck| speck.velocity.w) && rising(|speck| speck.rect.x) && rising(|speck| speck.shape.w));
        assert!(specks.iter().all(|speck| speck.velocity.w <= STREAK_SECONDS[1] && speck.velocity.truncate().length() <= STREAK_SPEED[1] + 1e-3), "hit blood is gone within 0.7 s");
    }

    #[test]
    fn a_hit_puffs_one_mist_over_the_wound_the_shooter_sees() {
        for (radial, big) in [(false, 0.0), (false, 1.0), (true, 1.0)] {
            let made = sprayed_of(Burst { axis: if radial { Vec3::ZERO } else { Vec3::X }, radial, back: !radial, big }, 3);
            let mists: Vec<&Droplet> = made.iter().filter(|droplet| droplet.shape.y == MIST).collect();
            assert_eq!(mists.len(), 1);
            let mist = mists[0];
            assert!(mist.place.truncate() == Vec3::ZERO && mist.velocity.w == MIST_SECONDS && mist.colour.w == between(MIST_HALF, big) && mist.shape.w == 0.0, "{mist:?}");
            assert!(mist.velocity.truncate().dot(Vec3::X) <= 0.0, "it drifts back toward the shooter: {mist:?}");
        }
    }

    #[test]
    fn only_a_headshot_bursts_in_full() {
        let sprite = rising_sprite();
        let big = |headshot| {
            let hit = RecentHit { person: ObjectId::from_index(1), at: Vec3::ZERO, momentum: Vec3::X * 900.0, damage: 20.0, spread: 0.0, age: 0.0, sprayed: false, headshot };
            burst_of(&[&sprite], 0.02, Some(&hit)).big
        };
        assert!(big(false) <= BODY_MOST);
        assert_eq!(big(true), 1.0);
        let huge = RecentHit { person: ObjectId::from_index(1), at: Vec3::ZERO, momentum: Vec3::X, damage: 500.0, spread: 0.0, age: 0.0, sprayed: false, headshot: false };
        assert_eq!(burst_of(&[&sprite], 0.02, Some(&huge)).big, BODY_MOST);
    }

    #[test]
    fn fresh_rounds_at_the_same_position_and_different_victims_are_distinct() {
        let mut spawner = Spawner::default();
        let hit = PersonHit { person: ObjectId::from_index(1), at: Vector::ZERO, momentum: Vector::ZERO, damage: 8.0, alive: true, headshot: false };
        spawner.hear(&[hit], 0.02);
        spawner.hear(&[], 0.0);
        assert_eq!(spawner.hits.len(), 1);
        spawner.hear(&[hit, PersonHit { person: ObjectId::from_index(2), ..hit }], 0.02);
        assert_eq!(spawner.hits.len(), 3);
    }

    #[test]
    fn pellets_on_one_body_sum_and_keep_its_headshot() {
        let hit = PersonHit { person: ObjectId::from_index(1), at: Vector::new(0.0, 10.0, 4.0), momentum: Vector::new(900.0, 0.0, 0.0), damage: 11.0, alive: true, headshot: true };
        let pellet = PersonHit { at: Vector::new(0.0, 12.0, 4.0), headshot: false, ..hit };
        let mut spawner = Spawner::default();
        spawner.hear(&[pellet, hit], 0.02);
        assert_eq!(spawner.hits.len(), 1);
        assert!(spawner.hits[0].damage == 22.0 && spawner.hits[0].headshot);
    }

    #[test]
    fn a_burst_with_no_shared_way_is_radial_and_none_goes_straight_up() {
        let way = |x: f32, y: f32| SpriteParticle { location: Vector::new(x, y, 0.0), previous: Vector::ZERO, ..rising_sprite() };
        let spread = [way(4.0, 0.0), way(-4.0, 0.0), way(0.0, 4.0), way(0.0, -4.0)];
        assert!(burst_of(&spread.iter().collect::<Vec<_>>(), 0.02, None).radial);
        let rising = [rising_sprite(), rising_sprite(), rising_sprite(), rising_sprite()];
        let burst = burst_of(&rising.iter().collect::<Vec<_>>(), 0.02, None);
        assert!(!burst.radial && burst.axis == Vec3::ZERO && !burst.back, "a rising burst with no hit has no way: {burst:?}");
        let sideways = [0; 2].map(|_| SpriteParticle { location: Vector::new(4.0, 0.0, 4.0), previous: Vector::ZERO, ..rising_sprite() });
        let burst = burst_of(&sideways.iter().collect::<Vec<_>>(), 0.02, None);
        assert!(burst.axis.y.abs() < 1e-6 && burst.axis.length() > 0.99, "level along the sprites: {burst:?}");
        let mut seed = 9;
        assert!((0..100).all(|_| in_cone(Vec3::Y, 15.0, &mut seed).y >= 15f32.to_radians().cos() - 1e-4));
    }
}
