use std::f32::consts::TAU;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{Asset, AssetId, Assets, Handle, RenderAssetUsages, uuid_handle};
use bevy::color::{Alpha, Color, ColorToComponents};
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{Commands, Component, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::light::NotShadowCaster;
use bevy::material::AlphaMode;
use bevy::math::{EulerRot, Mat3, Mat4, Quat, Vec3, Vec4};
use bevy::mesh::{Indices, Mesh, Mesh3d, MeshTag, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline, MaterialPlugin, MeshMaterial3d, StandardMaterial};
use bevy::reflect::Reflect;
use bevy::render::RenderApp;
use bevy::render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::{Shader, ShaderRef};
use bevy::time::Time;
use bevy::transform::components::Transform;
use p2_bevy_assets::{to_bevy, unreal_to_bevy};
use p2_host::settings::{ModernLevel, Settings, modern_on, modern_turned_off};
use p2_math::Vector;
use p2_physics::{Blocks, BodyId, BodyParams, Bounce, Contacts, Shape, World};
use rustc_hash::FxHashMap;

use crate::world::frame_facts::FrameFacts;
use crate::effects::gpu_particles::GpuParticleSystems;
use crate::world::level_collision::{LevelCollision, LevelTriangles};
use crate::effects::particle_draw::ParticleDrawSystems;
use crate::effects::particle_frame::{Blast, DrawnParticles};
use crate::effects::particle_throw::next_unit;
use crate::gpu::shaders::{add_shaders, stage_defs};
use crate::gpu::slot_buffer::SlotBuffer;
use crate::lighting::lamps::{LampReadsBound, LampReads, follow_lamp_reads};
use crate::world::terrain_material::TERRAIN_INDICES;

const PIECES_PER_LEVEL: usize = 64;
const SLOTS: usize = 2 * 10 * PIECES_PER_LEVEL;
const FILE: &str = "debris.wesl";
const DEBRIS_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);
const DEBRIS_TINTS: Handle<ShaderBuffer> = uuid_handle!("e5a03f81-7b6c-4d29-9e14-c83f20a6d7b5");
const BREAK_SHARE: usize = 4;
const WORLDS: usize = 8;
const REACH: f32 = 500.0;
const ROOM: f32 = 200.0;
const THICKNESS: f32 = 2.0;
const LUMP_BODY: f32 = 0.6;
const CHUNK_BODY: f32 = 0.8;
const CHUNK_FLAT: f32 = 0.4;
const CHUNK_THICKNESS: f32 = 1.0;
const CHUNK_TOP: f32 = 0.5;
const CHUNK_BOTTOM: f32 = 0.45;
const CHUNK_SIDES: usize = 7;
const FLECK_SHARE: f32 = 0.2;
const FLECKS: [[f32; 4]; 4] = [[0.5, 0.7, 0.25, 1.0], [0.35, 0.25, 0.18, 1.0], [1.0, 0.6, 0.3, 1.0], [1.15, 1.1, 0.95, 1.0]];
const SPARK_RADIUS: f32 = 1.0;
const GRAVITY: f32 = 950.0;
const SPIN: f32 = 12.0;
const SLEEP: [f32; 3] = [15.0, 0.8, 0.3];
const AWAKE_MOST: f32 = 5.0;
const TOGETHER: f32 = 0.25;
const FADE: f32 = 3.0;
const FRAME_MOST: f32 = 0.1;
const STREAK: f32 = 12.0;
const STREAK_SPEED: f32 = 300.0;
const EMBER: Vec3 = Vec3::new(1.0, 0.15, 0.05);

pub struct DebrisPlugin;

#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct DebrisSystems;

impl Plugin for DebrisPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [FILE]);
        let mut debris = Debris::default();
        debris.loose.tints.upload(&mut app.world_mut().resource_mut::<Assets<ShaderBuffer>>());
        app.add_plugins(MaterialPlugin::<ExtendedMaterial<StandardMaterial, DebrisTint>>::default());
        follow_lamp_reads::<ExtendedMaterial<StandardMaterial, DebrisTint>>(app);
        app.add_systems(PostUpdate, prepare_debris_layouts.before(bevy::asset::AssetEventSystems));
        app.init_resource::<PieceBirths>().insert_resource(debris).add_systems(
            PostUpdate,
            (
                (start_pieces.run_if(modern_on(ModernLevel::GpuParticles)), (|mut debris: ResMut<Debris>| debris.clear()).run_if(modern_turned_off(ModernLevel::GpuParticles))),
                move_pieces,
            )
                .chain().in_set(DebrisSystems).in_set(ParticleDrawSystems).after(GpuParticleSystems),
        );
    }
}

/// The shadow atlas rides in the occlusion slot; the index table is laid out as the terrain's.
#[derive(Asset, AsBindGroup, Reflect, Clone)]
#[bindless(index_table(range(100..140), binding(134)))]
struct DebrisTint {
    #[storage(100, read_only, binding_array(101))]
    tints: Handle<ShaderBuffer>,
    #[storage(137, read_only, binding_array(151))]
    lamp_lists: Handle<ShaderBuffer>,
    #[storage(138, read_only, binding_array(152))]
    lamp_states: Handle<ShaderBuffer>,
}

impl LampReadsBound for ExtendedMaterial<StandardMaterial, DebrisTint> {
    fn lamp_reads(&self) -> LampReads {
        LampReads { lists: self.extension.lamp_lists.clone(), states: self.extension.lamp_states.clone(), atlas: self.base.occlusion_texture.clone() }
    }

    fn bind_lamp_reads(&mut self, reads: &LampReads) {
        (self.extension.lamp_lists, self.extension.lamp_states, self.base.occlusion_texture) = (reads.lists.clone(), reads.states.clone(), reads.atlas.clone());
    }
}

impl MaterialExtension for DebrisTint {
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        stage_defs(descriptor, TERRAIN_INDICES.into());
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(DEBRIS_SHADER)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PieceKind {
    Flat,
    Lump,
    Chunk,
    Spark,
}

fn piece_material(image: Handle<Image>, alpha_mode: AlphaMode) -> ExtendedMaterial<StandardMaterial, DebrisTint> {
    ExtendedMaterial {
        base: StandardMaterial {
            base_color_texture: Some(image),
            alpha_mode,
            unlit: true,
            double_sided: true,
            cull_mode: None,
            ..Default::default()
        },
        extension: DebrisTint { tints: DEBRIS_TINTS, lamp_lists: Handle::default(), lamp_states: Handle::default() },
    }
}

fn prepare_debris_layouts(
    mut commands: Commands,
    hold: Option<Res<crate::gpu::compiling::LoadHold>>,
    settings: Option<Res<Settings>>,
    mut proxies: Local<crate::gpu::compiling::LoadProxies>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ExtendedMaterial<StandardMaterial, DebrisTint>>>,
) {
    let enabled = settings.is_some_and(|settings| settings.modern_level(ModernLevel::GpuParticles) > 0);
    if proxies.needed(&mut commands, enabled && hold.is_some_and(|hold| hold.0)) {
        for kind in [PieceKind::Flat, PieceKind::Spark, PieceKind::Chunk] {
            let traits = kind.traits();
            let material = materials.add(piece_material(Handle::default(), traits.alpha_mode));
            proxies.add(&mut commands, &mut meshes, (traits.mesh)([0.0, 0.0, 1.0, 1.0]), material);
        }
    }
}

struct PieceTraits {
    shape: fn(f32) -> Shape,
    friction: f32,
    restitution: f32,
    alpha_mode: AlphaMode,
    mesh: fn([f32; 4]) -> Mesh,
    tumbles: bool,
}

impl PieceKind {
    fn traits(self) -> PieceTraits {
        match self {
            Self::Flat => PieceTraits {
                shape: |half| {
                    let side = half.max(THICKNESS);
                    Shape::Box(Vector::new(side, side, THICKNESS))
                },
                friction: 0.7,
                restitution: 0.15,
                alpha_mode: AlphaMode::Blend,
                mesh: quad,
                tumbles: true,
            },
            Self::Lump => PieceTraits {
                shape: |half| {
                    let side = (half * LUMP_BODY).max(THICKNESS);
                    Shape::Box(Vector::new(side, side, side))
                },
                friction: 0.6,
                restitution: 0.35,
                alpha_mode: AlphaMode::Blend,
                mesh: crossed_quads,
                tumbles: true,
            },
            Self::Chunk => PieceTraits {
                shape: |half| {
                    let side = half * CHUNK_BODY;
                    Shape::Box(Vector::new(side, side, chunk_height(half)))
                },
                friction: 0.9,
                restitution: 0.05,
                alpha_mode: AlphaMode::Opaque,
                mesh: chunk,
                tumbles: true,
            },
            Self::Spark => PieceTraits {
                shape: |_| Shape::Sphere(Vector::ZERO, SPARK_RADIUS),
                friction: 0.1,
                restitution: 0.5,
                alpha_mode: AlphaMode::Add,
                mesh: quad,
                tumbles: false,
            },
        }
    }
}

pub(crate) struct PieceBirth {
    pub(crate) kind: PieceKind,
    pub(crate) place: Vector,
    pub(crate) velocity: Vector,
    pub(crate) half: f32,
    pub(crate) uv: [f32; 4],
    pub(crate) image: Handle<Image>,
    pub(crate) tint: Vec3,
    pub(crate) parent: Entity,
    pub(crate) seconds: f32,
}

#[derive(Resource, Default)]
pub(crate) struct PieceBirths(pub(crate) Vec<PieceBirth>, pub(crate) Vec<(usize, Vec4)>);

#[derive(Component)]
struct DebrisPiece;

#[derive(Clone, Copy)]
struct Piece {
    entity: Entity,
    body: Option<(u32, BodyId)>,
    place: Vector,
    rotation: [f32; 4],
    velocity: Vector,
    half: f32,
    tint: Vec3,
    sun: Vec4,
    slot: u32,
    woke: f32,
    stirred: bool,
}

struct Group {
    parent: Entity,
    kind: PieceKind,
    pieces: Vec<Piece>,
    age: f32,
    seconds: f32,
    ending: bool,
}

struct Place {
    id: u32,
    centre: Vector,
    world: World,
}

struct Loose {
    lying: Vec<Group>,
    sparks: Vec<Group>,
    worlds: Vec<Place>,
    serial: u32,
    seed: u32,
    gone: Vec<Entity>,
    /// Matches `PieceTint` in `debris.wesl`: the linear tint, then the piece's `sun`.
    tints: SlotBuffer<[[f32; 4]; 2]>,
}

impl Default for Loose {
    fn default() -> Self {
        Self { lying: Vec::new(), sparks: Vec::new(), worlds: Vec::new(), serial: 0, seed: 0, gone: Vec::new(), tints: SlotBuffer::new(DEBRIS_TINTS, SLOTS) }
    }
}

fn world_mut(worlds: &mut [Place], id: u32) -> Option<&mut World> {
    worlds.iter_mut().find(|place| place.id == id).map(|place| &mut place.world)
}

fn in_world(body: Option<(u32, BodyId)>, id: u32) -> bool {
    body.is_some_and(|(world, _)| world == id)
}

fn joined(groups: &[Group], parent: Entity, kind: PieceKind) -> Option<usize> {
    groups.iter().rposition(|held| held.parent == parent && held.kind == kind && !held.ending && held.age < TOGETHER)
}

fn room_under_cap(groups: &mut [Group], parent: Entity, kind: PieceKind, cap: usize) -> bool {
    let (counted, sizes): (Vec<usize>, Vec<usize>) = groups.iter().enumerate().filter(|(_, held)| !held.ending).map(|(at, held)| (at, held.pieces.len())).unzip();
    if sizes.iter().sum::<usize>() < cap {
        return true;
    }
    let joins = joined(groups, parent, kind).and_then(|group| counted.iter().position(|&at| at == group));
    let Some(dropped) = groups_to_drop(&sizes, joins, cap) else { return false };
    for &at in &counted[..dropped] {
        let held = &mut groups[at];
        held.ending = true;
        held.seconds = held.seconds.min(held.age + FADE);
    }
    true
}

impl Loose {
    fn list_mut(&mut self, kind: PieceKind) -> &mut Vec<Group> {
        match kind {
            PieceKind::Flat | PieceKind::Lump | PieceKind::Chunk => &mut self.lying,
            PieceKind::Spark => &mut self.sparks,
        }
    }

    fn end(&mut self, groups: impl IntoIterator<Item = Group>) {
        for piece in groups.into_iter().flat_map(|group| group.pieces) {
            if let Some((id, body)) = piece.body
                && let Some(world) = world_mut(&mut self.worlds, id)
            {
                world.remove_body(body);
            }
            self.gone.push(piece.entity);
            self.tints.free(piece.slot);
        }
    }

    fn make_room(&mut self, parent: Entity, kind: PieceKind, cap: usize) -> bool {
        match kind {
            PieceKind::Spark => {
                let room = room_under_cap(&mut self.sparks, parent, kind, cap);
                let ended: Vec<Group> = self.sparks.extract_if(.., |group| group.ending).collect();
                self.end(ended);
                room
            }
            PieceKind::Flat | PieceKind::Lump | PieceKind::Chunk => {
                let own: usize = self.lying.iter().filter(|held| !held.ending && held.parent == parent).map(|held| held.pieces.len()).sum();
                own < cap / BREAK_SHARE && room_under_cap(&mut self.lying, parent, kind, cap)
            }
        }
    }

    fn retire_a_world(&mut self) {
        let flying = |id: u32| self.lying.iter().flat_map(|group| &group.pieces).any(|piece| in_world(piece.body, id));
        let Some(id) = self.worlds.iter().map(|place| place.id).find(|&id| !flying(id)).or_else(|| self.worlds.first().map(|place| place.id)) else { return };
        for group in self.lying.iter_mut().chain(&mut self.sparks) {
            for piece in group.pieces.extract_if(.., |piece| in_world(piece.body, id)) {
                self.gone.push(piece.entity);
                self.tints.free(piece.slot);
            }
        }
        self.worlds.retain(|place| place.id != id);
    }

    fn world_holding(&mut self, at: Vector, level: impl FnOnce(Vector) -> Vec<[[f32; 3]; 3]>) -> u32 {
        if let Some(place) = self.worlds.iter().rev().find(|place| <[f32; 3]>::from(at - place.centre).iter().all(|k| k.abs() <= REACH - ROOM)) {
            return place.id;
        }
        if self.worlds.len() >= WORLDS {
            self.retire_a_world();
        }
        self.serial += 1;
        self.worlds.push(Place { id: self.serial, centre: at, world: world_around(level(at)) });
        self.serial
    }

    fn random_spin(&mut self) -> Vector {
        let mut unit = || next_unit(&mut self.seed) * 2.0 - 1.0;
        Vector::new(unit(), unit(), unit()) * SPIN
    }

    fn random_rotation(&mut self) -> [f32; 4] {
        let mut unit = || next_unit(&mut self.seed) * TAU;
        Quat::from_euler(EulerRot::XYZ, unit(), unit(), unit()).to_array()
    }

    fn blast(&mut self, blast: &Blast, level: impl Fn(Vector) -> Vec<[[f32; 3]; 3]>) {
        let mut hits = Vec::new();
        for list in [&self.lying, &self.sparks] {
            for (g, group) in list.iter().enumerate() {
                for piece in group.pieces.iter().filter(|piece| (piece.place - blast.at).size() < blast.radius) {
                    hits.push((group.kind, g, piece.entity));
                }
            }
        }
        let up = Vector::new(0.0, 0.0, 1.0);
        for (kind, g, entity) in hits {
            let Some((age, piece)) = self.list_mut(kind).get(g).and_then(|group| Some((group.age, *group.pieces.iter().find(|piece| piece.entity == entity)?))) else { continue };
            let off = piece.place - blast.at;
            let distance = off.size();
            let away = if distance > 1e-3 { off / distance } else { up };
            let lift = away + blast.way + up;
            let share = 1.0 - distance / blast.radius;
            let change = lift / lift.size() * (blast.push * share);
            let spin = self.random_spin() * share;
            let body = match piece.body {
                Some((id, body)) => {
                    let Some(world) = world_mut(&mut self.worlds, id) else { continue };
                    let velocity = world.velocity(body).unwrap_or(Vector::ZERO) + change;
                    world.set_velocity(body, velocity);
                    world.set_spin(body, spin);
                    (id, body)
                }
                None => {
                    let id = self.world_holding(piece.place, &level);
                    let Some(world) = world_mut(&mut self.worlds, id) else { continue };
                    (id, add_piece(world, kind, &piece, change, spin))
                }
            };
            if let Some(held) = self.list_mut(kind).get_mut(g).and_then(|group| group.pieces.iter_mut().find(|held| held.entity == entity)) {
                (held.body, held.woke) = (Some(body), age);
            }
        }
    }

    fn advance(&mut self, seconds: f32) {
        for place in &mut self.worlds {
            place.world.step(seconds);
        }
        for group in self.lying.iter_mut().chain(&mut self.sparks) {
            group.age += seconds;
            for piece in &mut group.pieces {
                let Some((id, body)) = piece.body else { continue };
                let Some(world) = world_mut(&mut self.worlds, id) else {
                    piece.body = None;
                    continue;
                };
                if let Some((at, rotation)) = world.pose(body) {
                    (piece.place, piece.rotation) = (at, rotation);
                }
                piece.velocity = world.velocity(body).unwrap_or(Vector::ZERO);
                piece.stirred = true;
                if world.is_sleeping(body) || group.age - piece.woke > AWAKE_MOST {
                    world.remove_body(body);
                    piece.body = None;
                }
            }
        }
        for group in &mut self.sparks {
            for piece in group.pieces.extract_if(.., |piece| piece.body.is_none()) {
                self.gone.push(piece.entity);
                self.tints.free(piece.slot);
            }
        }
        let over = |group: &mut Group| group.age >= group.seconds || group.pieces.is_empty();
        let ended: Vec<Group> = self.lying.extract_if(.., over).chain(self.sparks.extract_if(.., over)).collect();
        self.end(ended);
        self.worlds.retain(|place| self.lying.iter().chain(&self.sparks).flat_map(|group| &group.pieces).any(|piece| in_world(piece.body, place.id)));
    }
}

#[derive(Resource, Default)]
struct Debris {
    map: u32,
    loose: Loose,
    triangles: Option<LevelTriangles>,
    meshes: FxHashMap<(PieceKind, [u32; 4]), Handle<Mesh>>,
    materials: FxHashMap<(AssetId<Image>, PieceKind), Handle<ExtendedMaterial<StandardMaterial, DebrisTint>>>,
    origin: Vec3,
    eye: Vec3,
}

impl Debris {
    fn clear(&mut self) {
        let lying = std::mem::take(&mut self.loose.lying);
        let sparks = std::mem::take(&mut self.loose.sparks);
        self.loose.end(lying.into_iter().chain(sparks));
        self.loose.worlds.clear();
        self.triangles = None;
        self.meshes.clear();
        self.materials.clear();
    }

    #[expect(clippy::too_many_arguments, reason = "the birth and the frame's assets it is made with")]
    fn add(
        &mut self,
        commands: &mut Commands,
        birth: &PieceBirth,
        sun: Vec4,
        cap: usize,
        origin: Vec3,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<ExtendedMaterial<StandardMaterial, DebrisTint>>,
    ) {
        let Self { loose, triangles, meshes: held_meshes, materials: held_materials, eye, .. } = self;
        let Some(triangles) = triangles.as_ref() else { return };
        if !loose.make_room(birth.parent, birth.kind, cap) {
            return;
        }
        let traits = birth.kind.traits();
        let slot = loose.tints.take();
        let world = loose.world_holding(birth.place, |centre| triangles.near(centre, REACH));
        let groups = loose.list_mut(birth.kind);
        let at = joined(groups, birth.parent, birth.kind).unwrap_or_else(|| {
            groups.push(Group { parent: birth.parent, kind: birth.kind, pieces: Vec::new(), age: 0.0, seconds: birth.seconds, ending: false });
            groups.len() - 1
        });
        let age = groups[at].age;
        let material = held_materials
            .entry((birth.image.id(), birth.kind))
            .or_insert_with(|| {
                materials.add(piece_material(birth.image.clone(), traits.alpha_mode))
            })
            .clone();
        let rotation = if traits.tumbles { loose.random_rotation() } else { [0.0, 0.0, 0.0, 1.0] };
        let spin = loose.random_spin();
        let mesh = held_meshes.entry((birth.kind, birth.uv.map(f32::to_bits))).or_insert_with(|| meshes.add((traits.mesh)(birth.uv))).clone();
        let Some(held) = world_mut(&mut loose.worlds, world) else {
            loose.tints.free(slot);
            return;
        };
        let mut piece = Piece {
            entity: Entity::PLACEHOLDER,
            body: None,
            place: birth.place,
            rotation,
            velocity: birth.velocity,
            half: birth.half,
            tint: birth.tint,
            sun,
            slot,
            woke: age,
            stirred: false,
        };
        piece.body = Some((world, add_piece(held, birth.kind, &piece, birth.velocity, spin)));
        let transform = match birth.kind {
            PieceKind::Flat | PieceKind::Lump | PieceKind::Chunk => piece_transform(&piece, birth.kind, origin),
            PieceKind::Spark => spark_transform(&piece, *eye, origin),
        };
        piece.entity = commands.spawn((Mesh3d(mesh), MeshMaterial3d(material), MeshTag::new(slot), transform, NotShadowCaster, DebrisPiece)).id();
        if let Some(group) = loose.list_mut(birth.kind).get_mut(at) {
            group.pieces.push(piece);
        }
    }
}

fn piece_cap(level: u8) -> usize {
    PIECES_PER_LEVEL * usize::from(level.min(10))
}

fn groups_to_drop(sizes: &[usize], joins: Option<usize>, cap: usize) -> Option<usize> {
    let mut total: usize = sizes.iter().sum();
    let mut dropped = 0;
    while total >= cap {
        if joins == Some(dropped) {
            return None;
        }
        total -= sizes.get(dropped)?;
        dropped += 1;
    }
    Some(dropped)
}

fn world_around(triangles: Vec<[[f32; 3]; 3]>) -> World {
    let mut world = World::with_threads(Vector::new(0.0, 0.0, -GRAVITY), 1);
    if !triangles.is_empty() {
        world.add_static_shape(&Shape::Mesh(triangles), Vector::new(0.0, 0.0, 0.0), [0.0, 0.0, 0.0, 1.0], Blocks::AllBodies).ok();
    }
    world
}

fn add_piece(world: &mut World, kind: PieceKind, piece: &Piece, velocity: Vector, spin: Vector) -> BodyId {
    let traits = kind.traits();
    let body = world.add_body(&BodyParams {
        shapes: vec![(traits.shape)(piece.half)],
        location: piece.place,
        rotation: piece.rotation,
        mass: 0.0,
        linear_damping: 0.1,
        angular_damping: 0.8,
        friction: traits.friction,
        restitution: traits.restitution,
        bounce: Bounce::Own,
        asleep: false,
        stay_upright: false,
        allow_yaw: false,
        inertia: p2_physics::Inertia::Shape,
        com_offset: Vector::ZERO,
    });
    world.set_velocity(body, velocity);
    world.set_spin(body, spin);
    world.set_contacts(body, Contacts::LevelOnly);
    let [speed, turn, seconds] = SLEEP;
    world.set_sleep(body, speed, turn, seconds);
    body
}

fn quad([u0, v0, u1, v1]: [f32; 4]) -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[-1.0, 0.0, -1.0], [1.0, 0.0, -1.0], [1.0, 0.0, 1.0], [-1.0, 0.0, 1.0]]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 4]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
    mesh.insert_indices(Indices::U16(vec![0, 2, 1, 0, 3, 2]));
    mesh
}

fn crossed_quads(uv: [f32; 4]) -> Mesh {
    let mut mesh = quad(uv);
    let turned = [Quat::from_rotation_x(TAU / 4.0), Quat::from_rotation_z(TAU / 4.0)];
    for turn in turned {
        mesh.merge(&quad(uv).rotated_by(turn)).ok();
    }
    mesh
}

fn chunk_height(half: f32) -> f32 {
    (half * CHUNK_FLAT).max(CHUNK_THICKNESS)
}

fn chunk([shape, ..]: [f32; 4]) -> Mesh {
    let mut seed = 0x2545_f491 ^ shape.to_bits();
    let mut unit = || next_unit(&mut seed);
    let mut ring = |height: f32, width: f32| -> Vec<Vec3> {
        (0..CHUNK_SIDES)
            .map(|side| {
                let turn = (side as f32 + 0.6 * unit()) / CHUNK_SIDES as f32 * TAU;
                let reach = width * (0.7 + 0.3 * unit());
                Vec3::new(turn.cos() * reach, height * (0.8 + 0.4 * unit()), turn.sin() * reach)
            })
            .collect()
    };
    let upper = ring(0.3, 0.7);
    let lower = ring(-0.2, 1.0);
    let top = Vec3::new(0.3 * unit() - 0.15, CHUNK_TOP, 0.3 * unit() - 0.15);
    let bottom = Vec3::new(0.0, -CHUNK_BOTTOM, 0.0);
    let (mut positions, mut normals, mut colours) = (Vec::new(), Vec::new(), Vec::new());
    for side in 0..CHUNK_SIDES {
        let next = (side + 1) % CHUNK_SIDES;
        let faces = [[top, upper[next], upper[side]], [upper[side], upper[next], lower[next]], [upper[side], lower[next], lower[side]], [bottom, lower[side], lower[next]]];
        for [a, b, c] in faces {
            let [b, c] = if (b - a).cross(c - a).dot(a + b + c) < 0.0 { [c, b] } else { [b, c] };
            let roll = unit();
            let shade = 0.85 + 0.15 * unit();
            let colour = if roll < FLECK_SHARE { FLECKS[((roll / FLECK_SHARE * 4.0) as usize).min(3)] } else { [shade, shade, shade, 1.0] };
            positions.extend([a, b, c].map(|v| v.to_array()));
            normals.extend([(b - a).cross(c - a).normalize_or_zero().to_array(); 3]);
            colours.extend([colour; 3]);
        }
    }
    let count = positions.len();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0_f32, 0.0]; count]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colours);
    mesh.insert_indices(Indices::U16((0..count as u16).collect()));
    mesh
}

fn piece_transform(piece: &Piece, kind: PieceKind, origin: Vec3) -> Transform {
    let high = match kind {
        PieceKind::Lump => piece.half,
        PieceKind::Chunk => chunk_height(piece.half) / CHUNK_BOTTOM,
        PieceKind::Flat | PieceKind::Spark => 1.0,
    };
    let scale = Vec3::new(piece.half, piece.half, high);
    let place = Vec3::from_array(piece.place.into());
    let mut at = unreal_to_bevy(Mat4::from_scale_rotation_translation(scale, Quat::from_array(piece.rotation).normalize(), place));
    at.translation += origin;
    at
}

fn spark_transform(piece: &Piece, eye: Vec3, origin: Vec3) -> Transform {
    let place = Vec3::from(to_bevy(piece.place));
    let velocity = Vec3::from(to_bevy(piece.velocity));
    let speed = velocity.length();
    let along = if speed > 1.0 { velocity / speed } else { Vec3::Y };
    let side = along.cross(eye - place).normalize_or(along.any_orthonormal_vector());
    let reach = piece.half * (STREAK * (speed / STREAK_SPEED).min(1.0)).max(1.0);
    Transform { translation: place + origin, rotation: Quat::from_mat3(&Mat3::from_cols(side, along.cross(side), along)), scale: Vec3::new(piece.half, 1.0, reach) }
}

fn spark_color(tint: Vec3, age: f32) -> Color {
    let late = ((age - 0.5) * 2.0).clamp(0.0, 1.0);
    let fade = 1.0 - late * late * (3.0 - 2.0 * late);
    let [r, g, b] = (tint.map(p2_math::display_to_linear) * Vec3::ONE.lerp(EMBER, age.clamp(0.0, 1.0)) * fade).to_array();
    Color::linear_rgb(r, g, b)
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn start_pieces(
    mut commands: Commands,
    settings: Res<Settings>,
    drawn: Option<Res<DrawnParticles>>,
    level: Option<Res<LevelCollision>>,
    facts: Res<FrameFacts>,
    mut births: ResMut<PieceBirths>,
    mut debris: ResMut<Debris>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ExtendedMaterial<StandardMaterial, DebrisTint>>>,
) {
    let setting = settings.modern_level(ModernLevel::GpuParticles);
    let map = drawn.as_deref().map_or(0, |drawn| drawn.level);
    let debris = &mut *debris;
    if map != debris.map {
        debris.clear();
        debris.map = map;
    }
    let born = std::mem::take(&mut births.0);
    let mut suns = std::mem::take(&mut births.1).into_iter().peekable();
    if let Some(drawn) = drawn.as_deref() {
        debris.eye = drawn.eye;
    }
    if let Some(collision) = level.as_deref().and_then(|level| level.0.clone()) {
        if debris.triangles.as_ref().is_none_or(|held| !held.holds(&collision)) {
            debris.triangles = Some(LevelTriangles::new(collision));
        }
        let cap = piece_cap(setting);
        for (at, birth) in born.iter().enumerate() {
            let sun = suns.next_if(|&(index, _)| index == at).map_or(Vec4::ZERO, |(_, sun)| sun);
            debris.add(&mut commands, birth, sun, cap, facts.origin, &mut meshes, &mut materials);
        }
        if let Some(triangles) = debris.triangles.as_ref() {
            for blast in drawn.as_deref().map_or(&[][..], |drawn| &drawn.blasts) {
                debris.loose.blast(blast, |centre| triangles.near(centre, REACH));
            }
        }
    }
    for entity in debris.loose.gone.drain(..) {
        commands.entity(entity).despawn();
    }
}

fn move_pieces(
    mut commands: Commands,
    time: Res<Time>,
    facts: Res<FrameFacts>,
    mut debris: ResMut<Debris>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut placed: Query<&mut Transform, With<DebrisPiece>>,
) {
    let seconds = facts.capped_step(time.delta_secs(), FRAME_MOST);
    let debris = &mut *debris;
    let shifted = std::mem::replace(&mut debris.origin, facts.origin) != facts.origin;
    debris.loose.advance(seconds);
    for entity in debris.loose.gone.drain(..) {
        commands.entity(entity).despawn();
    }
    let mut place = |entity: Entity, at: Transform| {
        if let Ok(mut transform) = placed.get_mut(entity)
            && *transform != at
        {
            *transform = at;
        }
    };
    let Loose { lying, sparks, tints, .. } = &mut debris.loose;
    for group in lying.iter_mut() {
        let left = group.seconds - group.age;
        let alpha = if left < FADE { (left / FADE).max(0.0) } else { 1.0 };
        let sinking = group.kind == PieceKind::Chunk && alpha < 1.0;
        for piece in &mut group.pieces {
            if std::mem::take(&mut piece.stirred) || shifted || sinking {
                let mut at = piece_transform(piece, group.kind, facts.origin);
                if sinking {
                    at.translation.y -= (1.0 - alpha) * 2.0 * chunk_height(piece.half);
                }
                place(piece.entity, at);
            }
            tints.set(piece.slot, [Color::srgb(piece.tint.x, piece.tint.y, piece.tint.z).with_alpha(alpha).to_linear().to_f32_array(), piece.sun.to_array()]);
        }
    }
    for group in sparks.iter() {
        let age = group.age / group.seconds.max(1e-3);
        for piece in &group.pieces {
            place(piece.entity, spark_transform(piece, debris.eye, facts.origin));
            tints.set(piece.slot, [spark_color(piece.tint, age).to_linear().to_f32_array(), piece.sun.to_array()]);
        }
    }
    tints.upload(&mut buffers);
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/effects/debris.rs"]
mod tests;
