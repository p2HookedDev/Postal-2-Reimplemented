use super::*;
use std::collections::BTreeSet;
use p2_unreal::{ClassName, classes};

pub(super) struct MapActors {
    pub(super) terrain_infos: Vec<p2_assets::Terrain>,
    pub(super) start: Option<(Vector, Rotator)>,
    pub(super) mesh_paths: BTreeMap<(String, Vec<Option<SkinMaterial>>), Vec<MeshPlacing<Option<String>>>>,
    pub(super) zone_fogs: Vec<Option<p2_render::world::scene::ZoneFog>>,
    pub(super) terrain_zones: Vec<bool>,
    pub(super) mesh_lights: FxHashMap<i32, p2_render_cpu::MeshLight>,
    pub(super) zone_ambients: Vec<[f32; 3]>,
    pub(super) level_brightness: f32,
    pub(super) attachments: HashMap<ObjectId, Vec<SkeletalActor>>,
    pub(super) script_errors: usize,
    pub(super) played: (Vm<Arc<Loader>>, Arc<Loader>, Option<(ObjectId, Option<ObjectId>)>),
    pub(super) pawns: HashMap<(String, Vec<Option<SkinMaterial>>), Vec<SkeletalActor>>,
    pub(super) projectors: Vec<ProjectorActor>,
    pub(super) antiportal_paths: Vec<(String, MeshPlacement)>,
    pub(super) emitters: Vec<(ObjectId, EmitterActor)>,
    pub(super) sprites: Vec<SpriteActor>,
    pub(super) coronas: Vec<CoronaActor>,
    pub(super) fluids: Vec<FluidActor>,
    pub(super) spawnables: SpawnableLooks,
}

#[derive(Default)]
pub(super) struct SpawnableLooks {
    pub(super) statics: BTreeSet<(String, Vec<Option<SkinMaterial>>)>,
    pub(super) skeletals: BTreeSet<(String, Vec<Option<SkinMaterial>>)>,
    pub(super) textures: BTreeSet<String>,
    pub(super) particles: Vec<p2_particles::EmitterProperties>,
}

/// Reads class defaults only: loading a class here would move the object ids the saved games hold.
fn spawnable_looks(vm: &Vm<Arc<Loader>>) -> SpawnableLooks {
    let mut looks = SpawnableLooks::default();
    for class in vm.store.loaded_classes() {
        if Kind::Actor.is_base_of(&vm.store, class)
            && let Some((draw, mesh, skins)) = crate::actors::class_model(vm, class)
        {
            let models = if draw == p2_assets::EDrawType::Mesh { &mut looks.skeletals } else { &mut looks.statics };
            models.insert((mesh, skins));
        }
        for emitter in vm.default_objects(class).into_iter().filter(|&object| vm.store.is_a(object, Kind::ParticleEmitter)) {
            if vm.store.is_a(emitter, Kind::MeshEmitter) {
                looks.statics.extend(crate::actors::object_path(vm, emitter, classes::MeshEmitter::StaticMesh).map(|mesh| (mesh, Vec::new())));
            } else {
                let (properties, texture) = crate::actors::emitter_look(vm, emitter);
                looks.textures.extend(texture);
                looks.particles.push(properties);
            }
        }
    }
    looks
}

pub(super) fn read_map_actors(started: StartedVm) -> MapActors {
    let mut terrain_infos = Vec::new();
    let mut start = None;
    let mut mesh_paths: BTreeMap<(String, Vec<Option<SkinMaterial>>), Vec<MeshPlacing<Option<String>>>> = BTreeMap::new();
    let mut zone_fogs = Vec::new();
    let mut terrain_zones = Vec::new();
    let mut mesh_lights = FxHashMap::default();
    let mut zone_ambients = Vec::new();
    let mut level_info = None;
    let mut level_brightness = 1.0;
    let mut attachments: HashMap<ObjectId, Vec<SkeletalActor>> = HashMap::new();
    let mut pawns: HashMap<(String, Vec<Option<SkinMaterial>>), Vec<SkeletalActor>> = HashMap::new();
    let mut projectors = Vec::new();
    let mut antiportal_paths = Vec::new();
    let mut emitters = Vec::new();
    let mut sprites = Vec::new();
    let mut coronas = Vec::new();
    let mut fluids = Vec::new();
    let StartedVm { mut vm, loader, id, script_errors, player, .. } = started;
    let LoadedPackage { package: pkg, data, .. } = loader.package(id);
    for (index, export) in pkg.exports.iter().enumerate() {
        let Ok(object) = vm.load_object(id, index) else { continue };
        if let Some(light) = mesh_light(&vm, object) {
            mesh_lights.insert(export_reference(index), light);
        }
        match pkg.object_name(export.class_index) {
            Some("LevelInfo") => level_info = Some(object),
            Some("TerrainInfo") => {
                let Some(class) = vm.store.object(object).class else { continue };
                terrain_infos.extend(read_terrain(pkg, data, export, &vm.store.class(class).layout).ok());
            }
            Some("PlayerStart") if start.is_none() => start = Some(location_rotation(&vm, object)),
            _ => {}
        }
    }
    let zone_actors: Vec<Option<ObjectId>> = vm.zone_actors().collect();
    let zone_tags: Vec<_> = zone_actors
        .iter()
        .map(|&object| {
            match object.or(level_info).and_then(|object| vm.store.get(object, classes::Actor::Tag)) {
                Some(p2_unreal::Value::Name(tag)) => Some(tag),
                _ => None,
            }
        })
        .collect();
    let project_tags: Vec<_> = vm
        .actors()
        .filter_map(|o| match vm.store.get(o, classes::Projector::ProjectTag) {
            Some(p2_unreal::Value::Name(tag)) if tag != p2_unreal::NameId::NONE => Some(tag),
            _ => None,
        })
        .collect();
    let cull_tags: Vec<p2_unreal::Value> = vm.actors().flat_map(|volume| vm.cull_tags_of(volume)).collect();
    let (floors, line_blockers): (FxHashSet<ObjectId>, FxHashSet<ObjectId>) = (vm.static_world().box_owners().map(ObjectId::from_index).collect(), vm.static_world().line_owners().map(ObjectId::from_index).collect());
    let mut undrawn: BTreeMap<(u8, String), usize> = BTreeMap::new();
    for object in vm.actors().filter(|&o| !vm.store.is_deleted(o)) {
        let effects = projectors.len() + antiportal_paths.len() + emitters.len() + sprites.len() + coronas.len() + fluids.len();
        projectors.extend(projector_actor(&vm, object));
        antiportal_paths.extend(antiportal_actor(&vm, object));
        emitters.extend(emitter_actor(&vm, object).map(|emitter| (object, emitter)));
        sprites.extend(sprite_actor(&vm, object));
        coronas.extend(corona_actor(&vm, object));
        let seed = fluids.len() as u32 + 1;
        fluids.extend(fluid_actor(&vm, object, seed));
        let drew_effect = projectors.len() + antiportal_paths.len() + emitters.len() + sprites.len() + coronas.len() + fluids.len() != effects;
        if let Some(actor) = skeletal_actor(&vm, object) {
            if let Some((base, _)) = actor.attached_to {
                attachments.entry(base).or_default().push(actor);
                continue;
            }
            pawns.entry((actor.mesh.clone(), actor.skins.clone())).or_default().push(actor);
            continue;
        }
        let Some(actor) = mesh_actor(&vm, object) else {
            if !drew_effect {
                note_undrawn(&vm, object, &mut undrawn);
            }
            continue;
        };
        let transform = unreal_transform(actor.location, actor.rotation, actor.scale, actor.pre_pivot);
        let zone = vm.zone_number_of(actor.object);
        let lighting = MeshLighting {
            placement: MeshPlacement {
                location: actor.location,
                rotation: actor.rotation,
                scale: actor.scale,
                pre_pivot: actor.pre_pivot,
            },
            zone,
            glow: actor.lighting.glow,
            special_lit: actor.special_lit,
            baked: actor.baked,
        };
        let instance = (!actor.lighting.unlit).then_some((actor.instance, lighting));
        let fixed = (!actor.movable).then_some(Placement { location: actor.location, rotation: actor.rotation, scale: actor.scale, pre_pivot: actor.pre_pivot });
        let (placement, floor) = (fixed.filter(|_| line_blockers.contains(&actor.object)), fixed.filter(|_| floors.contains(&actor.object)));
        let aimed_at = matches!(vm.store.get(actor.object, classes::Actor::Tag), Some(p2_unreal::Value::Name(tag)) if project_tags.contains(&tag));
        let cullable = vm.store.get(actor.object, classes::Actor::Tag).is_some_and(|tag| cull_tags.contains(&tag));
        let distant = vm.store.read_or(actor.object, classes::Actor::CullDistance, 0.0) != 0.0;
        let lod = actor.lod.filter(|_| actor.forced_zone_tag.is_none());
        let own_model = (!actor.accepts_projectors || aimed_at || cullable || distant || lod.is_some()) && actor.forced_zone_tag.is_none();
        let follow = (actor.movable || own_model).then_some(FollowActor { actor: actor.object, scale: actor.scale, pre_pivot: actor.pre_pivot, skeletal: None });
        let only_from = actor.forced_zone_tag.as_ref().map(|tag| {
            (0..=u8::MAX).filter(|&zone| zone_tags.get(usize::from(zone)).is_some_and(|zone_tag| zone_tag.as_ref() == Some(tag))).collect::<Vec<_>>()
        });
        place_mesh(&mut mesh_paths, (actor.static_mesh, actor.skins), MeshPlacing { transform, instance, placement, floor, follow, fixed, only_from, lod: None, shadow_cast: actor.shadow_cast }, lod);
    }
    for ((draw_type, class), actors) in &undrawn {
        let shown_as = DRAW_TYPE_NAMES.get(usize::from(*draw_type)).copied().unwrap_or("an unknown draw type");
        bevy::log::info!("retail gaps: {actors} visible {class} actors drawn as {shown_as} in retail, not drawn by us");
    }
    for &object in &zone_actors {
        zone_fogs.push(object.and_then(|object| zone_fog(&vm, object)));
        terrain_zones.push(object.or(level_info).is_some_and(|object| vm.store.read_or(object, classes::ZoneInfo::bTerrainZone, false)));
        zone_ambients.push(object.or(level_info).map_or([0.0; 3], |object| zone_ambient(&vm, object)));
    }
    if let Some(p2_unreal::Value::Float(brightness)) = level_info.and_then(|info| vm.store.get(info, classes::LevelInfo::Brightness)) {
        level_brightness = brightness;
    }
    let played = (vm, Arc::clone(&loader), player);
    MapActors { spawnables: spawnable_looks(&played.0), terrain_infos, start, mesh_paths, zone_fogs, terrain_zones, mesh_lights, zone_ambients, level_brightness, attachments, script_errors, played, pawns, projectors, antiportal_paths, emitters, sprites, coronas, fluids }
}

pub(super) fn read_map_model(pkg: &Package, file: &[u8], package: &str) -> Result<(String, Model), LoadError> {
    let export = pkg
        .exports
        .iter()
        .find(|e| pkg.object_name(e.class_index) == Some("Level"))
        .ok_or_else(|| LoadError::NoLevel { package: package.to_owned() })?;
    let name = pkg.name(export.object_name).to_owned();
    let level = read_level(pkg, file, export).map_err(|source| LoadError::Level { name: name.clone(), source })?;
    let model = usize::try_from(level.model - 1).ok().and_then(|i| pkg.exports.get(i));
    let model = model.ok_or_else(|| LoadError::NoModel { name: name.clone() })?;
    let model = read_model(pkg, file, model).map_err(|source| LoadError::Level { name: name.clone(), source })?;
    Ok((name, model))
}

const DRAW_TYPE_NAMES: [&str; 13] =
    ["None", "Sprite", "Mesh", "Brush", "RopeSprite", "VerticalSprite", "Terraform", "SpriteAnimOnce", "StaticMesh", "DrawType", "Particle", "AntiPortal", "FluidSurface"];

fn place_mesh(
    mesh_paths: &mut BTreeMap<(String, Vec<Option<SkinMaterial>>), Vec<MeshPlacing<Option<String>>>>,
    (mesh, skins): (String, Vec<Option<SkinMaterial>>),
    mut placing: MeshPlacing<Option<String>>,
    lod: Option<(Arc<[(f32, usize)]>, Vec<String>)>,
) {
    if let Some((entries, meshes)) = lod {
        let level = |level| Some(p2_render::world::components::StaticMeshLod { entries: Arc::clone(&entries), level });
        for (index, path) in meshes.into_iter().enumerate() {
            let at_level = MeshPlacing { instance: placing.instance.clone(), placement: None, floor: None, fixed: None, only_from: None, lod: level(index + 1), ..placing };
            mesh_paths.entry((path, skins.clone())).or_default().push(at_level);
        }
        placing.lod = level(0);
    }
    mesh_paths.entry((mesh, skins)).or_default().push(placing);
}

fn note_undrawn(vm: &Vm<Arc<Loader>>, object: ObjectId, undrawn: &mut BTreeMap<(u8, String), usize>) {
    let draw_type = vm.store.read_or(object, classes::Actor::DrawType, 0u8);
    let level_brush = vm.store.is_a(object, Kind::Brush) && !vm.store.is_a(object, Kind::Mover);
    let draws_nothing = match vm.draw_type_of(object) {
        Some(p2_assets::EDrawType::AntiPortal) => true,
        Some(p2_assets::EDrawType::StaticMesh) => vm.store.read_or(object, classes::Actor::StaticMesh, None).is_none(),
        _ => false,
    };
    if draw_type == 0 || level_brush || draws_nothing || vm.store.read_or(object, classes::Actor::bHidden, false) || vm.store.read_or(object, classes::Actor::bCorona, false) {
        return;
    }
    let Some(class) = vm.store.object(object).class else { return };
    *undrawn.entry((draw_type, vm.store.name(vm.store.class(class).name).to_owned())).or_default() += 1;
}
