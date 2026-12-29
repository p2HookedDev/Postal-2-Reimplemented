use std::any::TypeId;
use std::sync::{Mutex, PoisonError};

use p2_assets::Blending;
use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{Asset, AssetApp, AssetEventSystems, AssetId, Assets, Handle, RenderAssetUsages, uuid_handle};
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::prelude::{Commands, Local, Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::world::World;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::material::key::{ErasedMaterialKey, ErasedMaterialPipelineKey, ErasedMeshPipelineKey};
use bevy::math::Vec4;
use bevy::mesh::{Mesh, MeshVertexBufferLayoutRef};
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin, MeshPipelineKey, PreparedMaterial, base_specialize};
use bevy::reflect::TypePath;
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::render::render_resource::{
    AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, CompareFunction, DepthBiasState,
    RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::{Shader, ShaderRef};
use p2_particles::{DirectionUsage, DrawStyle, EmitterProperties};
use p2_handoff::ERenderStyle;
use rustc_hash::{FxHashMap, FxHashSet};

use p2_host::settings::{ModernLevel, Settings};
use crate::effects::particle_draw::ParticleDrawSystems;
use crate::effects::particle_frame::DrawnParticles;
use crate::gpu::compiling::CompilingPipelines;
use crate::gpu::shaders::{add_libraries, add_shaders, stage_defs};
use crate::lighting::lamps::{AddedMaterials, LampReadsBound, LampReads, follow_lamp_reads};
use crate::world::scene::SectionView;
use crate::world::view::{AnimatedMaterials, SectionMaterial, cull_for};

const FILE: &str = "particle.wesl";
const PARTICLE_SHADER: Handle<Shader> = crate::gpu::shaders::shader_handle(FILE);

pub(crate) const PARTICLE_SPRITES: Handle<ShaderBuffer> = uuid_handle!("3b8e5f1a-74c2-4d09-b6e1-9a0c2f7d4e53");

pub(crate) const RECORD_WORDS: usize = 20;

pub(crate) const PARTICLE_LAMPS: &str = "P2_PARTICLE_LAMPS";

pub struct ParticlePlugin;

impl Plugin for ParticlePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ParticleMaterials>().add_systems(PostUpdate, forget_particle_materials.before(ParticleDrawSystems));
        if app.get_sub_app(RenderApp).is_none() {
            app.init_asset::<ParticleMaterial>();
            return;
        }
        add_libraries(app);
        add_shaders(app, [FILE]);
        let sprites = ShaderBuffer::with_size(size_of::<[u32; RECORD_WORDS]>() as u64, RenderAssetUsages::RENDER_WORLD);
        if let Err(error) = app.world_mut().resource_mut::<Assets<ShaderBuffer>>().insert(PARTICLE_SPRITES.id(), sprites) {
            bevy::log::error!("particle sprite buffer: {error}");
        }
        app.add_plugins(MaterialPlugin::<ParticleMaterial>::default())
            .add_systems(PostUpdate, prepare_sprite_layout.before(AssetEventSystems));
        follow_lamp_reads::<ParticleMaterial>(app);
        app.sub_app_mut(RenderApp).add_systems(Render, warm_particles.in_set(RenderSystems::Queue));
        app.init_resource::<Settings>().add_systems(PostUpdate, (follow_modern_levels, follow_projector_textures).before(AssetEventSystems));
    }
}

// Even a map with no live emitter needs an instanced sprite layout for the first shot.
fn prepare_sprite_layout(
    hold: Option<Res<crate::gpu::compiling::LoadHold>>,
    mut commands: Commands,
    mut proxy: Local<crate::gpu::compiling::LoadProxies>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ParticleMaterial>>,
) {
    if proxy.needed(&mut commands, hold.is_some_and(|hold| hold.0)) {
        let grid = crate::effects::particle_draw::sprites::sprite_grid(1);
        let material = ParticleMaterial::sprite(Handle::default(), SpriteBlend::Alpha);
        proxy.add(&mut commands, &mut meshes, grid, materials.add(material));
        let mut strip = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        crate::effects::particle_draw::strips::empty_quads(&mut strip);
        let mut lit = ParticleMaterial::sprite(Handle::default(), SpriteBlend::Alpha);
        lit.light = SpriteLight::Puff;
        proxy.add(&mut commands, &mut meshes, strip, materials.add(lit));
    }
}

fn follow_projector_textures(
    projectors: Option<Res<crate::effects::particle_draw::sprites::ParticleProjectors>>,
    mut known: Local<Option<Handle<Image>>>,
    mut added: AddedMaterials<ParticleMaterial>,
    mut materials: ResMut<Assets<ParticleMaterial>>,
) {
    let Some(projectors) = projectors else { return };
    let changed = *known != projectors.textures;
    if changed {
        known.clone_from(&projectors.textures);
    }
    added.refresh(changed, &mut materials, |material| material.projector_textures != projectors.textures, |material| material.projector_textures.clone_from(&projectors.textures));
}

const SOFT_UNITS_PER_LEVEL: f32 = 6.0;

const LIT_LYING: u32 = 2;

fn modern_params(soft_level: u8, light_level: u8, material: &ParticleMaterial) -> (f32, u32) {
    let soft = if material.soft_edge { f32::from(soft_level) * SOFT_UNITS_PER_LEVEL } else { 0.0 };
    let lit = match material.light {
        SpriteLight::Puff if light_level > 0 => 1,
        SpriteLight::Lying if light_level > 0 => LIT_LYING,
        _ => 0,
    };
    (soft, lit)
}

fn lies_flat(usage: DirectionUsage) -> bool {
    matches!(usage, DirectionUsage::Normal | DirectionUsage::UpAndNormal | DirectionUsage::RightAndNormal)
}

const PUFF_WORDS: [&str; 4] = ["smoke", "dust", "steam", "blood"];

fn takes_light(style: DrawStyle, texture: &str) -> bool {
    let texture = texture.to_ascii_lowercase();
    match style {
        DrawStyle::Regular | DrawStyle::AlphaBlend | DrawStyle::AlphaModulate => true,
        DrawStyle::Brighten => PUFF_WORDS.iter().any(|word| texture.contains(word)),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SpriteLight {
    SelfLit,
    Puff,
    Lying,
}

pub(crate) fn sprite_light(style: DrawStyle, texture: &str, usage: DirectionUsage) -> SpriteLight {
    match (takes_light(style, texture), lies_flat(usage)) {
        (false, _) => SpriteLight::SelfLit,
        (true, false) => SpriteLight::Puff,
        (true, true) => SpriteLight::Lying,
    }
}

fn follow_modern_levels(settings: Res<Settings>, mut added: AddedMaterials<ParticleMaterial>, mut materials: ResMut<Assets<ParticleMaterial>>) {
    let (soft_level, light_level) = (settings.modern_level(ModernLevel::SoftParticles), settings.modern_level(ModernLevel::ParticleLight));
    let wanted = |material: &ParticleMaterial| modern_params(soft_level, light_level, material);
    let stale = |material: &ParticleMaterial| {
        let (soft, lit) = wanted(material);
        (soft.to_bits(), lit) != (material.params.soft.to_bits(), material.params.lit)
    };
    added.refresh(settings.is_changed(), &mut materials, stale, |material| (material.params.soft, material.params.lit) = wanted(&*material));
}

#[derive(ShaderType, Debug, Clone, Copy, PartialEq)]
pub(crate) struct ParticleParams {
    pub(crate) style: u32,
    pub(crate) alpha_ref: f32,
    pub(crate) alpha_test: u32,
    pub(crate) blend_frames: u32,
    pub(crate) fogged: u32,
    pub(crate) soft: f32,
    pub(crate) lit: u32,
    pub(crate) uv: [Vec4; 2],
}

const UV_IDENTITY: [Vec4; 2] = [Vec4::X, Vec4::Y];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ParticleDepth {
    pub(crate) test: bool,
    pub(crate) write: bool,
}

impl ParticleDepth {
    pub(crate) const TESTED: Self = Self { test: true, write: false };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ParticleShape {
    Sprites,
    MeshSection { two_sided: bool },
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
#[bind_group_data(ParticleKey)]
pub struct ParticleMaterial {
    #[texture(0)]
    #[sampler(1)]
    pub texture: Handle<Image>,
    #[uniform(2)]
    pub(crate) params: ParticleParams,
    #[storage(4, read_only)]
    pub sprites: Handle<ShaderBuffer>,
    #[texture(7, dimension = "2d_array")]
    #[sampler(8)]
    pub(crate) projector_textures: Option<Handle<Image>>,
    #[storage(137, read_only)]
    pub(crate) lamp_lists: Handle<ShaderBuffer>,
    #[storage(138, read_only)]
    pub(crate) lamp_states: Handle<ShaderBuffer>,
    #[texture(142)]
    #[sampler(143)]
    pub(crate) lamp_atlas: Option<Handle<Image>>,
    pub(crate) style: DrawStyle,
    pub(crate) depth: ParticleDepth,
    pub(crate) soft_edge: bool,
    pub(crate) light: SpriteLight,
    pub(crate) sky: bool,
    pub(crate) shape: ParticleShape,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SharedParticleKey {
    texture: AssetId<Image>,
    sprites: AssetId<ShaderBuffer>,
    params: [u32; 5],
    depth: ParticleDepth,
    soft_edge: bool,
    light: SpriteLight,
    sky: bool,
    shape: ParticleShape,
}

impl ParticleMaterial {
    pub(crate) fn shared_key(&self) -> SharedParticleKey {
        let ParticleParams { style, alpha_ref, alpha_test, blend_frames, fogged, .. } = self.params;
        SharedParticleKey {
            texture: self.texture.id(),
            sprites: self.sprites.id(),
            params: [style, alpha_ref.to_bits(), alpha_test, blend_frames, fogged],
            depth: self.depth,
            soft_edge: self.soft_edge,
            light: self.light,
            sky: self.sky,
            shape: self.shape,
        }
    }

    pub fn new(texture: Handle<Image>, props: &EmitterProperties) -> Self {
        let blend = props.blend_between_subdivisions && !props.use_random_subdivision;
        let params = ParticleParams {
            style: props.draw_style as u32,
            alpha_ref: props.alpha_ref.clamp(0, 255) as f32 / 255.0,
            alpha_test: u32::from(props.alpha_test),
            blend_frames: u32::from(blend),
            fogged: u32::from(!props.disable_fogging),
            soft: 0.0,
            lit: 0,
            uv: UV_IDENTITY,
        };
        let soft_edge = props.use_direction_as == DirectionUsage::None && props.draw_style != DrawStyle::Regular;
        Self { params, style: props.draw_style, depth: ParticleDepth { test: props.z_test, write: props.z_write }, soft_edge, light: sprite_light(props.draw_style, "", props.use_direction_as), ..Self::sprite(texture, SpriteBlend::Opaque) }
    }

    pub(crate) fn sprite(texture: Handle<Image>, blend: SpriteBlend) -> Self {
        let (style, alpha_ref, alpha_test) = match blend {
            SpriteBlend::Opaque => (DrawStyle::Regular, 0.0, 0),
            SpriteBlend::Masked => (DrawStyle::Regular, 127.0 / 255.0, 1),
            SpriteBlend::Alpha => (DrawStyle::AlphaBlend, 0.0, 1),
            SpriteBlend::Translucent => (DrawStyle::Translucent, 0.0, 0),
            SpriteBlend::Modulated => (DrawStyle::Modulated, 0.0, 0),
        };
        let params = ParticleParams { style: style as u32, alpha_ref, alpha_test, blend_frames: 0, fogged: 1, soft: 0.0, lit: 0, uv: UV_IDENTITY };
        Self { texture, params, sprites: PARTICLE_SPRITES, projector_textures: None, lamp_lists: Handle::default(), lamp_states: Handle::default(), lamp_atlas: None, style, depth: ParticleDepth::TESTED, soft_edge: false, light: SpriteLight::SelfLit, sky: false, shape: ParticleShape::Sprites }
    }
}

impl LampReadsBound for ParticleMaterial {
    fn lamp_reads(&self) -> LampReads {
        LampReads { lists: self.lamp_lists.clone(), states: self.lamp_states.clone(), atlas: self.lamp_atlas.clone() }
    }

    fn bind_lamp_reads(&mut self, reads: &LampReads) {
        (self.lamp_lists, self.lamp_states, self.lamp_atlas) = (reads.lists.clone(), reads.states.clone(), reads.atlas.clone());
    }
}

#[derive(Resource, Default)]
pub(crate) struct ParticleMaterials {
    level: u32,
    shared: FxHashMap<SharedParticleKey, Handle<ParticleMaterial>>,
    sections: FxHashMap<(String, SharedParticleKey), Handle<ParticleMaterial>>,
}

impl ParticleMaterials {
    pub(crate) fn get_or_add(&mut self, assets: &mut Assets<ParticleMaterial>, material: ParticleMaterial) -> Handle<ParticleMaterial> {
        self.shared.entry(material.shared_key()).or_insert_with(|| assets.add(material)).clone()
    }

    pub(crate) fn section(&mut self, assets: &mut Assets<ParticleMaterial>, animated: &mut AnimatedMaterials, section: &SectionView, props: &EmitterProperties) -> SectionMaterial {
        let mut material = ParticleMaterial::new(section.texture.clone().unwrap_or_default(), props);
        material.params.blend_frames = 0;
        material.soft_edge = false;
        material.light = SpriteLight::SelfLit;
        material.shape = ParticleShape::MeshSection { two_sided: section.two_sided || props.render_two_sided };
        let key = (section.material_key(), material.shared_key());
        let handle = self.sections.entry(key).or_insert_with(|| {
            let handle = assets.add(material);
            animated.watch(&SectionMaterial::Particle(handle.clone()), section, section.texture.as_ref().map(Handle::id));
            handle
        });
        SectionMaterial::Particle(handle.clone())
    }
}

fn forget_particle_materials(drawn: Option<Res<DrawnParticles>>, mut cache: ResMut<ParticleMaterials>) {
    if let Some(drawn) = drawn
        && cache.level != drawn.level
    {
        cache.level = drawn.level;
        cache.shared.clear();
        cache.sections.clear();
    }
}


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpriteBlend {
    Opaque,
    Masked,
    Alpha,
    Translucent,
    Modulated,
}

pub(crate) fn sprite_blend(blending: Option<Blending>, style: Option<ERenderStyle>) -> SpriteBlend {
    if blending == Some(Blending::Masked) || style == Some(ERenderStyle::Masked) {
        SpriteBlend::Masked
    } else if blending == Some(Blending::Alpha) {
        SpriteBlend::Alpha
    } else if style == Some(ERenderStyle::Translucent) {
        SpriteBlend::Translucent
    } else if style == Some(ERenderStyle::Modulated) {
        SpriteBlend::Modulated
    } else {
        SpriteBlend::Opaque
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParticleKey {
    style: DrawStyle,
    depth: ParticleDepth,
    sky: bool,
    shape: ParticleShape,
    light: SpriteLight,
}

impl From<&ParticleMaterial> for ParticleKey {
    fn from(material: &ParticleMaterial) -> Self {
        Self { style: material.style, depth: material.depth, sky: material.sky, shape: material.shape, light: material.light }
    }
}

const PUFF_LIGHT_DEF: &str = "PARTICLE_PUFF_LIGHT";
const LYING_LIGHT_DEF: &str = "PARTICLE_LYING_LIGHT";

fn light_def(light: SpriteLight) -> Option<&'static str> {
    match light {
        SpriteLight::SelfLit => None,
        SpriteLight::Puff => Some(PUFF_LIGHT_DEF),
        SpriteLight::Lying => Some(LYING_LIGHT_DEF),
    }
}

fn light_siblings(key: ParticleKey) -> &'static [SpriteLight] {
    match (key.shape, key.style, key.light) {
        (ParticleShape::MeshSection { .. }, ..)
        | (_, DrawStyle::Translucent | DrawStyle::Modulated | DrawStyle::Darken, _)
        | (_, DrawStyle::Regular | DrawStyle::AlphaBlend | DrawStyle::AlphaModulate, SpriteLight::SelfLit) => &[],
        (_, DrawStyle::Brighten, SpriteLight::SelfLit) => &[SpriteLight::Puff, SpriteLight::Lying],
        (_, DrawStyle::Brighten, SpriteLight::Puff) => &[SpriteLight::SelfLit, SpriteLight::Lying],
        (_, DrawStyle::Brighten, SpriteLight::Lying) => &[SpriteLight::SelfLit, SpriteLight::Puff],
        (.., SpriteLight::Puff) => &[SpriteLight::Lying],
        (.., SpriteLight::Lying) => &[SpriteLight::Puff],
    }
}

type SpecializedParticle = (MeshPipelineKey, MeshVertexBufferLayoutRef, ParticleKey);

/// Bevy specializes a key only the first time it sees it, so each new particle pipeline lands here once.
static SPECIALIZED: Mutex<Vec<SpecializedParticle>> = Mutex::new(Vec::new());

static WANTED: Mutex<Vec<ParticleKey>> = Mutex::new(Vec::new());

pub fn want_particles<'a>(looks: impl IntoIterator<Item = &'a EmitterProperties>) {
    let keys = looks.into_iter().map(|props| ParticleKey::from(&ParticleMaterial::new(Handle::default(), props)));
    WANTED.lock().unwrap_or_else(PoisonError::into_inner).extend(keys);
}

// Keeping transmission here would specialize a third layout that neither view uses.
fn plain_sprite_view(key: MeshPipelineKey) -> MeshPipelineKey {
    key - (MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NORMAL_PREPASS | MeshPipelineKey::MOTION_VECTOR_PREPASS
        | MeshPipelineKey::DEFERRED_PREPASS | MeshPipelineKey::DISTANCE_FOG | MeshPipelineKey::VIEW_TRANSMISSION_TEXTURE)
}

fn warm_particles(
    world: &mut World,
    mut seen: Local<FxHashSet<SpecializedParticle>>,
    mut was_holding: Local<bool>,
    mut bases: Local<Vec<(MeshPipelineKey, MeshVertexBufferLayoutRef)>>,
    mut wanted: Local<Vec<ParticleKey>>,
    mut waiting: Local<Vec<SpecializedParticle>>,
) {
    let fresh = std::mem::take(&mut *SPECIALIZED.lock().unwrap_or_else(PoisonError::into_inner));
    let holding = !world.get_resource::<CompilingPipelines>().is_some_and(CompilingPipelines::shown);
    let entering = holding && !*was_holding;
    *was_holding = holding;
    let old_bases = if entering { 0 } else { bases.len() };
    for (mesh_key, layout, key) in &fresh {
        if key.shape != ParticleShape::Sprites || layout.0.contains(Mesh::ATTRIBUTE_COLOR) {
            continue;
        }
        let plain = plain_sprite_view(*mesh_key);
        let views = [*mesh_key, plain];
        for view_key in views.into_iter().take(if holding { 2 } else { 1 }) {
            if !bases.iter().any(|(base_key, base_layout)| *base_key == view_key && base_layout == layout) {
                bases.push((view_key, layout.clone()));
            }
        }
    }
    let old_wanted = wanted.len();
    if entering && wanted.is_empty() {
        for style in [DrawStyle::AlphaBlend, DrawStyle::Brighten, DrawStyle::Translucent] {
            wanted.push(ParticleKey { style, depth: ParticleDepth::TESTED, sky: false, shape: ParticleShape::Sprites, light: sprite_light(style, "", DirectionUsage::None) });
        }
    }
    for key in std::mem::take(&mut *WANTED.lock().unwrap_or_else(PoisonError::into_inner)) {
        if !wanted.contains(&key) {
            wanted.push(key);
        }
    }
    let new_bases = bases[old_bases..].iter().flat_map(|base| wanted.iter().map(move |&key| (base, key)));
    let new_wanted = bases[..old_bases].iter().flat_map(|base| wanted[old_wanted..].iter().map(move |&key| (base, key)));
    let looks: Vec<SpecializedParticle> = new_bases.chain(new_wanted).filter(|_| holding).map(|((mesh_key, layout), key)| (*mesh_key, layout.clone(), key)).collect();
    if holding {
        for (mesh_key, layout) in &bases[old_bases..] {
            let key = ParticleKey { style: DrawStyle::AlphaBlend, depth: ParticleDepth::TESTED, sky: false, shape: ParticleShape::Sprites, light: SpriteLight::Puff };
            let entry = (plain_sprite_view(*mesh_key) | MeshPipelineKey::DISTANCE_FOG, layout.clone(), key);
            if seen.insert(entry.clone()) {
                waiting.push(entry);
            }
        }
    }
    let siblings = fresh.into_iter().filter(|(_, _, key)| !light_siblings(*key).is_empty());
    waiting.extend(siblings.chain(looks).filter(|entry| seen.insert(entry.clone())));
    if waiting.is_empty() {
        return;
    }
    let type_id = TypeId::of::<ParticleMaterial>();
    let Some(properties) = world.resource::<ErasedRenderAssets<PreparedMaterial>>().iter().find_map(|(id, material)| (id.type_id() == type_id).then(|| material.properties.clone())) else {
        return;
    };
    let erased = |mesh_key: MeshPipelineKey, key: ParticleKey| ErasedMaterialPipelineKey { type_id, mesh_key: ErasedMeshPipelineKey::new(mesh_key), material_key: ErasedMaterialKey::new(key) };
    // A sibling needs the base layout and key, never the compiled pipeline.
    for (mesh_key, layout, key) in waiting.drain(..) {
        if base_specialize(world, erased(mesh_key, key), &layout, &properties).is_err() {
            continue;
        }
        for &light in light_siblings(key) {
            let sibling = ParticleKey { light, ..key };
            if seen.insert((mesh_key, layout.clone(), sibling)) {
                let _ = base_specialize(world, erased(mesh_key, sibling), &layout, &properties);
            }
        }
    }
}

impl Material for ParticleMaterial {
    fn vertex_shader() -> ShaderRef {
        ShaderRef::Handle(PARTICLE_SHADER)
    }

    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(PARTICLE_SHADER)
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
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
        SPECIALIZED.lock().unwrap_or_else(PoisonError::into_inner).push((key.mesh_key, layout.clone(), key.bind_group_data));
        stage_defs(descriptor, PARTICLE_LAMPS.into());
        if let Some(def) = light_def(key.bind_group_data.light)
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            fragment.shader_defs.push(def.into());
        }
        match key.bind_group_data.shape {
            ParticleShape::Sprites => {
                descriptor.primitive.cull_mode = None;
                if !layout.0.contains(Mesh::ATTRIBUTE_COLOR) {
                    descriptor.vertex.shader_defs.push("PARTICLE_INSTANCES".into());
                }
            }
            ParticleShape::MeshSection { two_sided } => {
                descriptor.primitive.cull_mode = cull_for(two_sided);
                descriptor.vertex.shader_defs.push("PARTICLE_MESH".into());
            }
        }
        if key.bind_group_data.sky {
            crate::gpu::shaders::sky_view_defs(descriptor);
        }
        if let Some(depth) = descriptor.depth_stencil.as_mut() {
            depth.bias = DepthBiasState { constant: PARTICLE_DEPTH_BIAS.0, slope_scale: PARTICLE_DEPTH_BIAS.1, clamp: 0.0 };
            if !key.bind_group_data.depth.test {
                depth.depth_compare = CompareFunction::Always.into();
            }
            if key.bind_group_data.depth.write {
                depth.depth_write_enabled = true.into();
            }
        }
        if let Some(target) = descriptor.fragment.as_mut().and_then(|fragment| fragment.targets.first_mut()).and_then(Option::as_mut) {
            target.blend = Some(particle_blend(key.bind_group_data.style));
        }
        Ok(())
    }
}

/// Constant, slope scale, measured on the GPU: constant bias alone does nothing on float depth.
const PARTICLE_DEPTH_BIAS: (i32, f32) = (16, 0.05);

pub(crate) fn particle_blend(style: DrawStyle) -> BlendState {
    let color = |src_factor, dst_factor| BlendComponent { src_factor, dst_factor, operation: BlendOperation::Add };
    let keep = color(BlendFactor::Zero, BlendFactor::One);
    match style {
        DrawStyle::Regular => BlendState::REPLACE,
        DrawStyle::AlphaBlend | DrawStyle::AlphaModulate => BlendState::PREMULTIPLIED_ALPHA_BLENDING,
        DrawStyle::Modulated => BlendState { color: color(BlendFactor::Dst, BlendFactor::Src), alpha: keep },
        DrawStyle::Translucent => BlendState { color: color(BlendFactor::One, BlendFactor::One), alpha: keep },
        DrawStyle::Darken => BlendState { color: color(BlendFactor::Zero, BlendFactor::OneMinusSrc), alpha: keep },
        DrawStyle::Brighten => BlendState { color: color(BlendFactor::One, BlendFactor::OneMinusSrc), alpha: keep },
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Blending, DirectionUsage, DrawStyle, Handle, LIT_LYING, LYING_LIGHT_DEF, PUFF_LIGHT_DEF, ParticleDepth, ParticleKey, ParticleMaterial, ERenderStyle,
        SOFT_UNITS_PER_LEVEL, SpriteBlend, SpriteLight, light_def, light_siblings, modern_params, sprite_blend, sprite_light, takes_light,
    };
    use p2_particles::EmitterProperties;

    const SHADER_SOURCE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/particle.wesl"));

    #[test]
    fn loading_requests_the_instance_grid_and_lit_strip_once_each() {
        use bevy::app::{App, Update};
        use bevy::asset::Assets;
        use bevy::mesh::{Mesh, Mesh3d};
        use bevy::pbr::MeshMaterial3d;
        use crate::gpu::compiling::LoadHold;
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().init_resource::<Assets<ParticleMaterial>>()
            .insert_resource(LoadHold(true)).add_systems(Update, super::prepare_sprite_layout);
        app.update();
        app.update();
        let world = app.world_mut();
        let mut query = world.query::<(&Mesh3d, &MeshMaterial3d<ParticleMaterial>)>();
        let meshes = world.resource::<Assets<Mesh>>();
        let materials = world.resource::<Assets<ParticleMaterial>>();
        let layouts: Vec<_> = query.iter(world).map(|(mesh, material)| {
            let mesh = meshes.get(&mesh.0).unwrap();
            let material = materials.get(&material.0).unwrap();
            assert_eq!(mesh.indices().unwrap().len(), 3);
            (mesh.attributes().count(), material.light)
        }).collect();
        assert_eq!(layouts.len(), 2);
        assert!(layouts.contains(&(1, SpriteLight::SelfLit)));
        assert!(layouts.contains(&(5, SpriteLight::Puff)));
        world.resource_mut::<LoadHold>().0 = false;
        app.update();
        assert_eq!(query.iter(app.world()).count(), 0);
    }

    #[test]
    fn plain_sprite_views_keep_blending_but_drop_scene_textures() {
        use super::MeshPipelineKey as Key;
        let plain = Key::BLEND_ALPHA;
        let scene = plain | Key::VIEW_TRANSMISSION_TEXTURE | Key::NORMAL_PREPASS | Key::DEPTH_PREPASS | Key::DISTANCE_FOG;
        assert_eq!(super::plain_sprite_view(scene), plain);
        assert_eq!(super::plain_sprite_view(plain), plain);
    }

    #[test]
    fn an_emitter_draws_with_its_own_depth_test_and_depth_write() {
        let depth = |z_test, z_write| ParticleMaterial::new(Handle::default(), &EmitterProperties { z_test, z_write, ..EmitterProperties::default() }).depth;
        assert_eq!(depth(true, false), ParticleDepth::TESTED);
        assert_eq!(depth(false, true), ParticleDepth { test: false, write: true });
    }

    #[test]
    fn the_shader_tells_a_lying_sprite_by_the_same_number() {
        assert_eq!(crate::gpu::shaders::shader_const(SHADER_SOURCE, "LIT_LYING"), f64::from(LIT_LYING));
    }

    #[test]
    fn the_pipeline_key_carries_the_light() {
        for (usage, light) in [(DirectionUsage::None, SpriteLight::Puff), (DirectionUsage::Normal, SpriteLight::Lying)] {
            assert_eq!(ParticleKey::from(&material(usage, DrawStyle::AlphaBlend)).light, light, "{usage:?}");
        }
        assert_eq!(ParticleKey::from(&ParticleMaterial::sprite(Handle::default(), SpriteBlend::Alpha)).light, SpriteLight::SelfLit);
    }

    #[test]
    fn each_lit_kind_turns_on_its_own_shader_block() {
        assert_eq!([SpriteLight::SelfLit, SpriteLight::Puff, SpriteLight::Lying].map(light_def), [None, Some(PUFF_LIGHT_DEF), Some(LYING_LIGHT_DEF)]);
        for def in [PUFF_LIGHT_DEF, LYING_LIGHT_DEF] {
            assert!(SHADER_SOURCE.contains(&format!("@if({def})")), "{def}");
        }
    }

    #[test]
    fn emitters_warm_exactly_the_other_lights_their_style_can_take() {
        let styles = [DrawStyle::Regular, DrawStyle::AlphaBlend, DrawStyle::Modulated, DrawStyle::Translucent, DrawStyle::AlphaModulate, DrawStyle::Darken, DrawStyle::Brighten];
        let usages = [DirectionUsage::None, DirectionUsage::Up, DirectionUsage::Right, DirectionUsage::Forward, DirectionUsage::Normal, DirectionUsage::UpAndNormal, DirectionUsage::RightAndNormal];
        let mut keys: Vec<ParticleKey> = Vec::new();
        for style in styles {
            for usage in usages {
                for texture in ["nathans.Skins.smoke5", "nathans.Skins.expl1color"] {
                    let mut emitter = material(usage, style);
                    emitter.light = sprite_light(style, texture, usage);
                    keys.push(ParticleKey::from(&emitter));
                }
            }
        }
        for key in &keys {
            let reachable = |light: SpriteLight| keys.iter().any(|other| other.style == key.style && other.shape == key.shape && other.light == light);
            for other in keys.iter().filter(|other| other.style == key.style && other.shape == key.shape && other.light != key.light) {
                assert!(light_siblings(*key).contains(&other.light), "{:?}: {:?} -> {:?}", key.style, key.light, other.light);
            }
            assert!(light_siblings(*key).iter().all(|&light| reachable(light)), "{:?}: {:?} warms a light no emitter takes", key.style, key.light);
        }
    }

    #[test]
    fn actor_sprites_warm_no_siblings() {
        for blend in [SpriteBlend::Opaque, SpriteBlend::Masked, SpriteBlend::Alpha, SpriteBlend::Translucent, SpriteBlend::Modulated] {
            assert!(light_siblings(ParticleKey::from(&ParticleMaterial::sprite(Handle::default(), blend))).is_empty());
        }
    }

    fn material(use_direction_as: DirectionUsage, draw_style: DrawStyle) -> ParticleMaterial {
        ParticleMaterial::new(Handle::default(), &EmitterProperties { use_direction_as, draw_style, ..EmitterProperties::default() })
    }

    #[test]
    fn modern_params_are_off_at_level_zero_and_for_exempt_materials() {
        assert_eq!(modern_params(0, 0, &material(DirectionUsage::None, DrawStyle::AlphaBlend)), (0.0, 0));
        assert_eq!(modern_params(5, 1, &material(DirectionUsage::Up, DrawStyle::Translucent)), (0.0, 0));
        assert_eq!(modern_params(5, 1, &material(DirectionUsage::None, DrawStyle::AlphaBlend)), (5.0 * SOFT_UNITS_PER_LEVEL, 1));
        assert_eq!(modern_params(10, 0, &material(DirectionUsage::None, DrawStyle::AlphaBlend)), (10.0 * SOFT_UNITS_PER_LEVEL, 0));
    }

    #[test]
    fn a_sprite_lying_on_a_surface_takes_its_light_and_one_in_the_air_a_puffs() {
        for usage in [DirectionUsage::Normal, DirectionUsage::UpAndNormal, DirectionUsage::RightAndNormal] {
            assert_eq!(modern_params(5, 1, &material(usage, DrawStyle::AlphaBlend)), (0.0, LIT_LYING), "{usage:?}");
            assert_eq!(modern_params(5, 0, &material(usage, DrawStyle::AlphaBlend)), (0.0, 0), "{usage:?}");
        }
        for usage in [DirectionUsage::None, DirectionUsage::Up, DirectionUsage::Right, DirectionUsage::Forward] {
            assert_eq!(modern_params(5, 1, &material(usage, DrawStyle::AlphaBlend)).1, 1, "{usage:?}");
        }
    }

    #[test]
    fn additive_and_multiplying_sprites_stay_self_lit() {
        for style in [DrawStyle::Regular, DrawStyle::AlphaBlend, DrawStyle::AlphaModulate] {
            assert!(takes_light(style, "nathans.Skins.firegroup3"));
        }
        for style in [DrawStyle::Translucent, DrawStyle::Brighten, DrawStyle::Modulated, DrawStyle::Darken] {
            assert!(!takes_light(style, "nathans.Skins.firegroup3"));
        }
    }

    #[test]
    fn a_brighten_puff_takes_light_and_a_brighten_flame_does_not() {
        for texture in ["nathans.Skins.smoke5", "nathans.Skins.wispsmoke", "CigSmoke3", "nathans.Skins.bloodimpacts"] {
            assert!(takes_light(DrawStyle::Brighten, texture), "{texture}");
            assert!(!takes_light(DrawStyle::Translucent, texture), "{texture}");
        }
        for texture in ["nathans.Skins.expl1color", "nathans.Skins.softwhitedot", "nathans.Skins.blast1", ""] {
            assert!(!takes_light(DrawStyle::Brighten, texture), "{texture}");
        }
    }

    #[test]
    fn sprite_blend_follows_retail_order() {
        assert_eq!(sprite_blend(Some(Blending::Masked), Some(ERenderStyle::Translucent)), SpriteBlend::Masked);
        assert_eq!(sprite_blend(Some(Blending::Alpha), Some(ERenderStyle::Masked)), SpriteBlend::Masked);
        assert_eq!(sprite_blend(None, Some(ERenderStyle::Masked)), SpriteBlend::Masked);
        assert_eq!(sprite_blend(Some(Blending::Alpha), Some(ERenderStyle::Translucent)), SpriteBlend::Alpha);
        assert_eq!(sprite_blend(Some(Blending::Alpha), Some(ERenderStyle::Modulated)), SpriteBlend::Alpha);
        assert_eq!(sprite_blend(None, Some(ERenderStyle::Translucent)), SpriteBlend::Translucent);
        assert_eq!(sprite_blend(None, Some(ERenderStyle::Modulated)), SpriteBlend::Modulated);
        for style in [0, 1, 5, 6] {
            assert_eq!(sprite_blend(None, ERenderStyle::from_byte(style)), SpriteBlend::Opaque);
        }
    }

    #[test]
    fn rust_structs_match_the_shader_structs() {
        use crate::gpu::shader_layouts::shader_layout;
        shader_layout!(super::ParticleParams as "Params" in super::FILE, { style, alpha_ref, alpha_test, blend_frames, fogged, soft, lit, uv });
    }
}
