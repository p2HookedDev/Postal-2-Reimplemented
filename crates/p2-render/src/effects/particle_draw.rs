use std::time::Instant;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::primitives::MeshAabb;
use bevy::camera::visibility::{NoFrustumCulling, Visibility};
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{ChildOf, Commands, Query, Res, ResMut, Resource, With, Without};
use bevy::ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy::ecs::system::SystemParam;
use bevy::math::Vec3;
use bevy::mesh::{Mesh, Mesh3d, PrimitiveTopology};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::render::storage::ShaderBuffer;
use bevy::transform::components::Transform;
use p2_particles::{EmitterKind, StripPoint};
use rustc_hash::FxHashMap;

use crate::effects::particle_frame::{DrawnActor, DrawnEmitter, DrawnParticles, DrawnRepeat, EmitterLook, EmitterShape, MeshEmitterLook};
use crate::effects::particle_material::{PARTICLE_SPRITES, ParticleMaterial, ParticleMaterials, RECORD_WORDS, sprite_light};
use crate::world::blended::BlendedMaterial;
use crate::world::translucent_order::TranslucentDraw;
use crate::world::components::OverlaySlot;
use crate::lighting::bsp_light::FrameLights;
use crate::world::frame_facts::FrameFacts;
use crate::lighting::glow_lights::GlowLights;
use p2_host::frame_times::{FrameTimes, MeshWrite, mesh_written};
use p2_host::settings::{ModernLevel, Settings};
use bounds::apply_bounds;
use light::{ActorLight, ParticleLights};
use mesh_particles::{MeshPool, PoolSlot};
use sprites::{MIN_QUADS, SpriteGrid, grid_capacity, sprite_box, sprite_grid, reserve_records, write_sprite_records};
use sparks::{fill_sparks, spark_mesh};
use strips::{empty_quads, fill_beams, fill_smooth_strip, fill_strip};

pub mod bounds;
pub(crate) mod light;
mod mesh_particles;
mod sparks;
pub mod sprites;
pub(crate) mod strips;

pub struct ParticleDrawPlugin;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParticleDrawSystems;

impl Plugin for ParticleDrawPlugin {
    fn build(&self, app: &mut App) {
        init_drawing_resources(app);
        crate::gpu::records::install_record_stream::<ParticleDraws>(app);
        app.init_resource::<sprites::ParticleProjectors>();
        app.configure_sets(PostUpdate, ParticleDrawSystems.before(crate::MaterialBindingSystems))
            .add_systems(PostUpdate, draw_particles.in_set(ParticleDrawSystems));
    }
}

#[derive(Resource, Default)]
pub struct ParticleDraws {
    pub(crate) actors: FxHashMap<Entity, ActorDraw>,
    pub records: Vec<[u32; RECORD_WORDS]>,
    pool_materials: FxHashMap<(String, bool, bool), crate::world::view::SectionMaterial>,
    level: u32,
}

#[derive(Default)]
pub(crate) struct ActorDraw {
    emitters: Vec<EmitterDraw>,
    geometry_hidden: bool,
    drawn_bounds: Option<(Vec3, Vec3)>,
    overlay: Option<usize>,
    light: ActorLight,
}

#[derive(SystemParam)]
pub struct ParticleAssets<'w> {
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<ParticleMaterial>>,
    shared: ResMut<'w, ParticleMaterials>,
    standard_materials: ResMut<'w, Assets<StandardMaterial>>,
    blended: ResMut<'w, Assets<BlendedMaterial>>,
    animated: ResMut<'w, crate::world::view::AnimatedMaterials>,
    sprite_buffers: Option<ResMut<'w, Assets<ShaderBuffer>>>,
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub fn draw_particles(
    mut drawn: ResMut<DrawnParticles>,
    mut draws: ResMut<ParticleDraws>,
    mut assets: ParticleAssets,
    mut commands: Commands,
    parents: Query<(), With<Transform>>,
    mut pool_slots: Query<&mut Transform, (With<PoolSlot>, Without<crate::lighting::lamps::Lamp>)>,
    settings: Option<Res<Settings>>,
    mut lights: ParticleLights,
    projectors: Option<Res<sprites::ParticleProjectors>>,
    mut times: ResMut<FrameTimes>,
) {
    let started = Instant::now();
    let (drawn, draws) = (&mut *drawn, &mut *draws);
    if draws.level != drawn.level {
        draws.level = drawn.level;
        draws.actors.clear();
        draws.pool_materials.clear();
    }
    for (parent, order) in drawn.cleared.drain(..) {
        if let Some(draw) = draws.actors.get_mut(&parent).and_then(|actor| actor.emitters.get_mut(order as usize)) {
            draw.retire(&mut commands);
        }
    }
    for look in drawn.born.drain(..).filter(|look| parents.contains(look.parent)) {
        draws.add_emitter(look, &mut assets, &mut commands);
    }
    for look in drawn.born_meshes.drain(..).filter(|look| parents.contains(look.parent)) {
        draws.add_mesh_emitter(look, &mut assets, &mut commands);
    }
    draws.actors.retain(|parent, _| parents.contains(*parent));
    for DrawnRepeat { source, shown } in drawn.repeats.iter().filter(|repeat| parents.contains(repeat.shown.parent)) {
        draws.repeat_actor(*source, shown.parent, &mut assets.meshes, &mut commands);
    }
    let flow = settings.as_deref().is_some_and(|settings| settings.modern_level(ModernLevel::LiquidFlow) > 0);
    let liquids = settings.as_deref().is_some_and(|settings| settings.modern_level(ModernLevel::Liquids) > 0);
    let lit = settings.as_deref().is_some_and(|settings| settings.modern_level(ModernLevel::ParticleLight) > 0);
    let lit_by = lights.wanted(settings.as_deref());
    lights.forget_changed_lamps(draws.actors.values_mut().map(|actor| &mut actor.light));
    let mut records = std::mem::take(&mut draws.records);
    records.clear();
    let projectors = projectors.as_deref().map_or(&[][..], |projectors| projectors.list.as_slice());
    records.extend(projectors.iter().map(|projector| projector.record));
    for slot in drawn.actors.iter().chain(drawn.repeats.iter().map(|repeat| &repeat.shown)) {
        let Some(actor) = draws.actors.get_mut(&slot.parent) else { continue };
        if slot.seen || slot.drawn {
            lights.follow(&mut actor.light, slot, lit_by);
        }
        if actor.overlay != slot.overlay {
            actor.overlay = slot.overlay;
            let layer = OverlaySlot(slot.overlay);
            let meshes = actor.emitters.iter().filter_map(|draw| draw.mesh.as_ref()).map(|mesh| mesh.entity);
            let slots = actor.emitters.iter().filter_map(|draw| draw.pool.as_ref()).flat_map(MeshPool::slots);
            for entity in meshes.chain(slots) {
                commands.entity(entity).insert(layer);
            }
        }
        // The first hidden frame still runs, to retire meshes and pool slots.
        let hidden = !slot.seen && slot.mesh_reach.is_none() && slot.emitters.iter().all(|e| e.meshes.is_empty());
        if hidden && actor.geometry_hidden {
            continue;
        }
        actor.geometry_hidden = hidden;
        for (order, (draw, emitter)) in actor.emitters.iter_mut().zip(&slot.emitters).enumerate() {
            if let Some(pool) = &mut draw.pool {
                pool.place(&mut commands, &mut pool_slots, slot, order as u32, &emitter.meshes, &mut assets);
            }
        }
        let mut writes =
            MeshWrites { commands: &mut commands, meshes: &mut assets.meshes, records: &mut records, liquid_flow: flow, liquids, lit };
        let (bounds, newly_shown) = fill_emitter_meshes(&mut writes, actor, slot, slot.eye.unwrap_or(drawn.eye));
        write_sprite_records(&mut writes, actor, slot, bounds, projectors);
        let previous = actor.drawn_bounds;
        actor.drawn_bounds = bounds;
        apply_bounds(&mut writes, actor, previous, newly_shown);
    }
    if !records.is_empty() && let Some(buffers) = assets.sprite_buffers.as_deref_mut() {
        reserve_records(buffers, &PARTICLE_SPRITES, &records);
    }
    draws.records = records;
    times.add("particle drawing", started);
}

impl crate::gpu::records::RecordSource for ParticleDraws {
    const BUFFER: Handle<ShaderBuffer> = PARTICLE_SPRITES;

    fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.records)
    }
}

impl ParticleDraws {
    pub(crate) fn light_of(&self, parent: Entity) -> Option<Vec3> {
        self.actors.get(&parent).and_then(|actor| actor.light.header()).map(|[light, _]| light)
    }

    fn add_emitter(&mut self, look: EmitterLook, assets: &mut ParticleAssets, commands: &mut Commands) {
        let EmitterLook { parent, order, image, props, name, fogless, .. } = look;
        let mut material = ParticleMaterial::new(image, &props);
        material.light = sprite_light(props.draw_style, &name, props.use_direction_as);
        if fogless {
            material.params.fogged = 0;
        }
        let material = assets.shared.get_or_add(&mut assets.materials, material);
        let look = GeometryLook { kind: props.kind, accepts_projectors: props.accepts_projectors, material };
        self.actors.entry(parent).or_default().show_emitter((parent, order), &look, &mut assets.meshes, commands);
    }

    fn repeat_actor(&mut self, source: Entity, parent: Entity, meshes: &mut Assets<Mesh>, commands: &mut Commands) {
        self.actors.entry(parent).or_default();
        let [Some(source), Some(repeat)] = self.actors.get_disjoint_mut([&source, &parent]) else { return };
        for (order, held) in (0..).zip(&source.emitters) {
            if let Some(mesh) = &held.mesh {
                repeat.show_emitter((parent, order), &mesh.look, meshes, commands);
                continue;
            }
            let draw = repeat.emitter(order);
            if let (Some(pool), Some(source)) = (&draw.pool, &held.pool)
                && pool.matches(source)
            {
                continue;
            }
            draw.retire(commands);
            draw.pool = held.pool.as_ref().map(MeshPool::unplaced);
        }
        for mut draw in repeat.emitters.drain(source.emitters.len()..) {
            draw.retire(commands);
        }
    }

    fn add_mesh_emitter(&mut self, look: MeshEmitterLook, assets: &mut ParticleAssets, commands: &mut Commands) {
        let MeshEmitterLook { parent, order, sections, props } = look;
        let pool = MeshPool::new(&sections, &props, assets, &mut self.pool_materials);
        let draw = self.actors.entry(parent).or_default().emitter(order);
        if draw.pool.as_ref().is_some_and(|held| held.matches(&pool)) {
            return;
        }
        draw.retire(commands);
        draw.pool = Some(pool);
    }
}

impl ActorDraw {
    fn emitter(&mut self, order: u32) -> &mut EmitterDraw {
        let at = order as usize;
        if self.emitters.len() <= at {
            self.emitters.resize_with(at + 1, Default::default);
        }
        &mut self.emitters[at]
    }

    fn show_emitter(&mut self, (parent, order): (Entity, u32), look: &GeometryLook, meshes: &mut Assets<Mesh>, commands: &mut Commands) {
        let overlay = self.overlay;
        let draw = self.emitter(order);
        if let Some(drawn) = &mut draw.mesh && drawn.look.kind == look.kind {
            drawn.look.accepts_projectors = look.accepts_projectors;
            if drawn.look.material != look.material {
                drawn.look.material.clone_from(&look.material);
                commands.entity(drawn.entity).insert(MeshMaterial3d(look.material.clone()));
            }
            return;
        }
        draw.retire(commands);
        let grid = (!matches!(look.kind, EmitterKind::Strip | EmitterKind::Beam | EmitterKind::Spark)).then_some(SpriteGrid { quads: MIN_QUADS, first: None });
        let mesh = if grid.is_some() {
            sprite_grid(MIN_QUADS)
        } else if look.kind == EmitterKind::Spark {
            spark_mesh()
        } else {
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
            empty_quads(&mut mesh);
            mesh
        };
        let mesh = meshes.add(mesh);
        // The mesh changes every frame, so stale bounds must never frustum cull it; its `Aabb` is for GPU occlusion culling.
        let model = (Mesh3d(mesh.clone()), Transform::default(), Visibility::Hidden, NoFrustumCulling, ChildOf(parent));
        let part = TranslucentDraw::Part { actor: parent, order };
        let entity = commands.spawn((model, MeshMaterial3d(look.material.clone()), part)).id();
        if overlay.is_some() {
            commands.entity(entity).insert(OverlaySlot(overlay));
        }
        *draw = EmitterDraw {
            mesh: Some(EmitterMesh { entity, mesh, look: look.clone(), shown: false, strip_key: None, geometry: None, written: false }),
            grid,
            pool: None,
        };
    }
}

#[derive(Clone)]
struct GeometryLook {
    kind: EmitterKind,
    accepts_projectors: bool,
    material: Handle<ParticleMaterial>,
}

#[derive(Default)]
struct EmitterDraw {
    mesh: Option<EmitterMesh>,
    grid: Option<SpriteGrid>,
    pool: Option<MeshPool>,
}

impl EmitterDraw {
    fn retire(&mut self, commands: &mut Commands) {
        if let Some(mesh) = self.mesh.take() {
            commands.entity(mesh.entity).try_despawn();
        }
        self.grid = None;
        if let Some(pool) = self.pool.take() {
            for entity in pool.slots() {
                commands.entity(entity).try_despawn();
            }
        }
    }
}

struct EmitterMesh {
    entity: Entity,
    mesh: Handle<Mesh>,
    look: GeometryLook,
    shown: bool,
    strip_key: Option<u64>,
    // Unpadded bounds never include the previous frame's sibling meshes.
    geometry: Option<(Vec3, Vec3)>,
    written: bool,
}

fn strip_key(points: &[StripPoint], facing: Vec3) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut key = rustc_hash::FxHasher::default();
    for point in points {
        (point.location.x.to_bits(), point.location.y.to_bits(), point.location.z.to_bits(), point.size.to_bits(), point.color).hash(&mut key);
    }
    facing.to_array().map(f32::to_bits).hash(&mut key);
    key.finish()
}

struct MeshWrites<'a, 'w, 's> {
    commands: &'a mut Commands<'w, 's>,
    meshes: &'a mut Assets<Mesh>,
    records: &'a mut Vec<[u32; RECORD_WORDS]>,
    liquid_flow: bool,
    liquids: bool,
    lit: bool,
}

fn union(bounds: Option<(Vec3, Vec3)>, (min, max): (Vec3, Vec3)) -> (Vec3, Vec3) {
    bounds.map_or((min, max), |(lo, hi)| (lo.min(min), hi.max(max)))
}

fn fill_emitter_meshes(writes: &mut MeshWrites, actor: &mut ActorDraw, slot: &DrawnActor, eye: Vec3) -> (Option<(Vec3, Vec3)>, bool) {
    let (mut bounds, mut newly_shown) = (slot.mesh_reach, false);
    let flow = writes.liquid_flow;
    let ours = writes.liquids && slot.liquid.is_some();
    for (draw, DrawnEmitter { sprites, strip, beams, sparks, shape, .. }) in actor.emitters.iter_mut().zip(&slot.emitters) {
        let EmitterDraw { mesh: Some(EmitterMesh { entity, mesh, shown, strip_key: drawn_key, geometry, written, .. }), grid, .. } = draw else { continue };
        let EmitterShape { kind, facing, beam_scale, sheets } = *shape;
        let visible = slot.seen && !ours && (strip.len() > 1 || !sprites.is_empty() || !beams.is_empty() || !sparks.is_empty());
        if *shown != visible {
            *shown = visible;
            newly_shown |= visible;
            writes.commands.entity(*entity).insert(if *shown { Visibility::Inherited } else { Visibility::Hidden });
        }
        if !*shown {
            continue;
        }
        if let Some(grid) = grid.as_mut() {
            let quads = grid_capacity(grid.quads, sprites.len());
            if quads != grid.quads {
                grid.quads = quads;
                if let Some(mut mesh) = writes.meshes.get_mut(&*mesh) {
                    mesh_written(MeshWrite::SpriteGrid);
                    *mesh = sprite_grid(quads);
                }
            }
            for sprite_bounds in sprites.iter().map(sprite_box) {
                bounds = Some(union(bounds, sprite_bounds));
            }
        } else {
            let key = (kind == EmitterKind::Strip).then(|| strip_key(strip, facing.unwrap_or(eye)) ^ u64::from(flow));
            if (key.is_none() || key != *drawn_key)
                && let Some(mut mesh) = writes.meshes.get_mut(&*mesh)
            {
                let written_as = match (kind, flow) {
                    (EmitterKind::Strip, true) => {
                        fill_smooth_strip(&mut mesh, strip, facing, eye);
                        MeshWrite::Strip
                    }
                    (EmitterKind::Strip, false) => {
                        fill_strip(&mut mesh, strip, facing, eye);
                        MeshWrite::Strip
                    }
                    (EmitterKind::Spark, _) => {
                        fill_sparks(&mut mesh, sparks);
                        MeshWrite::Beam
                    }
                    _ => {
                        fill_beams(&mut mesh, beams, beam_scale, sheets, eye);
                        MeshWrite::Beam
                    }
                };
                mesh_written(written_as);
                mesh.final_aabb = None;
                *geometry = mesh.get_aabb().map(|aabb| (Vec3::from(aabb.min()), Vec3::from(aabb.max())));
                *drawn_key = key;
                *written = true;
            }
            if let Some(own) = *geometry {
                bounds = Some(union(bounds, own));
            }
        }
    }
    (bounds, newly_shown)
}

pub fn init_drawing_resources(app: &mut App) {
    app.init_resource::<DrawnParticles>().init_resource::<ParticleDraws>().init_resource::<ParticleMaterials>().init_resource::<FrameTimes>();
    app.init_resource::<FrameFacts>().init_resource::<FrameLights>().init_resource::<GlowLights>();
    app.init_resource::<Assets<Mesh>>().init_resource::<Assets<ParticleMaterial>>().init_resource::<Assets<StandardMaterial>>().init_resource::<Assets<BlendedMaterial>>().init_resource::<crate::world::view::AnimatedMaterials>();
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/effects/particle_draw.rs"]
mod tests;
