use std::sync::Arc;

use p2_assets::{CombineOps, EDrawType};
use p2_math::{Rotator, Vector};
use p2_render_cpu::{MeshLight, MeshPlacement, hsv_color};
use rustc_hash::FxHashMap;

use p2_render::lighting::actor_light::{ActorLighting, DEFAULT_MAX_LIGHTS};
use p2_render::effects::particle_frame::LiquidRole;
use p2_render::world::level::{CombinedSkin, SkinMaterial, TintedSkin};
use p2_render::world::scene::ZoneFog;
use p2_particles::{EmitterKind, EmitterProperties, EmitterSettings, PropertyValue};
use p2_unreal::{ERenderStyle, Kind, LoaderRef, NameId, ObjectId, Prop, PropertyName, Value, Vm};
use p2_unreal::classes;

const TEXTURE_CLASS: &str = "Texture";
const VERT_MESH_CLASS: &str = "VertMesh";

pub fn antiportal_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<(String, MeshPlacement)> {
    if vm.draw_type_of(actor) != Some(EDrawType::AntiPortal) || vm.store.read_or(actor, classes::Actor::bHidden, false) || vm.store.is_deleted(actor) {
        return None;
    }
    let volume = object_path(vm, actor, classes::Actor::AntiPortal)?;
    let (location, rotation, scale, pre_pivot) = actor_placement(vm, actor);
    Some((volume, MeshPlacement { location, rotation, scale, pre_pivot }))
}

pub const CORONA_SIZE: f32 = 1024.0;

pub struct CoronaActor {
    pub object: ObjectId,
    pub texture: String,
    pub location: Vector,
    pub rotation: Rotator,
    pub draw_scale: f32,
    pub draw_scale3d: [f32; 3],
    pub hue: u8,
    pub saturation: u8,
    pub sizes: Option<(f32, f32)>,
    pub light_radius: f32,
}

pub(crate) fn corona_skin(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<ObjectId> {
    if vm.store.read_or(actor, classes::Actor::bDeleteMe, false) || vm.store.is_deleted(actor) {
        return None;
    }
    let texture = vm.store.objects_of(actor, classes::Actor::Skins).next().flatten()?;
    // Textures are mostly stubs (known by reference, no class loaded): `is_a` alone rejected every corona.
    if !vm.store.is_a(texture, TEXTURE_CLASS) && !vm.stub_is_a(texture, TEXTURE_CLASS) {
        return None;
    }
    Some(texture)
}

fn corona_texture(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<ObjectId> {
    if !vm.store.read_or(actor, classes::Actor::bCorona, false) {
        return None;
    }
    corona_skin(vm, actor)
}

pub fn is_corona(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> bool {
    corona_texture(vm, actor).is_some()
}

pub fn corona_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<CoronaActor> {
    let texture = corona_texture(vm, actor)?;
    let (location, rotation) = location_rotation(vm, actor);
    Some(CoronaActor {
        object: actor,
        texture: vm.store.object(texture).path.clone(),
        location,
        rotation,
        draw_scale: draw_scale(vm, actor),
        draw_scale3d: vm.store.vector(actor, classes::Actor::DrawScale3D).into(),
        hue: vm.store.read_or(actor, classes::Actor::LightHue, 0u8),
        saturation: vm.store.read_or(actor, classes::Actor::LightSaturation, 0u8),
        sizes: vm.store.is_a(actor, Kind::Light).then(|| (vm.store.read_or(actor, classes::Light::MinCoronaSize, 0.0), vm.store.read_or(actor, classes::Light::MaxCoronaSize, 0.0))),
        light_radius: vm.store.read_or(actor, classes::Actor::LightRadius, 0.0),
    })
}

pub struct SkeletalActor {
    pub object: ObjectId,
    pub mesh: String,
    pub location: Vector,
    pub rotation: Rotator,
    pub scale: Vector,
    pub pre_pivot: Vector,
    pub skins: Vec<Option<SkinMaterial>>,
    pub attached_to: Option<(ObjectId, String)>,
    pub relative_location: Vector,
    pub relative_rotation: Rotator,
    pub lighting: ActorLighting,
}

pub fn actor_lighting(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> ActorLighting {
    let lit = lighting_actor(vm, actor);
    ActorLighting {
        unlit: vm.store.read_or(lit, classes::Actor::bUnlit, false),
        glow: vm.store.read_or(lit, classes::Actor::AmbientGlow, 0u8),
        max_lights: vm.store.read_or(actor, classes::Actor::MaxLights, DEFAULT_MAX_LIGHTS),
    }
}

pub fn lighting_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> ObjectId {
    let mut lit = actor;
    while vm.store.read_or(lit, classes::Actor::bUseLightingFromBase, false)
        && let Some(base) = vm.store.read_or(lit, classes::Actor::Base, None)
    {
        lit = base;
    }
    lit
}

pub(crate) fn object_path(vm: &Vm<impl LoaderRef>, object: ObjectId, property: impl PropertyName) -> Option<String> {
    vm.store.read_or(object, property, None).map(|found| vm.store.object(found).path.clone())
}

pub(crate) fn skin_materials(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vec<Option<SkinMaterial>> {
    vm.store.objects_of(actor, classes::Actor::Skins).map(|skin| skin.map(|skin| skin_material(vm, skin))).collect()
}

fn skin_material(vm: &Vm<impl LoaderRef>, skin: ObjectId) -> SkinMaterial {
    if let Some(color) = made_tint(vm, skin)
        && let Some(material) = object_path(vm, skin, classes::Modifier::Material)
    {
        let (two_sided, alpha_blend) = (vm.store.read_or(skin, classes::ColorModifier::RenderTwoSided, false), vm.store.read_or(skin, classes::ColorModifier::AlphaBlend, false));
        return SkinMaterial::Tinted(TintedSkin { material, color, two_sided, alpha_blend });
    }
    if vm.store.is_a(skin, Kind::Combiner)
        && vm.is_transient_object(skin)
        && let (Some(material1), Some(material2)) = (object_path(vm, skin, classes::Combiner::Material1), object_path(vm, skin, classes::Combiner::Material2))
    {
        let ops = CombineOps::of_script(
            vm.store.read_or(skin, classes::Combiner::CombineOperation, 0u8),
            vm.store.read_or(skin, classes::Combiner::AlphaOperation, 0u8),
            vm.store.read_or(skin, classes::Combiner::InvertMask, false),
            [vm.store.read_or(skin, classes::Combiner::Modulate2X, false), vm.store.read_or(skin, classes::Combiner::Modulate4X, false)],
        );
        return SkinMaterial::Combined(CombinedSkin { material1, material2, mask: object_path(vm, skin, classes::Combiner::Mask), ops });
    }
    SkinMaterial::Path(vm.store.object(skin).path.clone())
}

fn made_tint(vm: &Vm<impl LoaderRef>, skin: ObjectId) -> Option<[u8; 4]> {
    (vm.store.is_a(skin, Kind::ColorModifier) && vm.is_transient_object(skin)).then(|| vm.store.color_of(skin, classes::ColorModifier::Color)).flatten()
}

pub fn actor_look(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> u64 {
    let skins = vm.store.objects_of(actor, classes::Actor::Skins).map(|skin| skin.map(|skin| (skin, made_tint(vm, skin))));
    let draw_type = drawn_type(vm, actor).map_or(0, |draw_type| draw_type as u8);
    let unlit = vm.store.read_or(lighting_actor(vm, actor), classes::Actor::bUnlit, false);
    let meshes = [vm.store.read_or(actor, classes::Actor::Mesh, None), vm.store.read_or(actor, classes::Actor::StaticMesh, None)].map(|mesh| mesh.map(|mesh| (mesh, None)));
    let lods = vm.static_mesh_lods(actor).into_iter().map(|(distance, mesh)| Some((distance.to_bits(), mesh)));
    look_key(meshes.into_iter().chain(skins), draw_type, unlit) ^ look_key(lods, draw_type, unlit)
}

pub fn actor_scale(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vector {
    let draw_scale = draw_scale(vm, actor);
    vm.store.vector(actor, classes::Actor::DrawScale3D).map(|s| s * draw_scale)
}

fn draw_scale(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> f32 {
    vm.store.read_or(actor, classes::Actor::DrawScale, 1.0)
}

pub fn look_key<T: std::hash::Hash>(objects: impl IntoIterator<Item = Option<T>>, draw_type: u8, unlit: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = rustc_hash::FxHasher::default();
    for object in objects {
        object.hash(&mut hasher);
    }
    (draw_type, unlit).hash(&mut hasher);
    hasher.finish()
}

pub fn skeletal_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<SkeletalActor> {
    let mesh = drawn_path(vm, actor, EDrawType::Mesh, classes::Actor::Mesh)?;
    let (location, rotation, scale, pre_pivot) = actor_placement(vm, actor);
    Some(SkeletalActor {
        object: actor,
        attached_to: attached_bone(vm, actor).map(|(base, bone)| (base, vm.store.name(bone).to_owned())),
        relative_location: vm.store.vector(actor, classes::Actor::RelativeLocation),
        relative_rotation: vm.store.rotator_of(actor, classes::Actor::RelativeRotation),
        mesh,
        location,
        rotation,
        scale,
        pre_pivot,
        skins: skin_materials(vm, actor),
        lighting: actor_lighting(vm, actor),
    })
}

/// Retail draws a vertex mesh only while the actor has a `Texture` or its zone or level an environment map.
pub fn vertex_mesh_gated(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> bool {
    let Some(mesh) = vm.store.read_or(actor, classes::Actor::Mesh, None).filter(|_| drawn_type(vm, actor) == Some(EDrawType::Mesh)) else { return false };
    if !vm.store.is_a(mesh, VERT_MESH_CLASS) && !vm.stub_is_a(mesh, VERT_MESH_CLASS) {
        return false;
    }
    let maps = [vm.zone_at(vm.store.location(actor)), vm.level()].map(|info| info.and_then(|info| vm.store.read_or(info, classes::ZoneInfo::EnvironmentMap, None)));
    !vertex_draw_gate_open(vm.store.read_or(actor, classes::Actor::Texture, None), maps)
}

fn vertex_draw_gate_open(texture: Option<ObjectId>, environment_maps: [Option<ObjectId>; 2]) -> bool {
    texture.is_some() || environment_maps.iter().any(Option::is_some)
}

fn drawn_type(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<EDrawType> {
    // A corona actor shows its corona alone in a game, never its mesh or sprite, as retail does.
    vm.draw_type_of(actor).filter(|_| !vm.store.read_or(actor, classes::Actor::bCorona, false))
}

fn drawn_path(vm: &Vm<impl LoaderRef>, actor: ObjectId, draw_type: EDrawType, property: impl PropertyName) -> Option<String> {
    if drawn_type(vm, actor) != Some(draw_type) || vm.store.is_deleted(actor) {
        return None;
    }
    object_path(vm, actor, property)
}

fn hidden_static(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> bool {
    vm.store.read_or(actor, classes::Actor::bHidden, false) && vm.store.read_or(actor, classes::Actor::bStatic, false)
}

fn actor_placement(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> (Vector, Rotator, Vector, Vector) {
    let (location, rotation) = location_rotation(vm, actor);
    (location, rotation, actor_scale(vm, actor), vm.store.vector(actor, classes::Actor::PrePivot))
}

#[derive(Clone, PartialEq)]
pub struct BoneAttachment {
    pub base: ObjectId,
    pub bone: Arc<str>,
    pub bone_id: NameId,
    pub relative_location: Vector,
    pub relative_rotation: Rotator,
}

fn attached_bone(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<(ObjectId, NameId)> {
    match (vm.store.get(actor, classes::Actor::Base), vm.store.get(actor, classes::Actor::AttachmentBone)) {
        (Some(Value::Object(Some(base))), Some(Value::Name(bone))) if bone != NameId::NONE => Some((base, bone)),
        _ => None,
    }
}

pub fn bone_attachment(vm: &Vm<impl LoaderRef>, actor: ObjectId, names: &mut FxHashMap<NameId, Arc<str>>) -> Option<BoneAttachment> {
    let (base, bone_id) = attached_bone(vm, actor)?;
    let bone = names.entry(bone_id).or_insert_with(|| Arc::from(vm.store.name(bone_id).to_ascii_lowercase()));
    Some(BoneAttachment {
        base,
        bone: Arc::clone(bone),
        bone_id,
        relative_location: vm.store.vector(actor, classes::Actor::RelativeLocation),
        relative_rotation: vm.store.rotator_of(actor, classes::Actor::RelativeRotation),
    })
}

#[derive(Clone)]
#[expect(clippy::struct_excessive_bools, reason = "independent retail flags of one placed mesh")]
pub struct MeshActor {
    pub static_mesh: String,
    pub location: Vector,
    pub rotation: Rotator,
    pub scale: Vector,
    pub pre_pivot: Vector,
    pub instance: Option<String>,
    pub lighting: ActorLighting,
    pub blocks: bool,
    pub forced_zone_tag: Option<NameId>,
    pub skins: Vec<Option<SkinMaterial>>,
    pub object: ObjectId,
    pub movable: bool,
    pub accepts_projectors: bool,
    pub special_lit: bool,
    pub baked: bool,
    pub lod: Option<(Arc<[(f32, usize)]>, Vec<String>)>,
}

fn static_mesh_lod(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<(Arc<[(f32, usize)]>, Vec<String>)> {
    let own = vm.store.read_or(actor, classes::Actor::StaticMesh, None);
    let mut meshes: Vec<ObjectId> = Vec::new();
    let entries: Arc<[(f32, usize)]> = vm
        .static_mesh_lods(actor)
        .into_iter()
        .map(|(distance, mesh)| {
            let level = mesh.filter(|&mesh| Some(mesh) != own).map_or(0, |mesh| {
                1 + meshes.iter().position(|&known| known == mesh).unwrap_or_else(|| {
                    meshes.push(mesh);
                    meshes.len() - 1
                })
            });
            (distance, level)
        })
        .collect();
    (!meshes.is_empty()).then(|| (entries, meshes.iter().map(|&mesh| vm.store.object(mesh).path.clone()).collect()))
}

pub fn mesh_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<MeshActor> {
    let static_mesh = drawn_path(vm, actor, EDrawType::StaticMesh, classes::Actor::StaticMesh).filter(|_| !hidden_static(vm, actor))?;
    let (location, rotation, scale, pre_pivot) = actor_placement(vm, actor);
    let light_changed = vm.store.read_or(actor, classes::Actor::bLightChanged, false);
    Some(MeshActor {
        static_mesh,
        location,
        rotation,
        scale,
        pre_pivot,
        instance: object_path(vm, actor, classes::Actor::StaticMeshInstance).filter(|_| !light_changed),
        lighting: actor_lighting(vm, actor),
        blocks: vm.store.read_or(actor, classes::Actor::bCollideActors, false) && vm.store.read_or(actor, classes::Actor::bBlockActors, false),
        forced_zone_tag: Some(vm.store.read_or(actor, classes::Actor::ForcedVisibilityZoneTag, NameId::NONE)).filter(|&tag| tag != NameId::NONE),
        skins: skin_materials(vm, actor),
        object: actor,
        movable: !vm.store.read_or(actor, classes::Actor::bStatic, false),
        accepts_projectors: vm.store.read_or(actor, classes::Actor::bAcceptsProjectors, false),
        special_lit: vm.store.read_or(actor, classes::Actor::bSpecialLit, false),
        baked: vm.store.read_or(actor, classes::Actor::bStatic, false) && !light_changed,
        lod: static_mesh_lod(vm, actor),
    })
}

pub struct SpriteActor {
    pub object: ObjectId,
    pub texture: String,
    pub location: Vector,
    pub scale: Vector,
    pub style: Option<ERenderStyle>,
    pub hidden: bool,
}

pub fn sprite_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<SpriteActor> {
    let texture = drawn_path(vm, actor, EDrawType::Sprite, classes::Actor::Texture).filter(|_| !hidden_static(vm, actor))?;
    Some(SpriteActor {
        object: actor,
        texture,
        location: vm.store.location(actor),
        scale: actor_scale(vm, actor),
        style: ERenderStyle::from_byte(vm.store.read_or(actor, classes::Actor::Style, 1)),
        hidden: vm.store.read_or(actor, classes::Actor::bHidden, false),
    })
}

pub fn warp_coords(vm: &Vm<impl LoaderRef>, warp: ObjectId) -> [Vector; 4] {
    p2_unreal::coords_of(vm.store.get(warp, classes::WarpZoneInfo::WarpCoords).as_ref())
}

pub fn location_rotation(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> (Vector, Rotator) {
    (vm.store.location(actor), vm.store.rotation(actor))
}

pub fn mesh_light(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<MeshLight> {
    (vm.store.read_or(actor, classes::Actor::LightType, 0u8) != 0 && !vm.store.is_deleted(actor)).then(|| light_values(vm, actor))
}

pub fn light_values(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> MeshLight {
    let (location, rotation) = location_rotation(vm, actor);
    MeshLight {
        location,
        rotation,
        light_type: p2_render_cpu::LightType::from_byte(vm.store.read_or(actor, classes::Actor::LightType, 0u8)),
        period: vm.store.read_or(actor, classes::Actor::LightPeriod, 0u8),
        phase: vm.store.read_or(actor, classes::Actor::LightPhase, 0u8),
        intensity: 1.0,
        effect: p2_render_cpu::LightEffect::from_byte(vm.store.read_or(actor, classes::Actor::LightEffect, 0u8)),
        brightness: vm.store.read_or(actor, classes::Actor::LightBrightness, 0.0),
        hue: vm.store.read_or(actor, classes::Actor::LightHue, 0u8),
        saturation: vm.store.read_or(actor, classes::Actor::LightSaturation, 0u8),
        radius: vm.store.read_or(actor, classes::Actor::LightRadius, 0.0),
        cone: vm.store.read_or(actor, classes::Actor::LightCone, 0u8),
        dynamic: vm.store.read_or(actor, classes::Actor::bDynamicLight, false),
        changed: !vm.store.read_or(actor, classes::Actor::bDynamicLight, false) && vm.store.read_or(actor, classes::Actor::bLightChanged, false),
        special_lit: vm.store.read_or(actor, classes::Actor::bSpecialLit, false),
        corona: if is_corona(vm, actor) { CORONA_SIZE * draw_scale(vm, actor) } else { 0.0 },
    }
}

pub fn zone_ambient(vm: &Vm<impl LoaderRef>, zone: ObjectId) -> [f32; 3] {
    hsv_color(vm.store.read_or(zone, classes::ZoneInfo::AmbientHue, 0u8), vm.store.read_or(zone, classes::ZoneInfo::AmbientSaturation, 0u8), vm.store.read_or(zone, classes::ZoneInfo::AmbientBrightness, 0u8))
}

pub fn zone_fog(vm: &Vm<impl LoaderRef>, zone: ObjectId) -> Option<ZoneFog> {
    if !vm.store.read_or(zone, (classes::ZoneInfo::bDistanceFog, classes::PhysicsVolume::bDistanceFog), false) {
        return None;
    }
    let color = vm.store.color_of(zone, (classes::ZoneInfo::DistanceFogColor, classes::PhysicsVolume::DistanceFogColor)).map_or([0; 3], |[r, g, b, _]| [r, g, b]);
    let start = vm.store.read_or(zone, (classes::ZoneInfo::DistanceFogStart, classes::PhysicsVolume::DistanceFogStart), 0.0);
    let end = vm.store.read_or(zone, (classes::ZoneInfo::DistanceFogEnd, classes::PhysicsVolume::DistanceFogEnd), 0.0);
    Some(ZoneFog { color, start, end, clear: vm.store.read_or(zone, classes::ZoneInfo::bClearToFogColor, false) })
}

pub struct AmbientActor {
    pub sound: ObjectId,
    pub location: Vector,
    pub radius: f32,
    pub volume: f32,
    pub pitch: f32,
    pub attached: bool,
    pub occlusion: p2_unreal::ESoundOcclusion,
}

pub fn ambient_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<AmbientActor> {
    let Some(Value::Object(Some(sound))) = vm.store.get(actor, classes::Actor::AmbientSound) else { return None };
    if vm.store.is_deleted(actor) {
        return None;
    }
    let radius = vm.store.read_or(actor, classes::Actor::SoundRadius, 0.0);
    Some(AmbientActor {
        sound,
        location: vm.store.location(actor),
        radius,
        volume: f32::from(vm.store.read_or(actor, classes::Actor::SoundVolume, 128u8)) / 255.0,
        pitch: f32::from(vm.store.read_or(actor, classes::Actor::SoundPitch, 64u8)) / 64.0,
        attached: false,
        occlusion: p2_unreal::ESoundOcclusion::from_byte(vm.store.read_or(actor, classes::Actor::SoundOcclusion, 0u8)),
    })
}

pub struct EmitterActor {
    pub settings: EmitterSettings,
    pub emitters: Vec<(EmitterProperties, Option<String>)>,
    pub objects: Vec<ObjectId>,
    pub meshes: Vec<Option<String>>,
    pub name: String,
    pub liquid: Option<LiquidRole>,
    pub blast: Option<(f32, f32)>,
    pub tag: NameId,
    /// Static or no-delete: the game refuses to destroy it, so it keeps ticking after its emitters end.
    pub undeletable: bool,
}

pub fn emitter_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<EmitterActor> {
    let objects = emitter_objects(vm, actor);
    if objects.is_empty() || vm.store.is_deleted(actor) {
        return None;
    }
    let meshes = objects.iter().map(|&emitter| object_path(vm, emitter, classes::MeshEmitter::StaticMesh)).collect();
    let emitters = objects.iter().map(|&emitter| emitter_look(vm, emitter)).collect();
    let settings = emitter_settings(vm, actor);
    let (radius, force) = (vm.store.read_or(actor, Prop::ExplosionRadius, 0.0), vm.store.read_or(actor, Prop::ExplosionMag, 0.0));
    let blast = (radius > 0.0 && force > 0.0).then_some((radius, force));
    let undeletable = vm.store.read_or(actor, classes::Actor::bStatic, false) || vm.store.read_or(actor, classes::Actor::bNoDelete, false);
    Some(EmitterActor { settings, emitters, objects, meshes, name: vm.store.object(actor).path.clone(), liquid: liquid_role(|kind| vm.store.is_a(actor, kind)), blast, tag: vm.store.read_or(actor, classes::Actor::Tag, NameId::NONE), undeletable })
}

pub fn emitter_settings(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> EmitterSettings {
    vm.read_ordered(actor, "EmitterSettings", |get| EmitterSettings::from_lookup(|name: &str| get(name).as_ref().map(|value| property_value(vm, value))))
}

fn liquid_role(is_a: impl Fn(Kind) -> bool) -> Option<LiquidRole> {
    [
        (Kind::FluidPuddle, LiquidRole::Puddle),
        (Kind::FluidFlowTrail, LiquidRole::Flow),
        (Kind::FluidTrail, LiquidRole::Trail),
        (Kind::FluidDripTrail, LiquidRole::Trail),
        (Kind::FluidDripFeeder, LiquidRole::Drip),
        (Kind::FluidFeeder, LiquidRole::Stream),
        (Kind::FluidSplashEmitter, LiquidRole::Splash),
    ]
    .into_iter()
    .find_map(|(kind, role)| is_a(kind).then_some(role))
}

pub fn emitter_properties(vm: &Vm<impl LoaderRef>, emitter: ObjectId) -> EmitterProperties {
    let kind = [(Kind::StripEmitter, EmitterKind::Strip), (Kind::SuperSpriteEmitter, EmitterKind::SuperSprite), (Kind::MeshEmitter, EmitterKind::Mesh), (Kind::BeamEmitter, EmitterKind::Beam), (Kind::SparkEmitter, EmitterKind::Spark)]
        .into_iter()
        .find_map(|(class, kind)| vm.store.is_a(emitter, class).then_some(kind))
        .unwrap_or(EmitterKind::Sprite);
    let properties = vm.read_ordered(emitter, "EmitterProperties", |get| {
        EmitterProperties::from_lookup(|name: &str| get(name).as_ref().map(|value| property_value(vm, value)))
    });
    EmitterProperties { kind, ..properties }
}

pub fn emitter_look(vm: &Vm<impl LoaderRef>, emitter: ObjectId) -> (EmitterProperties, Option<String>) {
    (emitter_properties(vm, emitter), object_path(vm, emitter, classes::ParticleEmitter::Texture))
}

pub fn emitters_disabled(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vec<bool> {
    vm.store.objects_of(actor, classes::Emitter::Emitters).flatten().map(|emitter| vm.store.read_or(emitter, classes::ParticleEmitter::Disabled, false)).collect()
}

pub fn emitter_objects(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vec<ObjectId> {
    vm.store.objects_of(actor, classes::Emitter::Emitters).flatten().collect()
}

fn property_value(vm: &Vm<impl LoaderRef>, value: &Value) -> PropertyValue {
    match value {
        &Value::Byte(v) => PropertyValue::Int(i32::from(v)),
        &Value::Int(v) => PropertyValue::Int(v),
        &Value::Bool(v) => PropertyValue::Bool(v),
        &Value::Float(v) => PropertyValue::Float(v),
        Value::Struct(members) => PropertyValue::Struct(members.iter().map(|member| property_value(vm, member)).collect()),
        &Value::Vector(v) => PropertyValue::Struct(<[f32; 3]>::from(v).map(PropertyValue::Float).to_vec()),
        &Value::Rotator(r) => PropertyValue::Struct(<[i32; 3]>::from(r).map(PropertyValue::Int).to_vec()),
        Value::Array(items) => PropertyValue::Array(items.iter().map(|item| property_value(vm, item)).collect()),
        &Value::Object(object) => PropertyValue::Object(object.map(|object| vm.store.object(object).path.clone())),
        &Value::Name(name) => PropertyValue::Name(vm.store.name(name).to_owned()),
        _ => PropertyValue::Int(0),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectorBlending {
    None = 0,
    Modulate = 1,
    AlphaBlend = 2,
    Add = 3,
}

impl ProjectorBlending {
    fn from_byte(op: u8) -> Self {
        match op {
            1 => Self::Modulate,
            2 => Self::AlphaBlend,
            3 => Self::Add,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectTargets(pub u8);

pub struct ProjectorActor {
    pub texture: String,
    pub location: Vector,
    pub rotation: Rotator,
    pub draw_scale: f32,
    pub max_trace: i32,
    pub fov: i32,
    pub blending: ProjectorBlending,
    pub material_blending: ProjectorBlending,
    pub targets: ProjectTargets,
    pub tagged: bool,
    pub follows: Option<ObjectId>,
    pub life: f32,
    pub gradient: Option<String>,
    pub bsp_clip: p2_unreal::projector::BspClip,
    pub particles: Option<NameId>,
}

pub const PROJECT_BSP: u8 = 1;
pub const PROJECT_TERRAIN: u8 = 2;
pub const PROJECT_STATIC_MESH: u8 = 4;
pub const PROJECT_ACTOR: u8 = 8;
pub const PROJECT_ON_UNLIT: u8 = 16;

pub fn projector_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<ProjectorActor> {
    if !vm.store.is_a(actor, Kind::Projector) || vm.store.is_deleted(actor) {
        return None;
    }
    let texture = object_path(vm, actor, classes::Projector::ProjTexture)?;
    let (location, rotation) = location_rotation(vm, actor);
    Some(ProjectorActor {
        texture,
        location,
        rotation,
        draw_scale: draw_scale(vm, actor),
        max_trace: vm.store.read_or(actor, classes::Projector::MaxTraceDistance, 1000),
        fov: vm.store.read_or(actor, classes::Projector::FOV, 0),
        life: match vm.store.read_or(actor, classes::Actor::LifeSpan, 0.0) {
            life if life > 0.0 => life,
            _ => vm.store.read_or(actor, Prop::UseLife, 0.0),
        },
        blending: ProjectorBlending::from_byte(vm.store.read_or(actor, classes::Projector::FrameBufferBlendingOp, ProjectorBlending::Modulate as u8)),
        material_blending: ProjectorBlending::from_byte(vm.store.read_or(actor, classes::Projector::MaterialBlendingOp, 0u8)),
        targets: ProjectTargets([
            (classes::Projector::bProjectBSP, true, PROJECT_BSP),
            (classes::Projector::bProjectTerrain, true, PROJECT_TERRAIN),
            (classes::Projector::bProjectStaticMesh, true, PROJECT_STATIC_MESH),
            (classes::Projector::bProjectActor, true, PROJECT_ACTOR),
            (classes::Projector::bProjectOnUnlit, false, PROJECT_ON_UNLIT),
        ]
        .into_iter()
        .filter(|&(property, default, _)| vm.store.read_or(actor, property, default))
        .fold(0, |bits, (_, _, bit)| bits | bit)),
        tagged: vm.store.read_or(actor, classes::Projector::ProjectTag, NameId::NONE) != NameId::NONE,
        follows: vm.projector_follows(actor),
        gradient: vm.store.read_or(actor, classes::Projector::bGradient, false).then(|| object_path(vm, actor, classes::Projector::GradientTexture)).flatten(),
        bsp_clip: p2_unreal::projector::BspClip::of(vm.store.read_or(actor, classes::Projector::bClipBSP, false)),
        particles: vm.store.read_or(actor, classes::Projector::bProjectParticles, false).then(|| vm.store.read_or(actor, classes::Projector::ProjectTag, NameId::NONE)),
    })
}

#[cfg(test)]
mod tests {
    use super::{CombineOps, CombinedSkin, EDrawType, Kind, LiquidRole, SkinMaterial, TintedSkin, Value, Vm, actor_look, classes, corona_actor, liquid_role, look_key, skin_material, sprite_actor, vertex_draw_gate_open};
    use p2_test_package::{PackageBuilder, PropertyType};

    #[test]
    fn a_combiner_a_script_made_crosses_by_its_parts_and_a_package_skin_by_its_path() {
        let mut package = PackageBuilder::new("Fists");
        let combiner = package.class("Combiner", None);
        for (name, kind) in [("Material1", PropertyType::Object), ("Material2", PropertyType::Object), ("CombineOperation", PropertyType::Byte)] {
            package.property(combiner, name, kind, 0);
        }
        let dir = package.write_to_temp("run-time-combiner").expect("the package is written");
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).expect("the folder is read");
        loader.load("Fists").expect("the package loads");
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fists", "Combiner").expect("the class is found");
        let made = vm.new_object(class, None);
        let (hands, blood) = (vm.stub("Skins.Hands", "Texture"), vm.stub("Skins.Blood", "Texture"));
        vm.store.set(made, classes::Combiner::Material1, Value::Object(Some(hands)));
        vm.store.set(made, classes::Combiner::Material2, Value::Object(Some(blood)));
        vm.store.set(made, classes::Combiner::CombineOperation, Value::Byte(2));

        let ops = CombineOps::of_script(2, 0, false, [false; 2]);
        let parts = CombinedSkin { material1: "Skins.Hands".into(), material2: "Skins.Blood".into(), mask: None, ops };
        assert_eq!(skin_material(&vm, made), SkinMaterial::Combined(parts));
        assert_eq!(skin_material(&vm, hands), SkinMaterial::Path("Skins.Hands".into()));
    }

    #[test]
    fn a_color_modifier_a_script_made_crosses_with_its_color_and_material() {
        let mut package = PackageBuilder::new("Ghost");
        let color = package.struct_type("Color");
        for member in ["B", "G", "R", "A"] {
            package.property(color, member, PropertyType::Byte, 0);
        }
        let modifier = package.class("Modifier", None);
        package.property(modifier, "Material", PropertyType::Object, 0);
        let tint = package.class("ColorModifier", Some(modifier));
        package.property(tint, "Color", PropertyType::Struct(color), 0);
        package.property(tint, "AlphaBlend", PropertyType::Bool, 0);
        let dir = package.write_to_temp("run-time-color-modifier").expect("the package is written");
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).expect("the folder is read");
        loader.load("Ghost").expect("the package loads");
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Ghost", "ColorModifier").expect("the class is found");
        let made = vm.new_object(class, None);
        let skin = vm.stub("Skins.Gary", "Texture");
        vm.store.set(made, classes::Modifier::Material, Value::Object(Some(skin)));
        vm.store.set(made, classes::ColorModifier::AlphaBlend, Value::Bool(true));

        let tinted = TintedSkin { material: "Skins.Gary".into(), color: [0; 4], two_sided: false, alpha_blend: true };
        assert_eq!(skin_material(&vm, made), SkinMaterial::Tinted(tinted));
    }

    #[test]
    fn a_corona_actor_draws_its_corona_without_a_light_type_and_never_its_sprite() {
        let mut package = PackageBuilder::new("Bulbs");
        let actor = package.class("Actor", None);
        for (name, kind) in [("DrawType", PropertyType::Byte), ("bCorona", PropertyType::Bool), ("Texture", PropertyType::Object)] {
            package.property(actor, name, kind, 0);
        }
        package.array_property(actor, "Skins", PropertyType::Object, 0);
        let dir = package.write_to_temp("corona-actor-sprite").expect("the package is written");
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).expect("the folder is read");
        loader.load("Bulbs").expect("the package loads");
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Bulbs", "Actor").expect("the class is found");
        let bulb = vm.new_object(class, None);
        let (icon, flare) = (vm.stub("Engine.S_Light", "Texture"), vm.stub("LensFlar.flare7", "Texture"));
        vm.store.set(bulb, classes::Actor::DrawType, Value::Byte(EDrawType::Sprite as u8));
        vm.store.set(bulb, classes::Actor::Texture, Value::Object(Some(icon)));
        vm.store.set(bulb, classes::Actor::Skins, Value::Array(vec![Value::Object(Some(flare))]));
        assert!(sprite_actor(&vm, bulb).is_some() && corona_actor(&vm, bulb).is_none());
        let plain_look = actor_look(&vm, bulb);

        vm.store.set(bulb, classes::Actor::bCorona, Value::Bool(true));
        assert!(sprite_actor(&vm, bulb).is_none());
        assert_eq!(corona_actor(&vm, bulb).map(|corona| corona.texture), Some("LensFlar.flare7".to_owned()));
        assert_ne!(actor_look(&vm, bulb), plain_look);
    }

    #[test]
    fn each_fluid_class_draws_as_its_role() {
        let role = |ancestors: &[Kind]| liquid_role(|kind| ancestors.contains(&kind));
        assert_eq!(role(&[Kind::FluidPuddle]), Some(LiquidRole::Puddle));
        assert_eq!(role(&[Kind::FluidTrail]), Some(LiquidRole::Trail));
        assert_eq!(role(&[Kind::FluidFlowTrail, Kind::FluidTrail]), Some(LiquidRole::Flow));
        assert_eq!(role(&[Kind::FluidDripTrail]), Some(LiquidRole::Trail));
        assert_eq!(role(&[Kind::FluidDripFeeder, Kind::FluidFeeder]), Some(LiquidRole::Drip));
        assert_eq!(role(&[Kind::FluidFeeder]), Some(LiquidRole::Stream));
        assert_eq!(role(&[Kind::FluidSplashEmitter]), Some(LiquidRole::Splash));
        assert_eq!(role(&[Kind::Emitter]), None);
    }

    #[test]
    fn a_vertex_mesh_draws_with_a_texture_or_either_environment_map_and_not_without() {
        let set = Some(p2_unreal::ObjectId::from_index(3));
        assert!(!vertex_draw_gate_open(None, [None, None]));
        assert!(vertex_draw_gate_open(set, [None, None]));
        assert!(vertex_draw_gate_open(None, [set, None]));
        assert!(vertex_draw_gate_open(None, [None, set]));
    }

    #[test]
    fn look_key_changes_with_what_the_model_is_built_from() {
        let body = [Some(1u32), None, Some(10), Some(11)];
        let key = look_key(body, 2, false);
        assert_eq!(key, look_key(body, 2, false));
        assert_ne!(key, look_key([Some(1u32), None, Some(12), Some(11)], 2, false));
        assert_ne!(key, look_key([Some(2u32), None, Some(10), Some(11)], 2, false));
        assert_ne!(key, look_key([Some(1u32), None, Some(10)], 2, false));
        assert_ne!(key, look_key(body, 2, true));
    }
}
