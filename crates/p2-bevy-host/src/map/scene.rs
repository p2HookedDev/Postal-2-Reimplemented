use crate::actors::ProjectorBlending;
use super::*;
use p2_bevy_assets::library::LoadError;
use p2_render::world::level::{
    MaterialSwitches, switch_materials,
    BspParts, MaterialCache, MeshPlacing, Placement, StaticLevel, StaticParts, SwitchImage, TerrainParts, TerrainZones, antiportal_actors, bake_lamps, bsp_models,
    bsp_groups, mark_restyled, resolve_mesh_paths, static_collision, static_models, switched_images, terrain_models,
};
use p2_render::lighting::lamps::LoadBake;
use p2_assets::{FinalBlend, FrameBufferBlending, poly_flags};
use p2_render::world::view::{ChildView, Through};
use p2_math::{Rotator, Vector};
mod mesh_sections;
mod projectors;
mod pawns;
mod map_actors;
pub(super) use mesh_sections::still_mesh;
pub use mesh_sections::animate_mesh_with;
pub(crate) use mesh_sections::VmAnimations;
pub(super) use mesh_sections::{AnimationPackages, AnimationReads};
pub use projectors::projector_box;
pub(super) use projectors::{bsp_only, gradient_column, gradient_image, plain_projector_blend, projector_shape, projector_spans, projector_tag, texture_rgba};
use pawns::pawn_models;
use map_actors::{MapActors, read_map_actors, read_map_model};
use p2_unreal::classes;

pub(crate) struct PreparedScene {
    spawn_models: HashMap<spawned::ModelKey, Option<spawned::SpawnModel>>,
    package: String,
    game: Game,
    animations: AnimationPackages,
    vm_animations: VmAnimations,
    assets: PendingAssets,
    scene: Scene,
    played: (Vm<Arc<Loader>>, Arc<Loader>, Option<(ObjectId, Option<ObjectId>)>),
    statics: LevelStatics,
    animated: Vec<AnimatedMesh>,
    vertex_meshes: Vec<VertexMeshItem>,
    emitters: Vec<(ObjectId, EmitterActor)>,
    sprites: Vec<SpriteActor>,
    coronas: Vec<CoronaActor>,
    actor_textures: FxHashMap<String, Option<ActorTexture>>,
    projector_images: FxHashMap<String, Option<(Handle<Image>, Vec2, Option<FinalBlend>)>>,
    fluids: Vec<FluidActor>,
    status: String,
    hud: HudAssets,
    switches: Vec<((PackageId, usize), SwitchImage)>,
}

pub(super) fn sky_zone_info(vm: &Vm<impl p2_unreal::LoaderRef>, map: &str) -> Option<(Vector, Rotator, u8)> {
    let prefix = format!("{}.", map.to_ascii_lowercase());
    let live = || vm.actors().filter(|&o| !vm.store.is_deleted(o) && vm.store.object(o).path.to_ascii_lowercase().starts_with(&prefix));
    let linked = live().filter(|&o| vm.store.is_a(o, Kind::LevelInfo)).find_map(|info| match vm.store.get(info, classes::ZoneInfo::SkyZone) {
        Some(p2_unreal::Value::Object(Some(sky))) => Some(sky),
        _ => None,
    });
    let sky = linked.or_else(|| live().find(|&o| vm.store.is_a(o, Kind::SkyZoneInfo)))?;
    let (location, rotation) = location_rotation(vm, sky);
    Some((location, rotation, vm.zone_number_of(sky)))
}

const GENERATE: &str = "Generate";

fn child_views(vm: &mut Vm<impl p2_unreal::LoaderRef>, map: &str, model: &Model) -> Vec<ChildView> {
    let prefix = format!("{}.", map.to_ascii_lowercase());
    let warps: Vec<ObjectId> = vm
        .actors()
        .filter(|&o| !vm.store.is_deleted(o) && vm.store.object(o).path.to_ascii_lowercase().starts_with(&prefix) && vm.store.is_a(o, Kind::WarpZoneInfo))
        .collect();
    for &warp in &warps {
        if vm.store.read_or(warp, classes::WarpZoneInfo::OtherSideLevel, None).is_none() || vm.store.read_or(warp, classes::WarpZoneInfo::OtherSideActor, None).is_none() {
            vm.store.set(warp, classes::WarpZoneInfo::OtherSideLevel, p2_unreal::Value::Object(None));
            vm.event(warp, GENERATE, Vec::new()).ok();
        }
    }
    let vm = &*vm;
    let mirrors = model.surfaces.iter().any(|surface| surface.poly_flags & poly_flags::MIRROR != 0);
    if warps.is_empty() && !mirrors {
        return Vec::new();
    }
    let polygons = model.polygons();
    let shape = |polygon: &p2_assets::ModelPolygon| polygon.positions.iter().map(|&point| Vec3::from(to_bevy(point))).collect::<Vec<_>>();
    let mut views: Vec<ChildView> = warps
        .iter()
        .filter_map(|&this| {
            let other = vm.store.read_or(this, classes::WarpZoneInfo::OtherSideActor, None)?;
            let zone = vm.zone_number_of(this);
            let portal = |polygon: &&p2_assets::ModelPolygon| {
                polygon.poly_flags & poly_flags::PORTAL != 0
                    && model.nodes.get(polygon.node).is_some_and(|node| node.zones[0] != node.zones[1] && node.zones.contains(&zone))
            };
            let far_zone = u8::try_from(vm.store.read_or(other, classes::WarpZoneInfo::iWarpZone, 0)).ok()?;
            let polygons = polygons.iter().filter(portal).map(shape).collect();
            Some(ChildView { through: Through::Warp { this_side: crate::actors::warp_coords(vm, this), other_side: crate::actors::warp_coords(vm, other) }, zone, far_zone, polygons })
        })
        .collect();
    let mut faces: BTreeMap<(usize, u8), Vec<&p2_assets::ModelPolygon>> = BTreeMap::new();
    for polygon in polygons.iter().filter(|polygon| polygon.poly_flags & poly_flags::MIRROR != 0) {
        if let Some(node) = model.nodes.get(polygon.node) {
            faces.entry((polygon.surface, node.zones[1])).or_default().push(polygon);
        }
    }
    views.extend(faces.into_iter().filter_map(|((_, zone), face)| {
        let first = face.first()?;
        let normal = Vector::from(first.normal).safe_normal();
        let d = normal.dot(Vector::from(*first.positions.first()?));
        Some(ChildView { through: Through::Mirror { normal, d }, zone, far_zone: zone, polygons: face.into_iter().map(shape).collect() })
    }));
    views
}

pub(super) const SCENE_START: f32 = 0.1;
#[derive(Clone, Copy, PartialEq, Eq)]
enum ScenePhase {
    MapFile,
    Hud,
    Actors,
    Projectors,
    StaticMeshes,
    Pawns,
    Terrain,
    BspAndHud,
    Rest,
    Bake,
}

impl ScenePhase {
    const ALL: [Self; 10] =
        [Self::MapFile, Self::Hud, Self::Actors, Self::Projectors, Self::StaticMeshes, Self::Pawns, Self::Terrain, Self::BspAndHud, Self::Rest, Self::Bake];

    fn label(self) -> &'static str {
        match self {
            Self::MapFile => "map file",
            Self::Hud => "HUD",
            Self::Actors => "actors",
            Self::Projectors => "projectors and meshes found",
            Self::StaticMeshes => "static meshes",
            Self::Pawns => "pawns",
            Self::Terrain => "terrain, waited for",
            Self::BspAndHud => "BSP and HUD, waited for",
            Self::Rest => "rest",
            Self::Bake => "lamps",
        }
    }

    fn typical_ms(self) -> f32 {
        match self {
            Self::MapFile => 7.0,
            Self::Hud => 10.0,
            Self::Actors => 20.0,
            Self::Projectors => 5.0,
            Self::StaticMeshes => 320.0,
            Self::Pawns => 235.0,
            Self::Terrain => 150.0,
            Self::BspAndHud => 0.0,
            Self::Rest => 1.0,
            Self::Bake => 1900.0,
        }
    }
}

pub(super) fn scene_preparer(game: &Game, id: PackageId, package: &str, t: &SceneTargets) -> impl FnOnce(StartedVm, &LoadProgress) -> Result<PreparedScene, LoadError> + Send + 'static {
    let (game, package, assets) = (game.scene_clone(), package.to_owned(), PendingAssets::new(&t.assets.meshes, &t.assets.images, &t.assets.bindposes));
    let mut painted = t.painter.painted();
    painted.extend(t.hud.hud_assets.paths().cloned());
    move |started, progress| PreparedScene::build(game, id, &package, started, assets, &painted, progress)
}

impl Session {
    pub(super) fn start_map(&mut self, package: &str, t: &mut SceneTargets) -> Result<String, LoadError> {
        let system = Library::system_of(&self.root, package);
        p2_host::inis::start_game(&self.root, &system);
        let (game, id) = self.library.open(&self.root, package)?;
        p2_host::game_dir::enter_game(&self.root, &game.system);
        let prepare = scene_preparer(game, id, package, t);
        let map_name = map_name(package);
        let (loader, id) = play_loader(game, map_name).map_err(|source| LoadError::Play { package: package.to_owned(), source })?;
        let progress = Arc::new(LoadProgress::default());
        let started = start_vm(None, None, loader, id, configs(&system), &progress, self.fixed_random);
        let prepared = prepare(started, &progress)?;
        self.show_scene(prepared, t)
    }

    pub(super) fn show_scene(&mut self, prepared: PreparedScene, t: &mut SceneTargets) -> Result<String, LoadError> {
        let PreparedScene { spawn_models, package, game: built, animations, vm_animations, assets, scene, played, statics, animated, vertex_meshes, emitters, sprites, coronas, actor_textures, projector_images, fluids, status, hud, switches } = prepared;
        assets.insert(&mut t.assets.meshes, &mut t.assets.images, &mut t.assets.bindposes, &mut t.assets.animated);
        for model in spawn_models.values() {
            spawned::keep_static_meshes(&mut t.assets.meshes, model.as_ref());
        }
        t.spawned.spawn_models.extend(spawn_models);
        t.hud.hud_assets.add(hud);
        let (game, _) = self.library.open(&self.root, &package)?;
        game.adopt_scene(&built);
        *t.switches = MaterialSwitches::default();
        t.switches.extend(switches.into_iter().filter_map(|((id, export), drawn)| Some(((game.same_package(&built, id)?, export), drawn))));
        self.animations = Arc::new(animations.into_iter().filter_map(|(id, animation)| Some((game.same_package(&built, id)?, animation))).collect());
        self.vm_animations = vm_animations;
        t.spawned.actor_textures = actor_textures;
        t.projectors.decal_images = projector_images;
        self.map_system = Some(Library::system_of(&self.root, &package));
        self.map = Some(package);
        t.animated.0.extend(animated);
        t.vertex_meshes.0.extend(vertex_meshes);
        let center = scene.center;
        let (vm, loader, player) = played;
        t.play.set(Some(PlayWorld::new(vm, loader, center, player, self.root.join("Music"))));
        t.commands.insert_resource(statics);
        let spawn = &mut t.spawn_targets();
        self.add_particles(emitters, -center, spawn);
        self.add_sprites(sprites, -center, spawn);
        self.add_coronas(coronas, -center, spawn);
        self.add_fluids(fluids, -center, t);
        t.scenes.write(p2_render::world::scene::SceneChange::Show(Box::new(scene)));
        Ok(status)
    }

}

#[derive(SystemParam)]
pub(super) struct SwitchParams<'w, 's> {
    switches: ResMut<'w, MaterialSwitches>,
    play: ResMut<'w, Play>,
    images: ResMut<'w, Assets<Image>>,
    commands: Commands<'w, 's>,
    times: ResMut<'w, FrameTimes>,
}

pub(super) fn present_material_switches(mut session: ResMut<Session>, mut t: SwitchParams) {
    let started = std::time::Instant::now();
    let changes = t.play.world_mut().map(PlayWorld::take_material_switches).unwrap_or_default();
    let session = &mut *session;
    if !changes.is_empty()
        && let Some(game) = open_game(&mut session.library, session.map_system.as_deref())
    {
        switch_materials(game, &mut t.switches, &mut t.images, &mut t.commands, changes);
    }
    t.times.add("material switches", started);
}

struct BspBuilt {
    parts: Option<BspParts>,
    drawn: usize,
    polygons: usize,
    reads: Game,
}

fn spawn_bsp_and_hud(
    game: &Game,
    t: &PendingAssets,
    materials: &Arc<MaterialCache>,
    model: Model,
    sky_zone: Option<u8>,
    id: PackageId,
    hud: HudWanted,
) -> Result<std::thread::JoinHandle<(BspBuilt, HudAssets, PendingAssets)>, LoadError> {
    let (mut game, mut t, materials) = (game.frozen_clone(), t.fork(), Arc::clone(materials));
    std::thread::Builder::new()
        .name("map loading: BSP and HUD".into())
        .spawn(move || {
            let polygons = model.polygons();
            let groups = bsp_groups(&model, &polygons, sky_zone);
            let drawn = groups.values().map(Vec::len).sum();
            let parts = (drawn > 0).then(|| bsp_models(&mut game, &mut t, &materials, id, &model, &groups));
            let hud = hud.read(&mut game, |image| t.add_image(image));
            (BspBuilt { parts, drawn, polygons: polygons.len(), reads: game }, hud, t)
        })
        .map_err(LoadError::Thread)
}

impl PreparedScene {
    #[expect(clippy::too_many_lines, reason = "phase timings")]
    fn build(
        mut built: Game,
        id: PackageId,
        package: &str,
        mut started: StartedVm,
        mut assets: PendingAssets,
        painted: &HashSet<String>,
        progress: &LoadProgress,
    ) -> Result<Self, LoadError> {
        match started.entry_failure {
            Some(p2_host::inis::EntryFailure::Reset) => return Err(LoadError::EntryReset),
            Some(p2_host::inis::EntryFailure::Failed) => return Err(LoadError::EntryFailed),
            None => {}
        }
        let (game, t) = (&mut built, &mut assets);
        let (clock, mut lap, mut times) = (std::time::Instant::now(), std::time::Instant::now(), Vec::new());
        let bakes = p2_render::lighting::lamps::bakes_at_load();
        let weight = |phase: ScenePhase| if phase == ScenePhase::Bake && !bakes { 0.0 } else { phase.typical_ms() };
        let total: f32 = ScenePhase::ALL.into_iter().map(weight).sum();
        let mut done = 0.0;
        let mut phase = |phase: ScenePhase| {
            times.push(format!("{} {} ms", phase.label(), lap.elapsed().as_millis()));
            lap = std::time::Instant::now();
            done += weight(phase);
            progress.set(SCENE_START + (1.0 - SCENE_START) * done / total);
        };
        game.adopt_loader(&started.loader);
        let map_loader = Arc::clone(&started.loader);
        let loaded = map_loader.package(started.id);
        let (pkg, file) = (&loaded.package, &*loaded.data);
        let (name, model) = read_map_model(pkg, file, package)?;
        phase(ScenePhase::MapFile);
        let materials = Arc::new(MaterialCache::default());

        let map_name = map_name(package);
        let sky_info = sky_zone_info(&started.vm, map_name);
        let sky_zone = sky_info.map(|(_, _, zone)| zone);
        let child_scenes = child_views(&mut started.vm, map_name, &model);
        let bsp = spawn_bsp_and_hud(game, t, &materials, model.clone(), sky_zone, id, HudAssets::wanted(&started.vm, painted))?;
        phase(ScenePhase::Hud);

        let mut placements: BTreeMap<((PackageId, i32), Vec<(PackageId, i32)>), Vec<MeshPlacing<Option<i32>>>> = BTreeMap::new();
        let mut missing = 0;
        let MapActors {
            terrain_infos,
            start,
            mesh_paths,
            zone_fogs,
            terrain_zones,
            mesh_lights,
            zone_ambients,
            level_brightness,
            attachments,
            script_errors,
            played,
            pawns,
            projectors,
            antiportal_paths,
            emitters,
            sprites,
            coronas,
            fluids,
            spawnables,
        } = read_map_actors(started);
        let emitter_textures = emitters.iter().flat_map(|(_, emitter)| &emitter.emitters).filter(|(p, _)| p.kind != p2_particles::EmitterKind::Mesh).filter_map(|(_, texture)| texture.as_deref());
        let mut actor_textures = FxHashMap::default();
        let (sprite_textures, corona_textures) = (sprites.iter().map(|sprite| sprite.texture.as_str()), coronas.iter().map(|corona| corona.texture.as_str()));
        for path in emitter_textures.chain(sprite_textures).chain(corona_textures).chain(spawnables.textures.iter().map(String::as_str)) {
            actor_textures.entry(path.to_owned()).or_insert_with(|| ActorTexture::read(game, path, |picture| t.add_picture(picture)));
        }
        let placed_sprites = emitters.iter().flat_map(|(_, emitter)| &emitter.emitters).map(|(properties, _)| properties).filter(|properties| properties.kind != p2_particles::EmitterKind::Mesh);
        p2_render::effects::particle_material::want_particles(placed_sprites.chain(&spawnables.particles));
        let emitter_meshes = emitters.iter().flat_map(|(_, emitter)| emitter.emitters.iter().zip(&emitter.meshes)).filter(|((p, _), _)| p.kind == p2_particles::EmitterKind::Mesh).filter_map(|(_, mesh)| mesh.as_deref());
        let mut spawn_models = HashMap::new();
        let spawnable_statics = spawnables.statics.iter().map(|(path, skins)| (path.as_str(), skins.as_slice()));
        for (path, skins) in emitter_meshes.map(|path| (path, &[][..])).chain(spawnable_statics) {
            spawn_models.entry(spawned::static_model_key(path, skins)).or_insert_with(|| spawned::build_static_model(game, t, &materials, path, skins));
        }
        phase(ScenePhase::Actors);
        let projector_count = projectors.len();
        let mut projector_images = FxHashMap::default();
        for projector in &projectors {
            cached_projector_image(&mut projector_images, Some(&mut *game), |picture| t.add_picture(picture), &projector.texture);
        }
        let emitter_count = emitters.len();
        let antiportals = antiportal_actors(game, &model, &antiportal_paths);
        missing += resolve_mesh_paths(game, id, mesh_paths, &mut placements);
        phase(ScenePhase::Projectors);

        let zones = TerrainZones { model: &model, sky_zone, terrain_zones: &terrain_zones };
        let actors: usize = placements.values().map(Vec::len).sum();
        let meshes = placements.keys().map(|(mesh, _)| mesh).collect::<HashSet<_>>().len();
        let lights = LightEnvironment::new(mesh_lights, zone_ambients, level_brightness).suns_of_one_zone(|at| p2_collision::point_zone(&model, at));
        let vm_animations = VmAnimations::of(&played.0, &played.1);
        let mut animations = AnimationReads::default();
        let (terrain, (parts, static_missing, static_batches), pawn_parts) = std::thread::scope(|scope| {
            let terrain = {
                let (mut game, mut t, materials, zones) = (game.frozen_clone(), t.fork(), &materials, &zones);
                scope.spawn(move || {
                    (terrain_models(&mut game, &mut t, materials, id, zones, terrain_infos), t, game)
                })
            };
            let level = StaticLevel { pkg, file, model: &model, environment: &lights, sky_zone };
            let statics = static_models(game, t, &materials, &level, placements);
            phase(ScenePhase::StaticMeshes);
            let pawn_parts = pawn_models(game, t, &materials, &mut animations, &vm_animations, pawns, &attachments);
            phase(ScenePhase::Pawns);
            (terrain.join(), statics, pawn_parts)
        });
        let (terrain, terrain_assets, terrain_reads) = terrain.map_err(|_| LoadError::Panicked { package: package.to_owned() })?;
        game.merge_texture_reads(terrain_reads);
        t.merge(terrain_assets);
        for (path, skins) in spawnables.skeletals {
            spawn_models.entry(spawned::ModelKey::Skeletal { path, skins }).or_insert_with_key(|key| {
                let spawned::ModelKey::Skeletal { path, skins } = key else { unreachable!() };
                spawned::build_skeletal_model(game, t, &materials, &vm_animations, &mut animations, path, skins)
            });
        }
        let TerrainParts { models: terrain_drawn, sky_models: terrain_sky, static_terrains, terrain_sectors, terrains, hidden_terrains, drawn_decorations } = terrain;
        phase(ScenePhase::Terrain);
        let environment = Arc::new(lights.with_terrain(terrain_sectors));
        missing += static_missing;
        let StaticParts { models: static_drawn, sky_models: static_sky, mut followers, collisions, floors, solid_meshes, lamp_casters, lamp_masked, fixtures, lit_actors, .. } = parts;
        let statics = LevelStatics::new(Arc::clone(played.0.static_world()), floors);
        followers.extend(pawn_parts.followers);
        let (animated_meshes, vertex_meshes) = (pawn_parts.animated, pawn_parts.vertex_meshes);
        let (attached, drawn_pawns, drawn_attachments) = (pawn_parts.attached, pawn_parts.drawn_pawns, pawn_parts.drawn_attachments);
        let (bsp, hud, bsp_assets) = bsp.join().map_err(|_| LoadError::Panicked { package: package.to_owned() })?;
        let BspBuilt { parts, drawn, polygons, reads } = bsp;
        game.merge_texture_reads(reads);
        let BspParts { mut models, mut sky_models, textured, lit, min, max, atlases, masked_casters: mut lamp_masked_all, shadow_surfaces } =
            parts.ok_or_else(|| LoadError::NoPolygons { name: name.clone() })?;
        t.merge(bsp_assets);
        for (atlas, handle) in model.light_map_textures.iter().zip(&atlases).filter(|(atlas, _)| !atlas.has_texels()) {
            let Some(handle) = handle else { continue };
            let zone_ambient = |zone: i32| u8::try_from(zone).map(|zone| environment.zone_ambient(zone)).unwrap_or_default();
            let texture = p2_render_cpu::runtime_atlas(&model, atlas, |light| environment.lights.get(&light).copied(), zone_ambient, environment.level_brightness);
            if let Some(image) = p2_bevy_assets::texture_image(&texture, None, p2_bevy_assets::TextureDecode::Keep) {
                t.add_image_as(handle.clone(), image);
            }
        }
        models.extend(terrain_drawn);
        models.extend(static_drawn);
        sky_models.extend(terrain_sky);
        sky_models.extend(static_sky);
        lamp_masked_all.extend(lamp_masked);
        phase(ScenePhase::BspAndHud);
        let switches = switched_images(game, &materials);
        mark_restyled(&mut models, switches.iter().map(|(_, switch)| switch));
        let blocking = collisions.len();
        let status = format!(
            "{name}: {drawn} of {} BSP polygons ({textured} textured, {lit} light-mapped); \
             {actors} static mesh actors ({lit_actors} lit, {blocking} blocking, static ones in {static_batches} merged meshes), {meshes} meshes ({missing} not found); {emitter_count} particle emitter actors, {projector_count} projectors; \
             {terrains} terrains ({hidden_terrains} in zones without terrain, {drawn_decorations} decorations), {drawn_pawns} pawns (posed by their scripts while playing), {drawn_attachments} attachments; {script_errors} start-up script errors",
            polygons,
        );
        let sky = sky_info.map(|(location, rotation, zone)| Sky {
            zone,
            position: Vec3::from(to_bevy(location)),
            rotation: unreal_to_bevy(rotator_matrix(rotation)).rotation,
            models: sky_models,
        });
        let center = (min + max) / 2.0;
        let mut scene = Scene {
            models,
            center,
            sky,
            start: start.map(|(location, rotation)| (Vec3::from(to_bevy(location)), rotation.yaw)),
            collision: Some(static_collision(
                model,
                static_terrains,
                collisions,
                solid_meshes,
                lamp_casters,
                lamp_masked_all,
                fixtures,
            )),
            fogs: zone_fogs,
            actors: followers,
            attachments: attached,
            lighting: Some(environment),
            light_bakes: None,
            antiportals,
            light_maps: atlases,
            shadow_surfaces,
            child_scenes,
        };
        phase(ScenePhase::Rest);
        let baked = bake_lamps(&mut scene);
        phase(ScenePhase::Bake);
        match (times.last_mut(), baked) {
            (Some(field), Some(LoadBake::Baked { lamps })) => *field = format!("lamps {} ms", lamps.as_millis()),
            (Some(field), Some(LoadBake::Cached)) => field.push_str(" from cache"),
            _ => {}
        }
        let (reads, reused, held, bytes) = built.finish_texture_reads();
        bevy::log::info!("load: {package} parsed textures {reads}, reused {reused}, retaining {held} ({} KiB)", bytes / 1024);
        bevy::log::info!("load: {package} scene built in {} ms ({})", clock.elapsed().as_millis(), times.join(", "));
        Ok(Self { spawn_models, package: package.to_owned(), game: built, animations: animations.new, vm_animations, assets, scene, played, statics, animated: animated_meshes, vertex_meshes, emitters, sprites, coronas, actor_textures, projector_images, fluids, status, hud, switches })
    }
}


#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/map/scene.rs"]
mod tests;
