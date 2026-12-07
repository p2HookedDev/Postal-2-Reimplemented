use std::sync::Arc;

use p2_assets::{CombineOps, EDrawType};
use p2_math::{Rotator, Vector};
use p2_render_cpu::{MeshLight, MeshPlacement, hsv_color};
use rustc_hash::FxHashMap;

use p2_render::lighting::actor_light::{ActorLighting, DEFAULT_MAX_LIGHTS};
use p2_render::effects::particle_frame::LiquidRole;
use p2_render::world::level::{CombinedSkin, SkinMaterial};
use p2_render::world::scene::ZoneFog;
use p2_particles::{EmitterKind, EmitterProperties, EmitterSettings, PropertyValue};
use p2_vm::{ERenderStyle, Kind, LoaderRef, ObjectId, Prop, Value, Vm};

const TEXTURE_CLASS: &str = "Texture";

pub fn antiportal_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<(String, MeshPlacement)> {
    if vm.draw_type_of(actor) != Some(EDrawType::AntiPortal) || vm.store.flag_of(actor, Prop::bHidden) || vm.store.is_deleted(actor) {
        return None;
    }
    let volume = object_path(vm, actor, Prop::AntiPortal)?;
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

fn corona_texture(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<ObjectId> {
    let lit = vm.store.byte_or(actor, Prop::LightType, 0) != 0;
    if !vm.store.flag_of(actor, Prop::bCorona) || !lit || vm.store.flag_of(actor, Prop::bDeleteMe) || vm.store.is_deleted(actor) {
        return None;
    }
    let texture = vm.store.objects_of(actor, Prop::Skins).next().flatten()?;
    // Textures are mostly stubs (known by reference, no class loaded): `is_a` alone rejected every corona.
    if !vm.store.is_a(texture, TEXTURE_CLASS) && !vm.stub_is_a(texture, TEXTURE_CLASS) {
        return None;
    }
    Some(texture)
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
        draw_scale3d: vm.store.vector(actor, Prop::DrawScale3D).into(),
        hue: vm.store.byte_of(actor, Prop::LightHue),
        saturation: vm.store.byte_of(actor, Prop::LightSaturation),
        sizes: vm.store.is_a(actor, Kind::Light).then(|| (vm.store.float_of(actor, Prop::MinCoronaSize), vm.store.float_of(actor, Prop::MaxCoronaSize))),
        light_radius: vm.store.float_of(actor, Prop::LightRadius),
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
        unlit: vm.store.flag_of(lit, Prop::bUnlit),
        glow: vm.store.byte_of(lit, Prop::AmbientGlow),
        max_lights: vm.store.byte_or(actor, Prop::MaxLights, DEFAULT_MAX_LIGHTS),
    }
}

/// Whose `bUnlit` and `AmbientGlow` light the actor: its base's, down the chain, while `bUseLightingFromBase` is set.
pub fn lighting_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> ObjectId {
    let mut lit = actor;
    while vm.store.flag_of(lit, Prop::bUseLightingFromBase)
        && let Some(base) = vm.store.object_of(lit, Prop::Base)
    {
        lit = base;
    }
    lit
}

pub(crate) fn object_path(vm: &Vm<impl LoaderRef>, object: ObjectId, property: Prop) -> Option<String> {
    vm.store.object_of(object, property).map(|found| vm.store.object(found).path.clone())
}

pub(crate) fn skin_materials(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vec<Option<SkinMaterial>> {
    vm.store.objects_of(actor, Prop::Skins).map(|skin| skin.map(|skin| skin_material(vm, skin))).collect()
}

/// A Combiner a script made with `new` (the fists' bloody hands) names no package export, so it crosses by its parts.
fn skin_material(vm: &Vm<impl LoaderRef>, skin: ObjectId) -> SkinMaterial {
    if vm.store.is_a(skin, Kind::Combiner)
        && vm.is_transient_object(skin)
        && let (Some(material1), Some(material2)) = (object_path(vm, skin, Prop::Material1), object_path(vm, skin, Prop::Material2))
    {
        let ops = CombineOps::of_script(
            vm.store.byte_of(skin, Prop::CombineOperation),
            vm.store.byte_of(skin, Prop::AlphaOperation),
            vm.store.flag_of(skin, Prop::InvertMask),
            [vm.store.flag_of(skin, Prop::Modulate2X), vm.store.flag_of(skin, Prop::Modulate4X)],
        );
        return SkinMaterial::Combined(CombinedSkin { material1, material2, mask: object_path(vm, skin, Prop::Mask), ops });
    }
    SkinMaterial::Path(vm.store.object(skin).path.clone())
}

pub fn actor_look(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> u64 {
    let skins = vm.store.objects_of(actor, Prop::Skins);
    let draw_type = vm.store.byte_of(actor, Prop::DrawType);
    let unlit = vm.store.flag_of(lighting_actor(vm, actor), Prop::bUnlit);
    look_key([vm.store.object_of(actor, Prop::Mesh), vm.store.object_of(actor, Prop::StaticMesh)].into_iter().chain(skins), draw_type, unlit)
}

pub fn actor_scale(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vector {
    let draw_scale = draw_scale(vm, actor);
    vm.store.vector(actor, Prop::DrawScale3D).map(|s| s * draw_scale)
}

fn draw_scale(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> f32 {
    vm.store.float_or(actor, Prop::DrawScale, 1.0)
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
    let mesh = drawn_path(vm, actor, EDrawType::Mesh, Prop::Mesh)?;
    let (location, rotation, scale, pre_pivot) = actor_placement(vm, actor);
    Some(SkeletalActor {
        object: actor,
        attached_to: attached_bone(vm, actor).map(|(base, bone)| (base, vm.store.name(bone).to_owned())),
        relative_location: vm.store.vector(actor, Prop::RelativeLocation),
        relative_rotation: vm.store.rotator_of(actor, Prop::RelativeRotation),
        mesh,
        location,
        rotation,
        scale,
        pre_pivot,
        skins: skin_materials(vm, actor),
        lighting: actor_lighting(vm, actor),
    })
}

fn drawn_path(vm: &Vm<impl LoaderRef>, actor: ObjectId, draw_type: EDrawType, property: Prop) -> Option<String> {
    if vm.draw_type_of(actor) != Some(draw_type) || vm.store.is_deleted(actor) {
        return None;
    }
    object_path(vm, actor, property)
}

fn hidden_static(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> bool {
    vm.store.flag_of(actor, Prop::bHidden) && vm.store.flag_of(actor, Prop::bStatic)
}

fn actor_placement(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> (Vector, Rotator, Vector, Vector) {
    let (location, rotation) = location_rotation(vm, actor);
    (location, rotation, actor_scale(vm, actor), vm.store.vector(actor, Prop::PrePivot))
}

#[derive(Clone, PartialEq)]
pub struct BoneAttachment {
    pub base: ObjectId,
    pub bone: Arc<str>,
    pub bone_id: p2_vm::NameId,
    pub relative_location: Vector,
    pub relative_rotation: Rotator,
}

fn attached_bone(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<(ObjectId, p2_vm::NameId)> {
    match (vm.store.get(actor, Prop::Base), vm.store.get(actor, Prop::AttachmentBone)) {
        (Some(Value::Object(Some(base))), Some(Value::Name(bone))) if bone != p2_vm::NameId::NONE => Some((base, bone)),
        _ => None,
    }
}

pub fn bone_attachment(vm: &Vm<impl LoaderRef>, actor: ObjectId, names: &mut FxHashMap<p2_vm::NameId, Arc<str>>) -> Option<BoneAttachment> {
    let (base, bone_id) = attached_bone(vm, actor)?;
    let bone = names.entry(bone_id).or_insert_with(|| Arc::from(vm.store.name(bone_id).to_ascii_lowercase()));
    Some(BoneAttachment {
        base,
        bone: Arc::clone(bone),
        bone_id,
        relative_location: vm.store.vector(actor, Prop::RelativeLocation),
        relative_rotation: vm.store.rotator_of(actor, Prop::RelativeRotation),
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
    pub forced_zone_tag: Option<p2_vm::NameId>,
    pub skins: Vec<Option<SkinMaterial>>,
    pub object: ObjectId,
    pub movable: bool,
    pub accepts_projectors: bool,
    pub special_lit: bool,
    pub baked: bool,
}

pub fn mesh_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<MeshActor> {
    let static_mesh = drawn_path(vm, actor, EDrawType::StaticMesh, Prop::StaticMesh).filter(|_| !hidden_static(vm, actor))?;
    let (location, rotation, scale, pre_pivot) = actor_placement(vm, actor);
    let light_changed = vm.store.flag_of(actor, Prop::bLightChanged);
    Some(MeshActor {
        static_mesh,
        location,
        rotation,
        scale,
        pre_pivot,
        instance: object_path(vm, actor, Prop::StaticMeshInstance).filter(|_| !light_changed),
        lighting: actor_lighting(vm, actor),
        blocks: vm.store.flag_of(actor, Prop::bCollideActors) && vm.store.flag_of(actor, Prop::bBlockActors),
        forced_zone_tag: Some(vm.store.name_of(actor, Prop::ForcedVisibilityZoneTag)).filter(|&tag| tag != p2_vm::NameId::NONE),
        skins: skin_materials(vm, actor),
        object: actor,
        movable: !vm.store.flag_of(actor, Prop::bStatic),
        accepts_projectors: vm.store.flag_of(actor, Prop::bAcceptsProjectors),
        special_lit: vm.store.flag_of(actor, Prop::bSpecialLit),
        baked: vm.store.flag_of(actor, Prop::bStatic) && !light_changed,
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
    let texture = drawn_path(vm, actor, EDrawType::Sprite, Prop::Texture).filter(|_| !hidden_static(vm, actor))?;
    Some(SpriteActor {
        object: actor,
        texture,
        location: vm.store.location(actor),
        scale: actor_scale(vm, actor),
        style: ERenderStyle::from_byte(vm.store.byte_or(actor, Prop::Style, 1)),
        hidden: vm.store.flag_of(actor, Prop::bHidden),
    })
}

pub fn location_rotation(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> (Vector, Rotator) {
    (vm.store.location(actor), vm.store.rotation(actor))
}

pub fn mesh_light(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<MeshLight> {
    (vm.store.byte_of(actor, Prop::LightType) != 0 && !vm.store.is_deleted(actor)).then(|| light_values(vm, actor))
}

pub fn light_values(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> MeshLight {
    let (location, rotation) = location_rotation(vm, actor);
    MeshLight {
        location,
        rotation,
        light_type: p2_render_cpu::LightType::from_byte(vm.store.byte_of(actor, Prop::LightType)),
        period: vm.store.byte_of(actor, Prop::LightPeriod),
        phase: vm.store.byte_of(actor, Prop::LightPhase),
        intensity: 1.0,
        effect: p2_render_cpu::LightEffect::from_byte(vm.store.byte_of(actor, Prop::LightEffect)),
        brightness: vm.store.float_of(actor, Prop::LightBrightness),
        hue: vm.store.byte_of(actor, Prop::LightHue),
        saturation: vm.store.byte_of(actor, Prop::LightSaturation),
        radius: vm.store.float_of(actor, Prop::LightRadius),
        cone: vm.store.byte_of(actor, Prop::LightCone),
        dynamic: vm.store.flag_of(actor, Prop::bDynamicLight),
        changed: !vm.store.flag_of(actor, Prop::bDynamicLight) && vm.store.flag_of(actor, Prop::bLightChanged),
        special_lit: vm.store.flag_of(actor, Prop::bSpecialLit),
        corona: if is_corona(vm, actor) { CORONA_SIZE * draw_scale(vm, actor) } else { 0.0 },
    }
}

pub fn zone_ambient(vm: &Vm<impl LoaderRef>, zone: ObjectId) -> [f32; 3] {
    hsv_color(vm.store.byte_of(zone, Prop::AmbientHue), vm.store.byte_of(zone, Prop::AmbientSaturation), vm.store.byte_of(zone, Prop::AmbientBrightness))
}

pub fn zone_fog(vm: &Vm<impl LoaderRef>, zone: ObjectId) -> Option<ZoneFog> {
    if !vm.store.flag_of(zone, Prop::bDistanceFog) {
        return None;
    }
    let color = vm.store.color_of(zone, Prop::DistanceFogColor).map_or([0; 3], |[r, g, b, _]| [r, g, b]);
    Some(ZoneFog { color, start: vm.store.float_of(zone, Prop::DistanceFogStart), end: vm.store.float_of(zone, Prop::DistanceFogEnd) })
}

pub struct AmbientActor {
    pub sound: ObjectId,
    pub location: Vector,
    pub radius: f32,
    pub volume: f32,
    pub pitch: f32,
    pub attached: bool,
    pub occlusion: p2_vm::ESoundOcclusion,
}

pub fn ambient_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<AmbientActor> {
    let Some(Value::Object(Some(sound))) = vm.store.get(actor, Prop::AmbientSound) else { return None };
    if vm.store.is_deleted(actor) {
        return None;
    }
    let radius = vm.store.float_of(actor, Prop::SoundRadius);
    Some(AmbientActor {
        sound,
        location: vm.store.location(actor),
        radius,
        volume: f32::from(vm.store.byte_or(actor, Prop::SoundVolume, 128)) / 255.0,
        pitch: f32::from(vm.store.byte_or(actor, Prop::SoundPitch, 64)) / 64.0,
        attached: false,
        occlusion: p2_vm::ESoundOcclusion::from_byte(vm.store.byte_of(actor, Prop::SoundOcclusion)),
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
    pub tag: p2_vm::NameId,
}

pub fn emitter_actor(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Option<EmitterActor> {
    let objects = emitter_objects(vm, actor);
    if objects.is_empty() || vm.store.is_deleted(actor) {
        return None;
    }
    let meshes = objects.iter().map(|&emitter| object_path(vm, emitter, Prop::StaticMesh)).collect();
    let emitters = objects.iter().map(|&emitter| (emitter_properties(vm, emitter), object_path(vm, emitter, Prop::Texture))).collect();
    let settings = vm.read_ordered(actor, "EmitterSettings", |get| {
        EmitterSettings::from_lookup(|name: &str| get(name).as_ref().map(|value| property_value(vm, value)))
    });
    let (radius, force) = (vm.store.float_of(actor, Prop::ExplosionRadius), vm.store.float_of(actor, Prop::ExplosionMag));
    let blast = (radius > 0.0 && force > 0.0).then_some((radius, force));
    Some(EmitterActor { settings, emitters, objects, meshes, name: vm.store.object(actor).path.clone(), liquid: liquid_role(|kind| vm.store.is_a(actor, kind)), blast, tag: vm.store.name_of(actor, Prop::Tag) })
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
    let kind = [(Kind::StripEmitter, EmitterKind::Strip), (Kind::SuperSpriteEmitter, EmitterKind::SuperSprite), (Kind::MeshEmitter, EmitterKind::Mesh), (Kind::BeamEmitter, EmitterKind::Beam)]
        .into_iter()
        .find_map(|(class, kind)| vm.store.is_a(emitter, class).then_some(kind))
        .unwrap_or(EmitterKind::Sprite);
    let properties = vm.read_ordered(emitter, "EmitterProperties", |get| {
        EmitterProperties::from_lookup(|name: &str| get(name).as_ref().map(|value| property_value(vm, value)))
    });
    EmitterProperties { kind, ..properties }
}

pub fn emitters_disabled(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vec<bool> {
    vm.store.objects_of(actor, Prop::Emitters).flatten().map(|emitter| vm.store.flag_of(emitter, Prop::Disabled)).collect()
}

pub fn emitter_objects(vm: &Vm<impl LoaderRef>, actor: ObjectId) -> Vec<ObjectId> {
    vm.store.objects_of(actor, Prop::Emitters).flatten().collect()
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
    pub bsp_clip: p2_vm::projector::BspClip,
    /// Its `ProjectTag` when it also projects on particles.
    pub particles: Option<p2_vm::NameId>,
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
    let texture = object_path(vm, actor, Prop::ProjTexture)?;
    let (location, rotation) = location_rotation(vm, actor);
    Some(ProjectorActor {
        texture,
        location,
        rotation,
        draw_scale: draw_scale(vm, actor),
        max_trace: vm.store.int_or(actor, Prop::MaxTraceDistance, 1000),
        fov: vm.store.int_of(actor, Prop::FOV),
        life: match vm.store.float_of(actor, Prop::LifeSpan) {
            life if life > 0.0 => life,
            _ => vm.store.float_of(actor, Prop::UseLife),
        },
        blending: ProjectorBlending::from_byte(vm.store.byte_or(actor, Prop::FrameBufferBlendingOp, ProjectorBlending::Modulate as u8)),
        material_blending: ProjectorBlending::from_byte(vm.store.byte_of(actor, Prop::MaterialBlendingOp)),
        targets: ProjectTargets([
            (Prop::bProjectBSP, true, PROJECT_BSP),
            (Prop::bProjectTerrain, true, PROJECT_TERRAIN),
            (Prop::bProjectStaticMesh, true, PROJECT_STATIC_MESH),
            (Prop::bProjectActor, true, PROJECT_ACTOR),
            (Prop::bProjectOnUnlit, false, PROJECT_ON_UNLIT),
        ]
        .into_iter()
        .filter(|&(property, default, _)| vm.store.flag_or(actor, property, default))
        .fold(0, |bits, (_, _, bit)| bits | bit)),
        tagged: vm.store.name_of(actor, Prop::ProjectTag) != p2_vm::NameId::NONE,
        follows: vm.projector_follows(actor),
        gradient: vm.store.flag_of(actor, Prop::bGradient).then(|| object_path(vm, actor, Prop::GradientTexture)).flatten(),
        bsp_clip: p2_vm::projector::BspClip::of(vm.store.flag_of(actor, Prop::bClipBSP)),
        particles: vm.store.flag_of(actor, Prop::bProjectParticles).then(|| vm.store.name_of(actor, Prop::ProjectTag)),
    })
}

#[cfg(test)]
mod tests {
    use super::{CombineOps, CombinedSkin, Kind, LiquidRole, Prop, SkinMaterial, Value, Vm, liquid_role, look_key, skin_material};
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
        vm.store.set(made, Prop::Material1, Value::Object(Some(hands)));
        vm.store.set(made, Prop::Material2, Value::Object(Some(blood)));
        vm.store.set(made, Prop::CombineOperation, Value::Byte(2));

        let ops = CombineOps::of_script(2, 0, false, [false; 2]);
        let parts = CombinedSkin { material1: "Skins.Hands".into(), material2: "Skins.Blood".into(), mask: None, ops };
        assert_eq!(skin_material(&vm, made), SkinMaterial::Combined(parts));
        assert_eq!(skin_material(&vm, hands), SkinMaterial::Path("Skins.Hands".into()));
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
