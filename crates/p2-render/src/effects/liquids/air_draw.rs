use std::cmp::Reverse;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{Asset, Assets, Handle, RenderAssetUsages, uuid_handle};
use bevy::camera::visibility::{NoFrustumCulling, Visibility};
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::message::MessageWriter;
use bevy::ecs::prelude::{Commands, Component, Query, Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::schedule::common_conditions::resource_exists;
use bevy::ecs::system::{Local, SystemParam};
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::math::{Vec3, Vec4};
use bevy::mesh::{Indices, Mesh, Mesh3d, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology, VertexFormat};
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin, MeshMaterial3d};
use bevy::reflect::TypePath;
use bevy::render::RenderApp;
use bevy::render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::{Shader, ShaderRef};
use bevy::time::Time;
use bevy::transform::TransformSystems;
use bevy::transform::components::Transform;
use p2_bevy_assets::to_bevy;
use p2_host::settings::{ModernLevel, Settings};
use p2_host::frame_times::{FrameTimes, MeshWrite, mesh_written};
use p2_math::Vector;
use p2_handoff::FluidType;
use rustc_hash::{FxHashMap, FxHashSet};

use super::{LiquidLanding, LiquidMovers, LiquidTextures};
use super::drips::{Drips, drip};
use super::drops::{Carrier, Drop, Drops, MOST_AGE, drop_cap, due};
use super::spurt::{Nozzle, Spurt, chain_records, parcel_rate, splash, spurt};
use super::stream_ribbon::{StreamDraw, TRICKLE, cut_at_hit, gush, paste, ring_vertices, stream_arc};
use crate::lighting::bsp_light::FrameLights;
use crate::effects::debris::{PieceBirth, PieceBirths, PieceKind};
use crate::world::frame_facts::FrameFacts;
use crate::lighting::glow_lights::GlowLights;
use crate::lighting::lamps::{LampReadsBound, LampReads, follow_lamp_reads};
use crate::world::level_collision::LevelCollision;
use crate::effects::particle_draw::light::{ActorLight, ParticleLights};
use crate::effects::particle_draw::sprites::{grid_capacity, sprite_grid, reserve_records};
use crate::effects::particle_draw::{ParticleDrawSystems, draw_particles};
use crate::effects::particle_frame::{DrawnActor, DrawnParticles, Liquid, LiquidRole, Pour};
use crate::effects::particle_material::PARTICLE_LAMPS;
use crate::modern::modern_level;
use crate::gpu::shaders::{add_libraries, add_shaders, stage_defs};

const RIBBON_FILE: &str = "liquid_ribbon.wesl";
const DROPS_FILE: &str = "liquid_drops.wesl";
const RIBBON_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(RIBBON_FILE);
const DROPS_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(DROPS_FILE);
const AIR_DROPS: Handle<ShaderBuffer> = uuid_handle!("e5a1c3d7-2b94-4f60-8d1e-7c3f95a0b2e8");
/// Must match `DropRecord` in `liquid_drops.wesl`; the first record is a header with the count as a float in word 3.
pub(super) const DROP_WORDS: usize = 16;
const SHEET_LEAST_SPEED: f32 = 1e-3;
const SHUTTER: f32 = 1.0 / 60.0;
const SPRITE_RADIUS: f32 = 0.2;
const SPRITE_RADII: [f32; 2] = [0.06, 0.25];
const OTHER_SPRITE_RADII: [f32; 2] = [0.12, 1.2];
const SPRITE_AGE: f32 = 1.0;
const AIMED_SECONDS: f32 = 0.6;
const AIMED_POINTS: usize = 16;
const ATTRIBUTE_AXIS: MeshVertexAttribute = MeshVertexAttribute::new("LiquidAxis", 0x6c69_7175_6964_6178, VertexFormat::Float32x4);
const RETCH_GAP: f32 = 0.3;
const FIRE_RUN: f32 = 900.0;
const CHUNKS: f32 = 4.0;
const CHUNK_HALF: [f32; 2] = [1.4, 2.4];
const CHUNK_SPREAD: f32 = 40.0;
const CHUNK_SECONDS: f32 = 12.0;
const CHUNK_SHAPES: f32 = 4.0;
const CHUNK_COLORS: [Vec3; 4] = [Vec3::new(0.86, 0.8, 0.6), Vec3::new(0.9, 0.58, 0.25), Vec3::new(0.55, 0.38, 0.2), Vec3::new(0.62, 0.64, 0.3)];

impl crate::gpu::records::RecordSource for AirLiquids {
    const BUFFER: Handle<ShaderBuffer> = AIR_DROPS;

    fn bytes(&self) -> &[u8] {
        if self.beads.len() <= 1 { &[] } else { bytemuck::cast_slice(&self.beads) }
    }
}

pub(crate) struct AirLiquidsPlugin;

impl Plugin for AirLiquidsPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_libraries(app);
        add_shaders(app, [RIBBON_FILE, DROPS_FILE]);
        crate::gpu::records::install_record_stream::<AirLiquids>(app);
        let drops = ShaderBuffer::with_size(size_of::<[u32; DROP_WORDS]>() as u64, RenderAssetUsages::RENDER_WORLD);
        if let Err(error) = app.world_mut().resource_mut::<Assets<ShaderBuffer>>().insert(AIR_DROPS.id(), drops) {
            bevy::log::error!("liquid drop buffer: {error}");
        }
        app.add_plugins(MaterialPlugin::<LiquidAirMaterial>::default());
        follow_lamp_reads::<LiquidAirMaterial>(app);
        app.add_systems(PostUpdate, prepare_air_layouts.before(bevy::asset::AssetEventSystems));
        app.init_resource::<AirLiquids>().add_systems(
            PostUpdate,
            (follow_air_lights.run_if(resource_exists::<FrameLights>).run_if(resource_exists::<GlowLights>), fly_liquids)
                .chain()
                .after(draw_particles)
                .before(TransformSystems::Propagate)
                .in_set(ParticleDrawSystems),
        );
    }
}

#[derive(Component, Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum AirPass {
    Ribbon,
    Drops,
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
#[bind_group_data(AirPass)]
pub(crate) struct LiquidAirMaterial {
    #[texture(11)]
    #[sampler(12)]
    puke_pour: Option<Handle<Image>>,
    #[texture(13)]
    #[sampler(14)]
    puke_splat: Option<Handle<Image>>,
    #[storage(15, read_only)]
    drops: Handle<ShaderBuffer>,
    #[storage(137, read_only)]
    lamp_lists: Handle<ShaderBuffer>,
    #[storage(138, read_only)]
    lamp_states: Handle<ShaderBuffer>,
    #[texture(142)]
    #[sampler(143)]
    lamp_atlas: Option<Handle<Image>>,
    pass: AirPass,
}

impl LampReadsBound for LiquidAirMaterial {
    fn lamp_reads(&self) -> LampReads {
        LampReads { lists: self.lamp_lists.clone(), states: self.lamp_states.clone(), atlas: self.lamp_atlas.clone() }
    }

    fn bind_lamp_reads(&mut self, reads: &LampReads) {
        (self.lamp_lists, self.lamp_states, self.lamp_atlas) = (reads.lists.clone(), reads.states.clone(), reads.atlas.clone());
    }
}

impl From<&LiquidAirMaterial> for AirPass {
    fn from(material: &LiquidAirMaterial) -> Self {
        material.pass
    }
}

impl Material for LiquidAirMaterial {
    fn vertex_shader() -> ShaderRef {
        ShaderRef::Handle(DROPS_SHADER)
    }

    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(DROPS_SHADER)
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        let grid = [Mesh::ATTRIBUTE_POSITION.at_shader_location(0)];
        let vertices = [
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            Mesh::ATTRIBUTE_TANGENT.at_shader_location(3),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(4),
            ATTRIBUTE_AXIS.at_shader_location(5),
        ];
        let attributes: &[_] = if key.bind_group_data == AirPass::Drops { &grid } else { &vertices };
        descriptor.vertex.buffers = vec![layout.0.get_layout(attributes)?];
        stage_defs(descriptor, PARTICLE_LAMPS.into());
        if key.bind_group_data == AirPass::Ribbon {
            descriptor.vertex.shader = RIBBON_SHADER;
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader = RIBBON_SHADER;
            }
        }
        Ok(())
    }
}

/// Must match the `SHAPE_*` constants of `liquid_look.wesl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Ribbon,
    Fall,
    Tube,
    Sheet,
    Bloom,
    Segment,
}

impl Shape {
    pub(crate) fn look(self, radius: f32, kind: FluidType, extra: f32) -> [f32; 4] {
        [radius, f32::from(kind as u8), f32::from(self as u8), extra]
    }
}

/// Must match `AirIn` in `liquid_look.wesl`.
#[derive(Default)]
pub(crate) struct AirMesh {
    centers: Vec<[f32; 3]>,
    pub(super) ways: Vec<[f32; 3]>,
    corners: Vec<[f32; 2]>,
    lights: Vec<[f32; 4]>,
    pub(super) looks: Vec<[f32; 4]>,
    axes: Vec<[f32; 4]>,
    pub(crate) indices: Vec<u32>,
}

impl AirMesh {
    pub(crate) fn vertex_count(&self) -> u32 {
        self.centers.len() as u32
    }

    pub(crate) fn vertex(&mut self, center: Vec3, way: Vec3, corner: [f32; 2], light: Vec4, look: [f32; 4], axis: Vec4) {
        self.centers.push(center.to_array());
        self.ways.push(way.to_array());
        self.corners.push(corner);
        self.lights.push(light.to_array());
        self.looks.push(look);
        self.axes.push(axis.to_array());
    }

    fn into_mesh(self) -> Option<Mesh> {
        (!self.indices.is_empty()).then(|| {
            Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
                .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.centers)
                .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.ways)
                .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.corners)
                .with_inserted_attribute(Mesh::ATTRIBUTE_TANGENT, self.lights)
                .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.looks)
                .with_inserted_attribute(ATTRIBUTE_AXIS, self.axes)
                .with_inserted_indices(Indices::U32(self.indices))
        })
    }
}

pub(super) fn bead_of(drop: &Drop, light: Vec3) -> [u32; DROP_WORDS] {
    let Some(sheet) = drop.sheet else {
        let seed = (drop.radius * 7919.0 * 0.618_034).fract();
        return drop_record(drop.at, drop.velocity * SHUTTER, light, Shape::Fall.look(drop.radius, drop.kind, 0.0), seed, drop.age, drop.life);
    };
    let way = sheet.aim * drop.velocity.length().max(SHEET_LEAST_SPEED);
    drop_record(drop.at, way, light, sheet.shape.look(sheet.length, drop.kind, sheet.width), sheet.seed, drop.age, drop.life)
}

pub(super) fn drop_record(center: Vec3, way: Vec3, light: Vec3, look: [f32; 4], seed: f32, age: f32, life: f32) -> [u32; DROP_WORDS] {
    let mut record = [0; DROP_WORDS];
    record[0..3].copy_from_slice(&center.to_array().map(f32::to_bits));
    record[3] = life.to_bits();
    record[4..7].copy_from_slice(&way.to_array().map(f32::to_bits));
    record[7] = seed.to_bits();
    record[8..11].copy_from_slice(&light.to_array().map(f32::to_bits));
    record[11] = age.to_bits();
    record[12..16].copy_from_slice(&look.map(f32::to_bits));
    record
}

struct Source {
    light: ActorLight,
    shown: Vec3,
    spurt: Spurt,
    chunks_owed: f32,
    retch: f32,
    poured: f32,
    lit: Option<f32>,
}

impl Default for Source {
    fn default() -> Self {
        Self { light: ActorLight::default(), shown: Vec3::ONE, spurt: Spurt::default(), chunks_owed: 0.0, retch: 0.0, poured: 0.0, lit: None }
    }
}

#[derive(Resource, Default)]
pub(super) struct AirLiquids {
    pub(super) drops: Drops,
    pub(super) drips: Drips,
    sources: FxHashMap<u64, Source>,
    level: u32,
    clock: f32,
    bodies: Vec<(Vec3, f32)>,
    beads: Vec<[u32; DROP_WORDS]>,
}

impl AirLiquids {
    pub(super) fn light_drops_of(&mut self, source: u64) {
        self.sources.entry(source).or_default();
    }
}

fn pour_of(actor: &DrawnActor) -> Option<(Liquid, Pour)> {
    let liquid = actor.liquid?;
    let pour = liquid.pour.filter(|_| liquid.role == LiquidRole::Stream)?;
    Some((liquid, pour))
}

fn follow_air_lights(settings: Option<Res<Settings>>, drawn: Option<Res<DrawnParticles>>, lights: ParticleLights, mut air: ResMut<AirLiquids>, mut live: Local<FxHashSet<u64>>) {
    let Some(drawn) = drawn else { return };
    let glow = lights.wanted(settings.as_deref());
    for actor in &drawn.actors {
        let id = actor.parent.to_bits();
        let splash = actor.liquid.is_some_and(|liquid| liquid.role == LiquidRole::Splash);
        if pour_of(actor).is_none() && !splash && !air.sources.contains_key(&id) {
            continue;
        }
        let source = air.sources.entry(id).or_default();
        lights.follow(&mut source.light, actor, glow);
        source.shown = if glow.is_some() { source.light.header()[0] } else { Vec3::ONE };
    }
    if air.sources.is_empty() {
        return;
    }
    live.clear();
    live.extend(drawn.actors.iter().map(|actor| actor.parent.to_bits()).chain(air.drops.list.iter().map(|drop| drop.source)));
    air.sources.retain(|id, _| live.contains(id));
}

#[derive(SystemParam)]
struct AirInputs<'w> {
    settings: Option<Res<'w, Settings>>,
    time: Res<'w, Time>,
    facts: Res<'w, FrameFacts>,
    drawn: Option<Res<'w, DrawnParticles>>,
    collision: Option<Res<'w, LevelCollision>>,
    movers: Option<Res<'w, LiquidMovers>>,
}

#[derive(SystemParam)]
struct AirAssets<'w, 's> {
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<LiquidAirMaterial>>,
    buffers: ResMut<'w, Assets<ShaderBuffer>>,
    textures: Res<'w, LiquidTextures>,
    drawn: Query<'w, 's, (&'static mut Visibility, &'static Mesh3d, &'static MeshMaterial3d<LiquidAirMaterial>, &'static mut Transform, &'static AirPass)>,
}

struct Pouring<'a> {
    actor: &'a DrawnActor,
    liquid: Liquid,
    pour: Pour,
    origin: Vec3,
    seconds: f32,
    cap: usize,
}

fn fly_liquids(
    mut commands: Commands,
    inputs: AirInputs,
    mut air: ResMut<AirLiquids>,
    mut assets: AirAssets,
    mut landings: MessageWriter<LiquidLanding>,
    births: Option<ResMut<PieceBirths>>,
    mut times: Option<ResMut<FrameTimes>>,
) {
    let air_span = times.as_deref_mut().map(|times| times.span("liquids: air"));
    let level = modern_level(inputs.settings.as_deref(), ModernLevel::Liquids);
    let air = &mut *air;
    let Some(drawn) = inputs.drawn.as_deref().filter(|_| level > 0 && inputs.facts.in_play) else {
        air.drops.list.clear();
        air.beads.clear();
        air.drips = Drips::default();
        show_mesh(&mut assets, &mut commands, AirPass::Ribbon, AirMesh::default());
        show_drops(&mut assets, &mut commands, &mut [[0; DROP_WORDS]]);
        return;
    };
    if air.level != drawn.level {
        (air.level, air.drops, air.drips) = (drawn.level, Drops::default(), Drips::default());
        air.sources.clear();
    }
    let seconds = if inputs.facts.paused { 0.0 } else { inputs.time.delta_secs().min(0.1) };
    air.clock += seconds;
    let (cap, origin) = (drop_cap(level), inputs.facts.origin);
    let level_collision = inputs.collision.as_deref().and_then(|collision| collision.0.as_deref());
    let hit = |from: Vec3, to: Vec3| {
        let unreal = |at: Vec3| Vector::from(to_bevy(at - origin));
        let hit = level_collision?.surface_hit(unreal(from), unreal(to))?;
        Some((Vec3::from(to_bevy(hit.location)) + origin, Vec3::from(to_bevy(hit.normal)).normalize_or_zero()))
    };
    let mut ribbons = AirMesh::default();
    let mut chunks = Vec::new();
    for source in air.sources.values_mut() {
        source.spurt.nozzle = None;
    }
    let rate = parcel_rate(level);
    for actor in &drawn.actors {
        let Some((liquid, pour)) = pour_of(actor).filter(|(_, pour)| pour.flowing) else { continue };
        let pouring = Pouring { actor, liquid, pour, origin, seconds, cap };
        if liquid.kind == FluidType::Blood {
            spurt_feeder(air, &pouring, rate);
        } else if actor.drawn {
            pour_feeder(air, &pouring, &hit, &mut ribbons, &mut chunks);
        }
    }
    drip(air, drawn, origin, seconds, cap, &hit);
    if let Some(mut births) = births.filter(|_| modern_level(inputs.settings.as_deref(), ModernLevel::GpuParticles) > 0) {
        births.0.append(&mut chunks);
    }
    show_mesh(&mut assets, &mut commands, AirPass::Ribbon, ribbons);
    drop(air_span);
    let step_span = times.as_deref_mut().map(|times| times.span("liquids: drop step"));
    air.bodies.clear();
    air.bodies.extend(inputs.movers.iter().flat_map(|movers| &movers.0).filter(|mover| mover.seen).map(|mover| (Vec3::from(to_bevy(mover.at)) + origin, mover.radius)));
    let mut landed = Vec::new();
    air.drops.step(seconds, hit, &air.bodies, &mut landed);
    landings.write_batch(landed);
    for down in std::mem::take(&mut air.drops.splashdowns) {
        let left = match air.sources.get_mut(&down.source) {
            Some(source) => splash(&mut source.spurt, &mut air.drops, &down, cap),
            None => down.volume,
        };
        if left > 0.0 {
            landings.write(LiquidLanding { at: down.at, normal: down.normal, kind: down.kind, volume: left, velocity: down.velocity });
        }
    }
    drop(step_span);
    let _span = times.as_deref_mut().map(|times| times.span("liquids: drop records"));
    let mut beads = std::mem::take(&mut air.beads);
    beads.clear();
    beads.push([0; DROP_WORDS]);
    let light = |source: u64| air.sources.get(&source).map_or(Vec3::ONE, |source| source.shown);
    beads.extend(air.drops.list.iter().filter(|drop| drop.link.is_none() && drop.carrier == Carrier::Shown).map(|drop| bead_of(drop, light(drop.source))));
    chain_records(&air.drops.list, light, |source| air.sources.get(&source).and_then(|source| source.spurt.nozzle), &mut beads);
    for actor in drawn.actors.iter().filter(|actor| actor.drawn) {
        script_drops(actor, origin, seconds, &air.sources, &mut beads);
    }
    drops_back_to_front(&mut beads[1..], Vec3::from(to_bevy(drawn.eye)) + origin);
    show_drops(&mut assets, &mut commands, &mut beads);
    air.beads = beads;
}

// The drops draw blended without depth, so a tube's near side must come after its far side.
fn drops_back_to_front(records: &mut [[u32; DROP_WORDS]], eye: Vec3) {
    let far = |record: &[u32; DROP_WORDS]| {
        let words = record.map(f32::from_bits);
        let reach = if words[14] == f32::from(Shape::Segment as u8) { 0.5 } else { 0.0 };
        (Vec3::from_slice(&words[0..3]) + Vec3::from_slice(&words[4..7]) * reach).distance_squared(eye)
    };
    records.sort_by_cached_key(|record| {
        let bits = far(record).to_bits() as i32;
        Reverse(bits ^ (((bits >> 31) as u32) >> 1) as i32)
    });
}

fn spurt_feeder(air: &mut AirLiquids, pouring: &Pouring, rate: f32) {
    let Pouring { actor, liquid, pour, origin, seconds, cap } = *pouring;
    let id = actor.parent.to_bits();
    let nozzle = Nozzle {
        source: id,
        kind: liquid.kind,
        from: Vec3::from(to_bevy(pour.from)) + origin,
        velocity: pour.velocity.map(|end| Vec3::from(to_bevy(end))),
        gravity: pour.acceleration.size(),
        clock: air.clock,
    };
    spurt(&mut air.sources.entry(id).or_default().spurt, &mut air.drops, &nozzle, rate, seconds, cap);
}

fn pour_feeder(air: &mut AirLiquids, pouring: &Pouring, hit: &impl Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)>, ribbons: &mut AirMesh, chunks: &mut Vec<PieceBirth>) {
    let Pouring { actor, liquid, pour, origin, seconds, .. } = *pouring;
    let id = actor.parent.to_bits();
    let source = air.sources.entry(id).or_default();
    let from = Vec3::from(to_bevy(pour.from)) + origin;
    let velocity = pour.velocity.map(|end| Vec3::from(to_bevy(end)));
    let gravity = Vec3::from(to_bevy(pour.acceleration));
    let strip = actor.emitters.iter().find(|emitter| !emitter.strip.is_empty());
    let points: Vec<Vec3> = match strip {
        Some(emitter) => emitter.strip.iter().map(|point| Vec3::from(to_bevy(point.location)) + origin).collect(),
        None => aimed(from, (velocity[0] + velocity[1]) * 0.5, gravity, hit),
    };
    if air.clock - source.poured > RETCH_GAP {
        source.retch = air.clock;
    }
    source.poured = air.clock;
    let retch = air.clock - source.retch;
    let rings = stream_arc(&cut_at_hit(from, &points, hit));
    let speed = (velocity[0] + velocity[1]).length() * 0.5;
    source.lit = liquid.burning.then(|| source.lit.unwrap_or(air.clock));
    let burn_reach = source.lit.map(|lit| (air.clock - lit) * FIRE_RUN);
    let stream = StreamDraw { kind: liquid.kind, burn_reach, light: source.shown, retch, speed, fall: (-gravity.y).max(0.0) };
    ring_vertices(&rings, &stream, ribbons);
    if paste(liquid.kind) {
        let surge = (gush(liquid.kind, retch) - TRICKLE) / (1.0 - TRICKLE);
        for _ in 0..due(&mut source.chunks_owed, CHUNKS * surge, seconds) {
            let [along, x, y, z, size, shape, colour] = [(); 7].map(|()| air.drops.unit());
            let spread = (Vec3::new(x, y, z) - 0.5) * (2.0 * CHUNK_SPREAD);
            chunks.push(PieceBirth {
                kind: PieceKind::Chunk,
                place: Vector::from(to_bevy(from - origin)),
                velocity: Vector::from(to_bevy(velocity[0].lerp(velocity[1], along) + spread)),
                half: CHUNK_HALF[0] + (CHUNK_HALF[1] - CHUNK_HALF[0]) * size,
                uv: [(shape * CHUNK_SHAPES).floor(), 0.0, 0.0, 0.0],
                image: Handle::default(),
                tint: CHUNK_COLORS[((colour * CHUNK_COLORS.len() as f32) as usize).min(CHUNK_COLORS.len() - 1)] * source.shown,
                parent: actor.parent,
                seconds: CHUNK_SECONDS,
            });
        }
    }
}

fn aimed(from: Vec3, velocity: Vec3, gravity: Vec3, hit: &impl Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)>) -> Vec<Vec3> {
    let mut points = vec![from];
    for step in 1..=AIMED_POINTS {
        let time = AIMED_SECONDS * step as f32 / AIMED_POINTS as f32;
        let next = from + velocity * time + gravity * (0.5 * time * time);
        let last = points[points.len() - 1];
        if let Some((at, _)) = hit(last, next) {
            points.push(at);
            break;
        }
        points.push(next);
    }
    points
}

fn script_drops(actor: &DrawnActor, origin: Vec3, seconds: f32, sources: &FxHashMap<u64, Source>, beads: &mut Vec<[u32; DROP_WORDS]>) {
    let Some(liquid) = actor.liquid else { return };
    let emitters = match liquid.role {
        LiquidRole::Splash => &actor.emitters[..actor.emitters.len().min(1)],
        LiquidRole::Stream if !matches!(liquid.kind, FluidType::Gas | FluidType::Napalm) => actor.emitters.get(1..).unwrap_or_default(),
        _ => return,
    };
    let light = sources.get(&actor.parent.to_bits()).map_or(Vec3::ONE, |source| source.shown);
    for sprite in emitters.iter().flat_map(|emitter| &emitter.sprites) {
        let at = Vec3::from(to_bevy(sprite.location));
        let moved = if seconds > 0.0 { (at - Vec3::from(to_bevy(sprite.previous))) * (SHUTTER / seconds) } else { Vec3::ZERO };
        let [least, most] = if liquid.kind == FluidType::Blood { SPRITE_RADII } else { OTHER_SPRITE_RADII };
        let radius = (sprite.size[0] * SPRITE_RADIUS).clamp(least, most);
        let seed = (sprite.serial as f32 * 0.618_034).fract();
        beads.push(drop_record(at + origin, moved, light, Shape::Fall.look(radius, liquid.kind, 0.0), seed, SPRITE_AGE, MOST_AGE));
    }
}

fn show_mesh(assets: &mut AirAssets, commands: &mut Commands, pass: AirPass, mesh: AirMesh) {
    let built = mesh.into_mesh();
    let Some((mut visibility, shown, material, ..)) = assets.drawn.iter_mut().find(|(.., drawn)| **drawn == pass) else {
        if let Some(built) = built {
            let material = air_material(&mut assets.materials, &assets.textures, pass);
            commands.spawn((Mesh3d(assets.meshes.add(built)), MeshMaterial3d(material), Transform::IDENTITY, NoFrustumCulling, pass));
        }
        return;
    };
    let Some(built) = built else {
        visibility.set_if_neq(Visibility::Hidden);
        return;
    };
    visibility.set_if_neq(Visibility::Inherited);
    if let Err(error) = assets.meshes.insert(shown.0.id(), built) {
        bevy::log::error!("liquid mesh: {error}");
    }
    mesh_written(MeshWrite::AirLiquid);
    follow_textures(&mut assets.materials, &assets.textures, &material.0);
}

fn show_drops(assets: &mut AirAssets, commands: &mut Commands, records: &mut [[u32; DROP_WORDS]]) {
    let [header, drops @ ..] = records else { return };
    let centre = |record: &[u32; DROP_WORDS]| Vec3::new(f32::from_bits(record[0]), f32::from_bits(record[1]), f32::from_bits(record[2]));
    let bounds = drops.iter().map(centre).fold(None, |bounds: Option<(Vec3, Vec3)>, at| Some(bounds.map_or((at, at), |(min, max)| (min.min(at), max.max(at)))));
    let count = drops.len();
    let found = assets.drawn.iter_mut().find(|(.., drawn)| **drawn == AirPass::Drops);
    let Some((min, max)) = bounds else {
        if let Some((mut visibility, ..)) = found {
            visibility.set_if_neq(Visibility::Hidden);
        }
        return;
    };
    header[3] = (count as f32).to_bits();
    reserve_records(&mut assets.buffers, &AIR_DROPS, records);
    let place = Transform::from_translation((min + max) / 2.0);
    let Some((mut visibility, shown, material, mut transform, _)) = found else {
        let material = air_material(&mut assets.materials, &assets.textures, AirPass::Drops);
        commands.spawn((Mesh3d(assets.meshes.add(sprite_grid(grid_capacity(0, count)))), MeshMaterial3d(material), place, NoFrustumCulling, AirPass::Drops));
        mesh_written(MeshWrite::AirLiquid);
        return;
    };
    visibility.set_if_neq(Visibility::Inherited);
    transform.set_if_neq(place);
    let quads = assets.meshes.get(&shown.0).map_or(0, |grid| grid.count_vertices() as u32 / 4);
    if grid_capacity(quads, count) != quads
        && let Some(mut grid) = assets.meshes.get_mut(&shown.0)
    {
        *grid = sprite_grid(grid_capacity(quads, count));
        mesh_written(MeshWrite::AirLiquid);
    }
    follow_textures(&mut assets.materials, &assets.textures, &material.0);
}

fn prepare_air_layouts(
    mut commands: Commands,
    hold: Option<Res<crate::gpu::compiling::LoadHold>>,
    mut proxies: Local<crate::gpu::compiling::LoadProxies>,
    textures: Res<LiquidTextures>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<LiquidAirMaterial>>,
) {
    if proxies.needed(&mut commands, hold.is_some_and(|hold| hold.0)) {
        proxies.add(&mut commands, &mut meshes, sprite_grid(1), air_material(&mut materials, &textures, AirPass::Drops));
        let mut ribbon = AirMesh::default();
        ribbon.vertex(Vec3::ZERO, Vec3::Y, [0.0; 2], Vec4::ONE, [1.0; 4], Vec4::X);
        ribbon.indices.extend([0; 3]);
        if let Some(mesh) = ribbon.into_mesh() {
            proxies.add(&mut commands, &mut meshes, mesh, air_material(&mut materials, &textures, AirPass::Ribbon));
        }
    }
}

fn air_material(materials: &mut Assets<LiquidAirMaterial>, textures: &LiquidTextures, pass: AirPass) -> Handle<LiquidAirMaterial> {
    let (puke_pour, puke_splat) = (textures.puke_pour.clone(), textures.puke_splat.clone());
    materials.add(LiquidAirMaterial { puke_pour, puke_splat, drops: AIR_DROPS, lamp_lists: Handle::default(), lamp_states: Handle::default(), lamp_atlas: None, pass })
}

fn follow_textures(materials: &mut Assets<LiquidAirMaterial>, textures: &LiquidTextures, material: &Handle<LiquidAirMaterial>) {
    if let Some(mut material) = materials.get_mut(material)
        && (material.puke_pour != textures.puke_pour || material.puke_splat != textures.puke_splat)
    {
        material.puke_pour.clone_from(&textures.puke_pour);
        material.puke_splat.clone_from(&textures.puke_splat);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::liquids::drops::Sheet;
    use crate::gpu::shaders::shader_const;

    const LOOK: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_look.wesl"));
    const DROPS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_drops.wesl"));

    #[test]
    fn the_shader_knows_the_shapes() {
        for (shape, name) in [(Shape::Ribbon, "SHAPE_RIBBON"), (Shape::Fall, "SHAPE_FALL"), (Shape::Tube, "SHAPE_TUBE"), (Shape::Sheet, "SHAPE_SHEET"), (Shape::Bloom, "SHAPE_BLOOM"), (Shape::Segment, "SHAPE_SEGMENT")] {
            assert_eq!(shader_const(LOOK, name), f64::from(shape as u8), "{name}");
        }
        assert_eq!(Shape::Tube.look(0.5, FluidType::Blood, 0.25), [0.5, 3.0, 2.0, 0.25]);
    }

    #[test]
    fn fine_blood_drops_are_matte() {
        let matte = shader_const(LOOK, "MATTE_BELOW") as f32;
        assert!(SPRITE_RADII[1] <= matte);
        assert!(matte < shader_const(LOOK, "SHINY_ABOVE") as f32);
    }

    #[test]
    fn drops_erode_out_by_the_life_they_die_at() {
        let record = DROPS.split("struct DropRecord {").nth(1).and_then(|rest| rest.split('}').next()).unwrap_or_default();
        let fields: Vec<&str> = record.split(',').map(str::trim).collect();
        assert_eq!(fields[..2], ["center: vec3<f32>", "life: f32"], "the life rides in word 3");
        assert!(SPRITE_AGE / MOST_AGE <= shader_const(DROPS, "ERODE_FROM") as f32, "a script's sprite is never eroded");
    }

    #[test]
    fn a_sheet_keeps_its_launch_axis_and_carries_its_speed_along_it() {
        let sheet = Sheet { aim: Vec3::X, length: 20.0, width: 8.0, seed: 0.25, shape: Shape::Sheet };
        let drop = Drop { sheet: Some(sheet), life: 0.5, ..Drop::thrown(Vec3::ONE, Vec3::new(0.0, -30.0, 40.0), 0.0, FluidType::Blood, 0.0, 1) };
        let floats = bead_of(&drop, Vec3::ONE).map(f32::from_bits);
        assert_eq!(floats[3..8], [0.5, 50.0, 0.0, 0.0, 0.25]);
        assert_eq!(floats[12..16], [20.0, f32::from(FluidType::Blood as u8), f32::from(Shape::Sheet as u8), 8.0]);
        let resting = bead_of(&Drop { velocity: Vec3::ZERO, ..drop }, Vec3::ONE).map(f32::from_bits);
        assert!(Vec3::from_slice(&resting[4..7]).normalize().distance(Vec3::X) < 1e-5, "a sheet at rest keeps its axis");
    }

    #[test]
    fn a_sheet_grows_to_two_thirds_by_fifteen_percent_of_its_life_and_is_full_by_seventy() {
        let [share, full] = ["SHEET_GROW_SHARE", "SHEET_GROW_FULL"].map(|name| shader_const(DROPS, name) as f32);
        let grow = |t: f32| ((1.0 - (-t / share).exp()) / (1.0 - (-full / share).exp())).min(1.0);
        assert!((grow(0.15) - 0.675).abs() < 0.01 && (grow(0.5) - 0.96).abs() < 0.03 && grow(full) == 1.0, "{} {}", grow(0.15), grow(0.5));
        let ease = shader_const(DROPS, "SHEET_EASE") as f32;
        let dissolve = |t: f32| t * t * (1.0 + ease * (1.0 - t));
        assert!((dissolve(0.5) - (-0.53 * 0.125 + 1.53 * 0.25)).abs() < 1e-4 && dissolve(1.0) == 1.0, "thin parts go first and the cores last to the end");
    }

    #[test]
    fn the_drops_draw_back_to_front_and_a_segment_sorts_by_its_middle() {
        let fall = |x: f32| drop_record(Vec3::new(x, 0.0, 0.0), Vec3::ZERO, Vec3::ONE, Shape::Fall.look(1.0, FluidType::Blood, 0.0), 0.0, 0.0, 1.0);
        let segment = drop_record(Vec3::new(1.0, 0.0, 0.0), Vec3::new(18.0, 0.0, 0.0), Vec3::ONE, Shape::Segment.look(1.0, FluidType::Blood, 1.0), 0.0, 0.0, 1.0);
        let mut records = [fall(5.0), segment, fall(20.0)];
        drops_back_to_front(&mut records, Vec3::ZERO);
        assert_eq!(records, [fall(20.0), segment, fall(5.0)]);
    }

    #[test]
    fn drops_as_far_keep_their_order() {
        let fall = |x: f32, seed: f32| drop_record(Vec3::new(x, 0.0, 0.0), Vec3::ZERO, Vec3::ONE, Shape::Fall.look(1.0, FluidType::Blood, 0.0), seed, 0.0, 1.0);
        let mut records = [fall(3.0, 0.1), fall(-3.0, 0.2), fall(9.0, 0.3), fall(3.0, 0.4), fall(0.0, 0.5)];
        drops_back_to_front(&mut records, Vec3::ZERO);
        assert_eq!(records, [fall(9.0, 0.3), fall(3.0, 0.1), fall(-3.0, 0.2), fall(3.0, 0.4), fall(0.0, 0.5)]);
    }

    #[test]
    fn a_pour_with_no_strip_follows_its_aim_and_stops_at_the_level() {
        let floor = |from: Vec3, to: Vec3| (from.y > 0.0 && to.y <= 0.0).then(|| (from.lerp(to, from.y / (from.y - to.y)), Vec3::Y));
        let points = aimed(Vec3::new(0.0, 10.0, 0.0), Vec3::new(100.0, 0.0, 0.0), Vec3::NEG_Y * 950.0, &floor);
        assert!(points.len() > 2 && points.len() <= AIMED_POINTS + 1);
        let last = points[points.len() - 1];
        assert!(last.y.abs() < 1e-4 && last.x > 0.0, "{last}");
        let record = drop_record(Vec3::X, Vec3::Y, Vec3::ONE, Shape::Fall.look(1.0, FluidType::Urine, 0.0), 0.25, 0.5, 2.0);
        let floats = record.map(f32::from_bits);
        assert_eq!(floats[0..8], [1.0, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 0.25]);
        assert_eq!(floats[8..16], [1.0, 1.0, 1.0, 0.5, 1.0, f32::from(FluidType::Urine as u8), f32::from(Shape::Fall as u8), 0.0]);
        assert!(AirMesh::default().into_mesh().is_none());
    }
}
