use bevy::asset::Handle;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::image::Image;
use bevy::math::{Vec3, Vec4};
use p2_bevy_assets::to_bevy;
use p2_math::Vector;
use p2_particles::{Beam, EmitterKind, EmitterProperties, MeshParticle, SparkLine, SpriteParticle, StripPoint};
use p2_handoff::FluidType;
use crate::world::frame_facts::FrameFacts;
use crate::world::scene::SectionView;

pub const OCCLUSION_MARGIN: f32 = 8.0;

#[derive(Resource, Default)]
pub struct DrawnParticles {
    pub actors: Vec<DrawnActor>,
    pub repeats: Vec<DrawnRepeat>,
    pub cleared: Vec<(Entity, u32)>,
    pub born: Vec<EmitterLook>,
    pub born_meshes: Vec<MeshEmitterLook>,
    pub blasts: Vec<Blast>,
    pub explosions: Vec<Blast>,
    pub eye: Vec3,
    pub level: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blast {
    pub at: Vector,
    pub radius: f32,
    pub push: f32,
    pub way: Vector,
}

pub const SHOT_PUSH: (f32, f32) = (48.0, 450.0);

pub(crate) fn push_from_person_hits(facts: Res<FrameFacts>, drawn: Option<ResMut<DrawnParticles>>) {
    let Some(mut drawn) = drawn else { return };
    for hit in facts.person_hits.iter().filter(|hit| hit.damage > 0.0) {
        let way = if hit.momentum.size() > 1e-3 { hit.momentum / hit.momentum.size() } else { Vector::ZERO };
        let (radius, push) = SHOT_PUSH;
        let blasts = &mut drawn.blasts;
        match blasts.iter_mut().find(|blast| (blast.at - hit.at).size() < blast.radius.max(radius)) {
            Some(blast) => blast.way = way,
            None => blasts.push(Blast { at: hit.at, radius, push, way }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiquidRole {
    Stream,
    Drip,
    Puddle,
    Trail,
    Flow,
    Splash,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Liquid {
    pub kind: FluidType,
    pub role: LiquidRole,
    pub has_primary: bool,
    pub burning: bool,
    pub pour: Option<Pour>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pour {
    pub from: Vector,
    pub velocity: [Vector; 2],
    pub acceleration: Vector,
    pub rate: f32,
    pub width_scale: f32,
    pub flowing: bool,
}

pub struct DrawnActor {
    pub actor: Option<p2_handoff::ObjectId>,
    pub parent: Entity,
    pub seen: bool,
    pub drawn: bool,
    pub overlay: Option<usize>,
    pub puddle_seed: Option<u32>,
    pub liquid: Option<Liquid>,
    pub place: Option<Vector>,
    pub eye: Option<Vec3>,
    pub tag: p2_handoff::NameId,
    pub mesh_reach: Option<(Vec3, Vec3)>,
    pub emitters: Vec<DrawnEmitter>,
}

pub struct DrawnRepeat {
    pub source: Entity,
    pub shown: DrawnActor,
}

impl Default for DrawnActor {
    fn default() -> Self {
        Self {
            actor: None,
            parent: Entity::PLACEHOLDER,
            seen: false,
            drawn: false,
            overlay: None,
            puddle_seed: None,
            liquid: None,
            place: None,
            eye: None,
            tag: p2_handoff::NameId::NONE,
            mesh_reach: None,
            emitters: Vec::new(),
        }
    }
}

#[derive(Default)]
pub struct DrawnEmitter {
    pub source: Option<usize>,
    pub sprites: Vec<SpriteParticle>,
    pub strip: Vec<StripPoint>,
    pub beams: Vec<Beam>,
    pub sparks: Vec<SparkLine>,
    pub meshes: Vec<MeshParticle>,
    pub shape: EmitterShape,
}

#[derive(Clone, Copy, Default)]
pub struct EmitterShape {
    pub kind: EmitterKind,
    pub facing: Option<Vec3>,
    pub beam_scale: [f32; 2],
    pub sheets: usize,
}

pub struct EmitterLook {
    pub parent: Entity,
    pub order: u32,
    /// Only sprites born after this serial can start new effects with this look.
    pub after_serial: u32,
    pub image: Handle<Image>,
    pub props: EmitterProperties,
    pub name: String,
    pub fogless: bool,
}

pub struct MeshEmitterLook {
    pub parent: Entity,
    pub order: u32,
    pub sections: Vec<SectionView>,
    pub props: EmitterProperties,
}

fn puddle_disc(sprite: &SpriteParticle, origin: Vec3) -> Vec4 {
    (Vec3::from(to_bevy(sprite.location)) + origin).extend(sprite.up.size().min(sprite.right.size()))
}

fn nearest_discs(mut discs: Vec<Vec4>, eye: Vec3, cap: usize) -> Vec<Vec4> {
    discs.sort_by(|a, b| eye.distance_squared(a.truncate()).total_cmp(&eye.distance_squared(b.truncate())));
    discs.truncate(cap);
    discs
}

impl DrawnParticles {
    pub fn leave_level(&mut self) {
        self.actors.clear();
        self.repeats.clear();
        self.cleared.clear();
        self.born.clear();
        self.born_meshes.clear();
        self.blasts.clear();
        self.explosions.clear();
        self.level = self.level.wrapping_add(1);
    }

    pub(crate) fn puddle_discs(&self, origin: Vec3, eye: Vec3, cap: usize) -> Vec<Vec4> {
        let puddles = self.actors.iter().filter(|slot| slot.drawn && slot.overlay.is_none() && slot.puddle_seed.is_some());
        let sprites = puddles.flat_map(|slot| slot.emitters.iter().flat_map(|emitter| &emitter.sprites));
        nearest_discs(sprites.map(|sprite| puddle_disc(sprite, origin)).collect(), eye, cap)
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/effects/particle_frame.rs"]
mod tests;
