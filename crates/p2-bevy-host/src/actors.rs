use std::sync::Arc;

use p2_assets::EDrawType;
use p2_math::{Rotator, Vector};
use p2_render_cpu::{MeshLight, MeshPlacement, hsv_color};
use rustc_hash::FxHashMap;

use p2_render::lighting::actor_light::{ActorLighting, DEFAULT_MAX_LIGHTS, LightPick};
use p2_render::effects::particle_frame::LiquidRole;
use p2_render::world::level::{CombinedSkin, SkinMaterial, TintedSkin};
use p2_render::world::scene::ZoneFog;
use p2_particles::{EmitterKind, EmitterProperties, EmitterSettings, PropertyValue, RangeVector};
use p2_unreal::{ClassId, ERenderStyle, Kind, LoaderRef, NameId, ObjectId, Prop, PropertyName, Value, Vm};
use p2_unreal::classes;
use crate::emitter_changes::EmitterSlots;

mod fluid;
pub(crate) use fluid::{FluidActor, fluid_actor};

const TEXTURE_CLASS: &str = "Texture";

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
    let lit = vm.lighting_actor(actor);
    ActorLighting {
        unlit: vm.store.read_or(lit, classes::Actor::bUnlit, false),
        glow: vm.store.read_or(lit, classes::Actor::AmbientGlow, 0u8),
        max_lights: vm.store.read_or(actor, classes::Actor::MaxLights, DEFAULT_MAX_LIGHTS),
    }
}

pub(crate) fn object_path(vm: &Vm<impl LoaderRef>, object: ObjectId, property: impl PropertyName) -> Option<String> {
    vm.store.read_or(object, property, None).map(|found| vm.store.object(found).path.clone())
}

pub(crate) fn skin_materials(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vec<Option<SkinMaterial>> {
    vm.store.objects_of(actor, classes::Actor::Skins).map(|skin| skin.map(|skin| skin_material(vm, vm.draw_skin(skin)))).collect()
}

pub(crate) fn class_model(vm: &Vm<impl LoaderRef>, class: ClassId) -> Option<(EDrawType, String, Vec<Option<SkinMaterial>>)> {
    let Some(Value::Byte(draw)) = vm.store.default_value(class, classes::Actor::DrawType) else { return None };
    let draw = EDrawType::from_byte(draw)?;
    let property = match draw {
        EDrawType::StaticMesh => classes::Actor::StaticMesh,
        EDrawType::Mesh => classes::Actor::Mesh,
        _ => return None,
    };
    let Some(Value::Object(Some(mesh))) = vm.store.default_value(class, property) else { return None };
    let skins = match vm.store.default_value(class, classes::Actor::Skins) {
        Some(Value::Array(skins)) => skins.into_iter().map(|skin| match skin {
            Value::Object(skin) => skin.map(|skin| skin_material(vm, vm.draw_skin(skin))),
            _ => None,
        }).collect(),
        _ => Vec::new(),
    };
    Some((draw, vm.store.object(mesh).path.clone(), skins))
}

pub(crate) fn skin_material(vm: &Vm<impl LoaderRef>, skin: p2_unreal::DrawSkin) -> SkinMaterial {
    use p2_unreal::DrawSkin;
    let path = |id| vm.store.object(id).path.clone();
    match skin {
        DrawSkin::Material(id) => SkinMaterial::Path(path(id)),
        DrawSkin::Constant { color, two_sided, alpha_blend } => SkinMaterial::Constant { color, two_sided, alpha_blend },
        DrawSkin::Tinted { material, color, two_sided, alpha_blend } => SkinMaterial::Tinted(TintedSkin { material: path(material), color, two_sided, alpha_blend }),
        DrawSkin::Combined { material1, material2, mask, ops } => SkinMaterial::Combined(CombinedSkin { material1: path(material1), material2: path(material2), mask: mask.map(path), ops }),
    }
}

pub fn actor_look(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> u64 {
    use std::hash::BuildHasher;
    let skins = vm.store.objects_of(actor, classes::Actor::Skins).map(|skin| skin.map(|skin| vm.live_skin(skin)));
    let draw_type = match vm.drawn_type(actor) {
        Some(EDrawType::StaticMesh | EDrawType::Sprite) if hidden_static(vm, actor) => 0,
        Some(kind) => kind as u8,
        None => 0,
    };
    let unlit = vm.store.read_or(vm.lighting_actor(actor), classes::Actor::bUnlit, false);
    let meshes = [vm.store.read_or(actor, classes::Actor::Mesh, None), vm.store.read_or(actor, classes::Actor::StaticMesh, None)].map(|mesh| mesh.map(p2_unreal::DrawSkin::Material));
    let lods = vm.static_mesh_lods(actor).into_iter().map(|(distance, mesh)| Some((distance.to_bits(), mesh)));
    let surface = (draw_type == EDrawType::StaticMesh as u8).then(|| {
        let fixed = vm.store.read_or(actor, classes::Actor::bStatic, false);
        let unshadowed = fixed && !vm.store.read_or(actor, classes::Actor::bShadowCast, false);
        let lighting = (!unlit).then(|| mesh_light_sources(vm, actor, fixed));
        (unshadowed, lighting, vm.forced_view_zones(actor))
    });
    rustc_hash::FxBuildHasher.hash_one((look_key(meshes.into_iter().chain(skins), draw_type, unlit), look_key(lods, draw_type, unlit), surface))
}

pub fn actor_scale(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vector {
    let draw_scale = draw_scale(vm, actor);
    vm.store.vector(actor, classes::Actor::DrawScale3D).map(|s| s * draw_scale)
}

pub(crate) fn mirrored_scale(scale: Vector) -> bool {
    scale.x * scale.y * scale.z < 0.0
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
        attached_to: vm.bone_attachment(actor).map(|(base, bone)| (base, vm.store.name(bone).to_owned())),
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

pub fn vertex_mesh_gated(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> bool {
    if vm.drawn_type(actor) != Some(EDrawType::Mesh) || vm.vertex_mesh(actor).is_none() {
        return false;
    }
    let maps = [vm.zone_at(vm.store.location(actor)), vm.level()].map(|info| info.and_then(|info| vm.store.read_or(info, classes::ZoneInfo::EnvironmentMap, None)));
    !vertex_draw_gate_open(vm.store.read_or(actor, classes::Actor::Texture, None), maps)
}

fn vertex_draw_gate_open(texture: Option<ObjectId>, environment_maps: [Option<ObjectId>; 2]) -> bool {
    texture.is_some() || environment_maps.iter().any(Option::is_some)
}

fn drawn_path(vm: &Vm<impl LoaderRef>, actor: ObjectId, draw_type: EDrawType, property: impl PropertyName) -> Option<String> {
    if vm.drawn_type(actor) != Some(draw_type) || vm.store.is_deleted(actor) {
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

pub fn bone_attachment(vm: &Vm<impl LoaderRef>, actor: ObjectId, names: &mut FxHashMap<NameId, Arc<str>>) -> Option<BoneAttachment> {
    let (base, bone_id) = vm.bone_attachment(actor)?;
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
pub struct MeshActor {
    pub static_mesh: String,
    pub location: Vector,
    pub rotation: Rotator,
    pub scale: Vector,
    pub pre_pivot: Vector,
    pub instance: Option<String>,
    pub lighting: ActorLighting,
    pub only_from: Option<Vec<u8>>,
    pub skins: Vec<Option<SkinMaterial>>,
    pub object: ObjectId,
    pub movable: bool,
    pub accepts_projectors: bool,
    pub pick: LightPick,
    pub lod: Option<(Arc<[(f32, usize)]>, Vec<String>)>,
    pub shadow_cast: bool,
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

fn mesh_light_sources(vm: &Vm<impl LoaderRef>, actor: ObjectId, fixed: bool) -> (LightPick, Option<ObjectId>) {
    let changed = vm.store.read_or(actor, classes::Actor::bLightChanged, false);
    let special_lit = vm.store.read_or(actor, classes::Actor::bSpecialLit, false);
    let instance = if changed { None } else { vm.store.read_or(actor, classes::Actor::StaticMeshInstance, None) };
    (LightPick { special_lit, baked: fixed && !changed }, instance)
}

pub fn mesh_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<MeshActor> {
    let static_mesh = drawn_path(vm, actor, EDrawType::StaticMesh, classes::Actor::StaticMesh).filter(|_| !hidden_static(vm, actor))?;
    let (location, rotation, scale, pre_pivot) = actor_placement(vm, actor);
    let fixed = vm.store.read_or(actor, classes::Actor::bStatic, false);
    let (pick, instance) = mesh_light_sources(vm, actor, fixed);
    Some(MeshActor {
        static_mesh,
        location,
        rotation,
        scale,
        pre_pivot,
        instance: instance.map(|object| vm.store.object(object).path.clone()),
        lighting: actor_lighting(vm, actor),
        only_from: vm.forced_view_zones(actor),
        skins: skin_materials(vm, actor),
        object: actor,
        movable: !fixed,
        accepts_projectors: vm.store.read_or(actor, classes::Actor::bAcceptsProjectors, false),
        pick,
        lod: static_mesh_lod(vm, actor),
        shadow_cast: vm.store.read_or(actor, classes::Actor::bShadowCast, false),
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

#[derive(Clone, Copy, PartialEq)]
pub struct AmbientActor {
    pub sound: ObjectId,
    pub candidate_volume: f32,
    pub priority_volume: f32,
    pub location: Vector,
    pub radius: f32,
    pub volume: f32,
    pub pitch: f32,
    pub attached: bool,
}

pub fn ambient_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<AmbientActor> {
    let Some(Value::Object(Some(sound))) = vm.store.get(actor, classes::Actor::AmbientSound) else { return None };
    if vm.store.is_deleted(actor) {
        return None;
    }
    let radius = vm.store.read_or(actor, classes::Actor::SoundRadius, 0.0);
    let priority_volume = f32::from(vm.store.read_or(actor, classes::Actor::SoundVolume, 128u8)) / 255.0;
    let volume = if vm.store.read_or(actor, classes::Actor::LightType, 0u8) == 0 {
        priority_volume
    } else {
        priority_volume * (vm.store.read_or(actor, classes::Actor::LightBrightness, 0.0) / 255.0)
    };
    Some(AmbientActor {
        sound,
        candidate_volume: priority_volume * vm.audio().ambient_volume,
        priority_volume,
        location: vm.store.location(actor),
        radius,
        volume,
        pitch: f32::from(vm.store.read_or(actor, classes::Actor::SoundPitch, 64u8)) / 64.0,
        attached: false,
    })
}

pub struct EmitterActor {
    pub settings: EmitterSettings,
    pub emitters: Vec<(EmitterProperties, Option<String>)>,
    pub objects: Vec<ObjectId>,
    pub slots: EmitterSlots,
    pub name: String,
    pub liquid: Option<LiquidRole>,
    pub reference_width: Option<f32>,
    pub blast: Option<(f32, f32)>,
    pub tag: NameId,
    pub undeletable: bool,
}

pub fn emitter_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<EmitterActor> {
    if vm.store.is_deleted(actor) || !vm.store.is_a(actor, Kind::Emitter) {
        return None;
    }
    let (objects, slots) = EmitterSlots::collect(vm.store.objects_of(actor, classes::Emitter::Emitters));
    let emitters: Vec<_> = objects.iter().map(|&emitter| {
        let (mut properties, path) = emitter_look(vm, emitter);
        slots.remap(&mut properties);
        (properties, path)
    }).collect();
    let settings = emitter_settings(vm, actor);
    let (radius, force) = (vm.store.read_or(actor, Prop::ExplosionRadius, 0.0), vm.store.read_or(actor, Prop::ExplosionMag, 0.0));
    let blast = (radius > 0.0 && force > 0.0).then_some((radius, force));
    let undeletable = vm.store.read_or(actor, classes::Actor::bStatic, false) || vm.store.read_or(actor, classes::Actor::bNoDelete, false);
    let liquid = liquid_role(|kind| vm.store.is_a(actor, kind));
    let reference_width = match liquid {
        Some(LiquidRole::Stream | LiquidRole::Drip) => template_width(vm, actor).or_else(|| pour_width(slots.first_child(&emitters)?.0.start_size_range)),
        _ => None,
    };
    Some(EmitterActor { settings, emitters, objects, slots, name: vm.store.object(actor).path.clone(), liquid, reference_width, blast, tag: vm.store.read_or(actor, classes::Actor::Tag, NameId::NONE), undeletable })
}

fn template_width(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<f32> {
    let class = vm.store.object(actor).class?;
    let Some(Value::Array(templates)) = vm.store.default_value(class, classes::Emitter::Emitters) else { return None };
    let Some(&Value::Object(Some(template))) = templates.first() else { return None };
    let size = vm.store.get(template, classes::ParticleEmitter::StartSizeRange)?;
    pour_width(property_value(vm, &size).range_vector()?)
}

pub(crate) fn pour_width(size: RangeVector) -> Option<f32> {
    let width = size.x.center().abs();
    (width.is_finite() && width > 0.0).then_some(width)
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
    let properties = emitter_properties(vm, emitter);
    let resource = if properties.kind == EmitterKind::Mesh { classes::MeshEmitter::StaticMesh } else { classes::ParticleEmitter::Texture };
    (properties, object_path(vm, emitter, resource))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmitterDisabled {
    pub disabled: bool,
    pub revision: u32,
}

pub fn emitters_disabled(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vec<EmitterDisabled> {
    vm.store.objects_of(actor, classes::Emitter::Emitters).flatten().map(|emitter| EmitterDisabled {
        disabled: vm.store.read_or(emitter, classes::ParticleEmitter::Disabled, false),
        revision: vm.store.particle_disable_revision(emitter),
    }).collect()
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

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ProjectorBlending or Self::None {
        None = 0,
        Modulate = 1,
        AlphaBlend = 2,
        Add = 3,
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
#[path = "../../p2-tests/unit/p2-bevy-host/actors.rs"]
mod tests;
