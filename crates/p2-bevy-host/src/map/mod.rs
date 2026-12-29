use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bevy::asset::{Assets, Handle};
use bevy::camera::visibility::Visibility;
use bevy::ecs::prelude::{AnyOf, ChildOf, Commands, Entity, Has, Query, Res, ResMut, Resource, With, Without};
use bevy::ecs::system::SystemParam;
use bevy::image::Image;
use bevy::light::ClusteredDecal;
use bevy::math::{Mat4, UVec2, Vec2, Vec3};
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::mesh::{Mesh, MeshTag};
use bevy::transform::components::Transform;
use bevy::camera::Projection;
use bevy_egui::{EguiContexts, EguiGlobalSettings, PrimaryEguiContext, egui};
use rustc_hash::{FxHashMap, FxHashSet};
use p2_assets::{MeshAnimation, Model, SkeletalMesh, StaticMesh, read_font, read_level, read_mesh_animation, read_model, read_static_mesh, read_static_mesh_materials, read_terrain};
use p2_render_cpu::MeshPlacement;
use p2_bevy_assets::{bone_matrices, rotator_matrix, to_bevy, unreal_mesh_matrix, unreal_to_bevy, unreal_transform};
use p2_package::{LoadedPackage, Loader, Package, PackageId};
use p2_particles::{Emitter, SpriteParticle};
use p2_unreal::{CanvasItem, Kind, ObjectId, ParticleCommand, ProjectorEvent, Vm};

use p2_render::lighting::actor_light::{
    ActorLighting, ActorLit, DEFAULT_MAX_LIGHTS, GLOW_TAG_SHIFT, LightEnvironment, MeshLighting, keep_sections_for_relighting, relit_sections,
};
use crate::play::LevelStatics;
use crate::actors::{
    CoronaActor, EmitterActor, MeshActor, ProjectorActor, SkeletalActor, SpriteActor, antiportal_actor, corona_actor, emitter_actor, location_rotation, mesh_actor, mesh_light,
    projector_actor, skeletal_actor, sprite_actor, zone_ambient, zone_fog,
};
use crate::animation::{Animated, AnimatedMesh, VertexMeshItem, VertexMeshes};
use p2_render::world::components::FollowBone;
use p2_render::world::components::MapScoped;
use p2_bevy_assets::library::{Game, Library, LoadError, LoadProgress, Picture, export_reference};
use hud::loading::read_progress_bar;
use p2_render::world::view::{ActorLook, ActorMaterials, ActorModel, CanvasDrawn, FollowActor, MainView, MapModel, OverlaySlot, SceneView, OVERLAY_LAYERS, spawn_actor_sections};
use p2_render::world::scene::{MovingModel, Scene, SectionView, Sky, LayeredByZone, ZoneCulled};
use p2_render::world::level::{ActorTexture, MaterialSwitches, PendingAssets, SceneAssets, SectionChunks, MaterialCache, SkinMaterial, VertexModel, projector_image, sections_of_static_mesh, skeletal_sections, vertex_model};
use p2_host::frame_times::FrameTimes;
use crate::play::{Play, PlayWorld};
use p2_render::world::level_collision::LevelCollision;
use p2_render::hud::canvas::CanvasStores;

mod coronas;
mod decal_aging;
mod fluids;
pub(crate) mod liquid_flow;
mod hud;
mod load;
mod movie;
mod particles;
pub(crate) mod pipeline_proxies;
mod scene;
mod spawned;
mod sprites;

use hud::{HudAssets, HudWanted, LibraryReads};
pub use hud::Hud;
pub use hud::canvas::CanvasArea;
pub use load::{LoadMap, MapFailed, MapLoadPlugin, MapState};
use load::{configs, play_loader, spawn_play_loader};
use movie::Movies;
pub use particles::{ParticleReport, Particles};
pub use spawned::SpawnedActors;
use spawned::SpawnTargets;
use hud::canvas_actors::HudParams;
pub use fluids::Fluids;
pub(crate) use crate::actors::{FluidActor, fluid_actor};
pub use scene::animate_mesh_with;
use scene::{bsp_only, gradient_column, gradient_image, projector_shape, projector_spans, projector_tag, scene_preparer, texture_rgba};
pub use scene::projector_box;

const P2_MODERN: &str = "P2Modern";
const SHELL: &str = "Shell";
const MENU_OVERLAYS: [((&str, &str), &str); 2] = [(("ShellMenuCW", "AddHelpItem"), "ModernMenuGraft"), (("MenuMain", "AddSocialIcons"), "ModernMenuMain")];

pub struct MapPlugin;

#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum MapSystems {
    Load,
    Paint,
    Present,
    Particles,
    CoronaPlaces,
}

impl bevy::app::Plugin for MapPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        app.add_plugins((MapPresentPlugin, MapCanvasPlugin));
    }
}

pub struct MapCanvasPlugin;

impl bevy::app::Plugin for MapCanvasPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        use bevy::ecs::schedule::IntoScheduleConfigs;
        app.init_resource::<CanvasArea>().init_resource::<p2_render::hud::loading::LoadingBackdrop>().add_systems(bevy::app::Startup, hud::canvas::spawn_hud_camera).add_systems(
            bevy_egui::EguiPrimaryContextPass,
            hud::canvas::paint_map_canvas
                .in_set(MapSystems::Paint)
                .after(MapSystems::Load)
                .run_if(bevy::ecs::schedule::common_conditions::resource_exists::<Session>),
        );
    }
}

pub struct MapPresentPlugin;

impl bevy::app::Plugin for MapPresentPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        use bevy::ecs::schedule::IntoScheduleConfigs;
        app.add_plugins(decal_aging::DecalAgingPlugin)
            .init_resource::<Fluids>()
            .init_resource::<MaterialSwitches>()
            .init_resource::<Projectors>()
            .init_resource::<Particles>()
            .init_resource::<crate::play::ParticleSight>()
            .init_resource::<SpawnedActors>()
            .init_resource::<Hud>()
            .add_systems(bevy::app::Update, coronas::place_coronas.in_set(MapSystems::CoronaPlaces))
            .add_systems(bevy::app::PostUpdate, spawned::count_pending.after(spawned::present_spawned))
            .add_systems(bevy::app::PostUpdate, pipeline_proxies::follow_pipeline_proxies.after(spawned::present_spawned))
            .configure_sets(bevy::app::PostUpdate, MapSystems::Present.in_set(crate::play::PlaySystems::Present).run_if(map_shown))
            .add_systems(
                bevy::app::PostUpdate,
                (
                    spawned::present_spawned,
                    hud::canvas_actors::present_canvas_actors,
                    spawned::present_projections,
                    scene::present_material_switches,
                    fluids::present_fluids,
                    particles::present_particles.in_set(MapSystems::Particles),
                )
                    // Spawns and despawns queued by one part reach the world after the last part, as when all were one system.
                    .chain_ignore_deferred()
                    .in_set(MapSystems::Present),
            );
    }
}

#[derive(SystemParam)]
pub struct SceneTargets<'w, 's> {
    pub assets: AssetStores<'w>,
    pub(crate) models: ActorModels<'w, 's>,
    pub scenes: bevy::ecs::prelude::MessageWriter<'w, p2_render::world::scene::SceneChange>,
    pub animated: ResMut<'w, Animated>,
    pub(crate) vertex_meshes: ResMut<'w, VertexMeshes>,
    pub times: ResMut<'w, FrameTimes>,
    pub play: ResMut<'w, Play>,
    pub commands: Commands<'w, 's>,
    pub(crate) fluids: ResMut<'w, Fluids>,
    pub(crate) switches: ResMut<'w, MaterialSwitches>,
    pub(crate) projectors: ResMut<'w, Projectors>,
    pub(crate) particles: ResMut<'w, Particles>,
    pub(crate) particle_sight: Option<ResMut<'w, crate::play::ParticleSight>>,
    pub(crate) particle_frame: ResMut<'w, p2_render::effects::particle_frame::DrawnParticles>,
    pub(crate) spawned: ResMut<'w, SpawnedActors>,
    pub(crate) hud: ResMut<'w, Hud>,
    pub(crate) painter: ResMut<'w, p2_render::hud::canvas::CanvasPainter>,
}

impl<'w, 's> SceneTargets<'w, 's> {
    fn spawn_targets(&mut self) -> SpawnTargets<'_, 'w, 's> {
        SpawnTargets {
            assets: &mut self.assets,
            spawned: &mut self.spawned,
            particles: &mut self.particles,
            hud: &mut self.hud,
            animated: &mut self.animated,
            vertex_meshes: &mut self.vertex_meshes,
            play: &mut self.play,
            actor_models: &self.models.actor_models,
            followers: &self.models.followers,
            commands: &mut self.commands,
            times: &mut self.times,
        }
    }
}

#[derive(SystemParam)]
pub struct AssetStores<'w> {
    pub images: ResMut<'w, Assets<Image>>,
    pub meshes: ResMut<'w, Assets<Mesh>>,
    pub actor_materials: ActorMaterials<'w>,
    pub sprite_buffers: Option<ResMut<'w, Assets<bevy::render::storage::ShaderBuffer>>>,
    pub audio: Option<ResMut<'w, Assets<bevy::audio::AudioSource>>>,
    pub bindposes: ResMut<'w, Assets<SkinnedMeshInverseBindposes>>,
    pub animated: ResMut<'w, p2_render::effects::animated_images::AnimatedImages>,
}

impl SceneAssets for AssetStores<'_> {
    fn add_mesh(&mut self, mesh: Mesh) -> Handle<Mesh> {
        self.meshes.add(mesh)
    }

    fn add_image(&mut self, image: Image) -> Handle<Image> {
        self.images.add(image)
    }

    fn add_picture(&mut self, picture: Picture) -> Handle<Image> {
        self.animated.add_picture(&mut self.images, picture)
    }

    fn add_bindposes(&mut self, bindposes: SkinnedMeshInverseBindposes) -> Handle<SkinnedMeshInverseBindposes> {
        self.bindposes.add(bindposes)
    }

    fn image_size(&self, image: &Handle<Image>) -> Option<UVec2> {
        self.images.get(image).map(Image::size)
    }
}

#[derive(SystemParam)]
pub(crate) struct ParticleView<'w, 's> {
    pub(crate) statics: Option<Res<'w, LevelStatics>>,
    pub(crate) cameras: Query<'w, 's, &'static Transform, With<SceneView>>,
    pub(crate) projections: Query<'w, 's, &'static Projection, With<SceneView>>,
    pub(crate) zone_culled: Query<'w, 's, &'static Visibility, With<ZoneCulled>>,
}

fn frustum_test(
    cameras: &Query<&'static Transform, With<SceneView>>,
    projections: &Query<&'static Projection, With<SceneView>>,
    origin: Vec3,
) -> impl Fn(Option<(Vec3, Vec3)>) -> bool + use<> {
    let camera = cameras.iter().next();
    let frustum = camera.zip(projections.iter().next()).map(|(camera, projection)| projection.compute_frustum(&bevy::transform::components::GlobalTransform::from(*camera)));
    let at_origin = bevy::math::Affine3A::from_translation(origin);
    move |bounds| match (bounds, &frustum) {
        (Some((min, max)), Some(frustum)) => frustum.intersects_obb(&bevy::camera::primitives::Aabb::from_min_max(min, max), &at_origin, true, true),
        _ => true,
    }
}

#[derive(SystemParam)]
pub(crate) struct CanvasModels<'w, 's> {
    pub(crate) canvas_models: Query<'w, 's, (&'static FollowActor, &'static CanvasDrawn, &'static mut Transform), Without<SceneView>>,
    pub(crate) canvas_sections: Query<'w, 's, (Entity, &'static ChildOf), With<CanvasDrawn>>,
    pub(crate) attached: Query<
        'w,
        's,
        (Entity, &'static FollowActor, &'static mut Transform, &'static mut Visibility, Option<&'static OverlaySlot>),
        (Without<CanvasDrawn>, Without<SceneView>, Without<ZoneCulled>),
    >,
}

#[derive(SystemParam)]
pub(crate) struct ActorModels<'w, 's> {
    pub(crate) followers: Query<'w, 's, (Entity, AnyOf<(&'static FollowActor, &'static FollowBone)>, Option<&'static ChildOf>), Without<CanvasDrawn>>,
    pub(crate) actor_models: Query<'w, 's, (Entity, &'static ActorModel, Has<MapModel>)>,
}

struct CanvasActor {
    restyled: bool,
    actor: ObjectId,
    call: usize,
    entity: Entity,
    slot: Option<usize>,
}

#[derive(Resource)]
pub struct Session {
    root: PathBuf,
    pub library: Library,
    map: Option<String>,
    map_system: Option<PathBuf>,
    pending: Option<PendingLoad>,
    animations: Arc<scene::AnimationPackages>,
    vm_animations: scene::VmAnimations,
    materials: Arc<MaterialCache>,
    fixed_random: bool,
}

#[derive(Resource, Default)]
pub struct Projectors {
    dynamic_decals: FxHashMap<ObjectId, Entity>,
    abandoned: Vec<(Entity, f32)>,
    mover_decals: FxHashMap<ObjectId, spawned::MoverDecal>,
    decal_movers: FxHashSet<ObjectId>,
    projector_actors: FxHashSet<ObjectId>,
    decal_images: FxHashMap<String, Option<(Handle<Image>, Vec2, Option<p2_assets::FinalBlend>)>>,
}

const MAP_EXTENSION: &str = "fuk";

pub fn map_package(name: &str) -> String {
    let stem = name.rsplit_once('.').filter(|(_, extension)| extension.eq_ignore_ascii_case(MAP_EXTENSION)).map_or(name, |(stem, _)| stem);
    Path::new("Maps").join(format!("{stem}.{MAP_EXTENSION}")).display().to_string()
}

fn searched_map(loader: &Loader, map: &str) -> Option<PathBuf> {
    loader.find_file(map).filter(|found| found.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(MAP_EXTENSION)))
}

pub fn found_map(loader: &Loader, root: &Path, map: &str) -> String {
    let Some(found) = searched_map(loader, map).map(|found| std::path::absolute(&found).unwrap_or(found)) else { return map_package(map) };
    found.strip_prefix(root).unwrap_or(&found).display().to_string()
}

pub fn start_map(args: impl IntoIterator<Item = String>, loader: &Loader) -> Option<String> {
    args.into_iter().find(|arg| {
        let map = url_map(arg);
        let path = Path::new(map);
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) || path.is_file() || map.starts_with(['-', '+']) || map.contains('=') {
            return false;
        }
        searched_map(loader, map).is_some()
    })
}

pub fn url_map(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

impl LoadMap {
    pub fn startup(root: &Path, loader: &Loader, system: &p2_package::Ini, args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let url = start_map(args, loader)
            .or_else(|| system.get("URL", "LocalMap").map(str::to_owned))
            .filter(|url| !url_map(url).trim().is_empty())
            .ok_or("no [URL] LocalMap in the system ini")?;
        let map = url_map(&url);
        let package = found_map(loader, root, map);
        if !root.join(&package).is_file() {
            return Err(format!("Startup map {map} could not be found"));
        }
        Ok(Self { package, url: (map != url).then_some(url) })
    }
}

pub fn travel_map(url: &str) -> Option<String> {
    if let Some(map) = crate::saves::load_slot(url).and_then(crate::saves::saved_map) {
        return Some(map);
    }
    let map = p2_unreal::TravelUrl::parse(url).map;
    let name = map.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn despawn_map_scoped(world: &mut bevy::ecs::world::World) {
    let scoped: Vec<Entity> = world.query_filtered::<Entity, With<MapScoped>>().iter(world).collect();
    for entity in scoped {
        if let Ok(entity) = world.get_entity_mut(entity) {
            entity.despawn();
        }
    }
}

pub(crate) fn not_loading(session: Option<Res<Session>>) -> bool {
    session.is_none_or(|session| session.loading().is_none())
}

pub(crate) fn map_shown(session: Option<Res<Session>>, play: Option<Res<Play>>) -> bool {
    session.is_some_and(|session| session.loading().is_none()) && play.is_some_and(|play| play.world().is_some())
}

const TRAVEL_FRAMES: usize = 5;
const VM_START: f32 = 0.03;
const VM_ACTORS_READ: f32 = 0.08;

struct PendingLoad {
    package: String,
    progress: Arc<LoadProgress>,
    task: std::thread::JoinHandle<Result<scene::PreparedScene, LoadFailed>>,
}

struct LoadFailed {
    error: LoadError,
    left: Option<Box<LeftLevel>>,
}

struct LeftLevel {
    vm: Vm<Arc<Loader>>,
    loader: Arc<Loader>,
    origin: Vec3,
}

impl From<LoadError> for LoadFailed {
    fn from(error: LoadError) -> Self {
        Self { error, left: None }
    }
}

pub(crate) struct StartedVm {
    vm: Vm<Arc<Loader>>,
    loader: Arc<Loader>,
    id: PackageId,
    script_errors: usize,
    player: Option<(ObjectId, Option<ObjectId>)>,
    entry_failure: Option<p2_host::inis::EntryFailure>,
}

fn start_vm(
    previous: Option<Vm<Arc<Loader>>>,
    url: Option<&str>,
    loader: Arc<Loader>,
    id: PackageId,
    configs: p2_unreal::ConfigFiles,
    progress: &Arc<LoadProgress>,
    fixed_random: bool,
) -> StartedVm {
    progress.set(VM_START);
    let fresh = previous.is_none();
    let mut vm = match previous {
        Some(mut vm) => {
            if let Err(error) = vm.leave_level(url.unwrap_or_default()) {
                bevy::log::warn!("travel: {error}");
            }
            vm.set_loader(Arc::clone(&loader));
            vm
        }
        None => {
            let mut vm = Vm::new(Arc::clone(&loader));
            if !fixed_random {
                vm.seed_random_from_clock();
            }
            load::set_configs(&mut vm, configs);
            for (retail, ours) in MENU_OVERLAYS {
                if vm.overlay_function((SHELL, retail.0, retail.1), (P2_MODERN, ours, retail.1)) {
                    bevy::log::info!("modern menu: P2Modern.{ours}.{} answers {}.{}", retail.1, retail.0, retail.1);
                } else {
                    bevy::log::info!("modern menu: P2Modern.{ours} not found, retail {}.{}", retail.0, retail.1);
                }
            }
            vm.options.steam_apps = p2_host::install::steam_installed_apps();
            vm
        }
    };
    crate::play::photo::clear_photo_active(&mut vm);
    if let Some(dir) = crate::saves::save_dir() {
        vm.options.data_dir = dir.parent().map(Path::to_path_buf);
        vm.set_save_dir(dir);
    }
    let options = url.and_then(|url| url.find(['?', '#']).map(|i| &url[i..])).unwrap_or_default();
    let save = url.and_then(crate::saves::load_slot).and_then(|slot| {
        let save = crate::saves::read(slot).map_err(|e| e.to_string()).and_then(|data| p2_unreal::SaveGame::decode(&data).map(|save| (save, data.len())).map_err(|e| e.to_string()));
        match save {
            Ok((save, size)) if save.map.eq_ignore_ascii_case(&loader.package(id).name) => Some((save, size)),
            Ok((save, _)) => {
                bevy::log::warn!("load: slot {slot} is of map {}, not the one loaded", save.map);
                None
            }
            Err(error) => {
                bevy::log::warn!("load: slot {slot}: {error}");
                None
            }
        }
    });
    let entry_errors = if p2_unreal::is_entry_map(&loader.package(id).name) {
        0
    } else {
        match load_entry(&mut vm) {
            Ok(errors) => errors,
            Err(failure) => return StartedVm { vm, loader, id, script_errors: 1, player: None, entry_failure: Some(failure) },
        }
    };
    let level_loading = |steps: i64| {
        let bar = Arc::clone(progress);
        p2_unreal::LevelLoading { actors: 0, on_actor: Box::new(move |actors| bar.set(VM_START + (VM_ACTORS_READ - VM_START) * load::phase_fill(actors, steps))) }
    };
    let script_errors = entry_errors + match &save {
        Some((save, size)) => {
            vm.options.level_loading = Some(level_loading(load::size_steps(u64::try_from(*size).unwrap_or(u64::MAX))));
            match vm.restore(id, save) {
                Ok(()) => {
                    bevy::log::info!("load: {} restored from {url:?}", save.map);
                    for line in vm.diagnostics.log.iter().filter(|line| line.starts_with("Load:")) {
                        bevy::log::warn!("{line}");
                    }
                    0
                }
                Err(error) => {
                    bevy::log::warn!("load: {error}");
                    1
                }
            }
        }
        None => {
            let map = loader.package(id).name.clone();
            let key = map.split('.').next().unwrap_or_default();
            let steps = load::level_loading_steps(vm.config_value(p2_unreal::ConfigFile::System, p2_unreal::LEVEL_LOADING_DATA, key).as_deref(), loader.system_dir(), key);
            vm.options.level_loading = Some(level_loading(steps));
            let game_class = match url.and_then(|url| vm.url_game_class(url)).or_else(|| vm.default_game_class()) {
                Some(class) => Ok(class),
                None => vm.find_class("Engine", "GameInfo"),
            };
            let started = match game_class.map(|class| vm.begin_play(id, class, url.unwrap_or_default())) {
                Ok(Ok(errors)) => errors.len(),
                _ => 1,
            };
            for line in vm.diagnostics.retail_gaps.take().iter().flat_map(p2_unreal::RetailGaps::lines) {
                bevy::log::info!("{line}");
            }
            started
        }
    };
    progress.set(VM_ACTORS_READ);
    let player = start_player(&mut vm, options, fresh);
    if save.is_some() {
        let path = |object: Option<ObjectId>| object.map(|o| vm.store.object(o).path.clone());
        bevy::log::info!("load: login gave controller {:?}, pawn {:?}", path(player.map(|p| p.0)), path(player.and_then(|p| p.1)));
    }
    vm.prewarm();
    progress.set(scene::SCENE_START);
    StartedVm { vm, loader, id, script_errors, player, entry_failure: None }
}

fn start_player(vm: &mut Vm<Arc<Loader>>, options: &str, fresh: bool) -> Option<(ObjectId, Option<ObjectId>)> {
    let report = |(actor, event, error)| bevy::log::warn!("{event} {actor}: {error}");
    if fresh {
        vm.finish_load().into_iter().for_each(report);
        if let Err(error) = vm.init_client().and_then(|()| vm.add_viewport_interaction(P2_MODERN, "ModernPhotoMode")) {
            bevy::log::warn!("client: {error}");
        }
    }
    let player = vm.login(options).unwrap_or_else(|error| {
        bevy::log::warn!("login: {error}");
        None
    });
    if fresh {
        if let Err(error) = vm.detail_change() {
            report(error);
        }
    } else {
        vm.finish_load().into_iter().for_each(report);
    }
    player
}

fn load_entry(vm: &mut Vm<Arc<Loader>>) -> Result<usize, p2_host::inis::EntryFailure> {
    let system = vm.loader().system_dir().to_path_buf();
    let inis = p2_host::inis::GameInis::new(&system, p2_host::game_dir::game_folder(), p2_package::launch_options_for(&system));
    if !vm.entry_loads() {
        let failure = inis.entry_failed();
        if failure == p2_host::inis::EntryFailure::Reset {
            p2_package::relaunch();
        }
        return Err(failure);
    }
    inis.entry_loaded();
    Ok(vm.load_entry().map_or(1, |errors| errors.len()))
}

fn open_game<'a>(library: &'a mut Library, system: Option<&Path>) -> Option<&'a mut Game> {
    library.game(system?)
}

const IDLE_ANIMATION: &str = "idle";

fn cached_projector_image(
    cache: &mut FxHashMap<String, Option<(Handle<Image>, Vec2, Option<p2_assets::FinalBlend>)>>,
    game: Option<&mut Game>,
    add: impl FnOnce(Picture) -> Handle<Image>,
    name: &str,
) -> Option<(Handle<Image>, Vec2, Option<p2_assets::FinalBlend>)> {
    if let Some(found) = cache.get(name) {
        return found.clone();
    }
    let found = game.and_then(|game| projector_image(game, add, name));
    cache.insert(name.to_owned(), found.clone());
    found
}

fn spawn_actor_root(commands: &mut Commands, actor: ObjectId, origin: Vec3) -> Entity {
    commands.spawn((MapScoped, ActorModel(actor), Transform::from_translation(origin), Visibility::default())).id()
}

fn shown_place(play: &Play, actor: ObjectId) -> Option<(bool, (p2_math::Vector, p2_math::Rotator))> {
    play.world().and_then(|world| Some((world.actor(actor).is_some_and(|f| f.gone || f.hidden()), world.tick_place(actor)?)))
}

fn map_name(package: &str) -> &str {
    Path::new(package).file_stem().and_then(|s| s.to_str()).unwrap_or_default()
}

impl Session {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            library: Library::new(p2_host::game_dir::user_data()),
            map: None,
            map_system: None,
            pending: None,
            animations: Arc::default(),
            vm_animations: scene::VmAnimations::default(),
            materials: Arc::default(),
            fixed_random: false,
        }
    }

    pub fn with_fixed_random(mut self) -> Self {
        self.fixed_random = true;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn clear(&mut self, t: &mut SceneTargets) {
        self.pending = None;
        t.animated.0.clear();
        t.vertex_meshes.0.clear();
        t.play.set(None);
        let map = self.map.take();
        if let Some(map) = map.as_deref() {
            t.painter.forget_map(map_name(map));
        }
        if let Some(game) = open_game(&mut self.library, self.map_system.as_deref()) {
            game.forget_textures();
        }
        self.map_system = None;
        t.hud.leave_map(map.as_deref().map(map_name), &mut t.commands);
        t.commands.queue(despawn_map_scoped);
        t.commands.remove_resource::<LevelStatics>();
        *t.projectors = Projectors::default();
        *t.spawned = SpawnedActors::default();
        t.assets.actor_materials.forget_spawned();
        self.materials = Arc::default();
        *t.particles = Particles::default();
        if let Some(sight) = t.particle_sight.as_deref_mut() {
            *sight = crate::play::ParticleSight::default();
        }
        t.particle_frame.leave_level();
        *t.fluids = Fluids::default();
    }

    pub fn load_map(&mut self, package: &str, t: &mut SceneTargets) -> Result<String, LoadError> {
        self.clear(t);
        self.start_map(package, t)
    }

    pub fn begin_load(&mut self, package: &str, url: Option<String>, t: &mut SceneTargets) -> Result<(), LoadError> {
        let system = Library::system_of(&self.root, package);
        p2_host::inis::start_game(&self.root, &system);
        let (game, id) = self.library.open(&self.root, package)?;
        p2_host::game_dir::enter_game(&self.root, &game.system);
        let prepare = scene_preparer(game, id, package, t);
        let map_name = map_name(package);
        let canvas = t.play.canvas();
        if url.is_some()
            && let Some(world) = t.play.world_mut()
        {
            for _ in 0..TRAVEL_FRAMES {
                world.hud(canvas);
            }
        }
        let left = url.as_ref().and_then(|_| t.play.world()).map(|world| (Arc::clone(world.loader()), world.origin()));
        let previous = url.as_ref().and_then(|_| t.play.take_vm());
        let played = previous.as_ref().map(|vm| Loader::clone(vm.loader()));
        let configs = configs(&system);
        let progress = Arc::new(LoadProgress::default());
        let thread_progress = Arc::clone(&progress);
        let fixed_random = self.fixed_random;
        let task = spawn_play_loader(game, map_name, played, Arc::clone(&progress), move |loaded| {
            let (loader, id) = match loaded {
                Ok(loaded) => loaded,
                Err(error) => {
                    let left = previous.zip(left).map(|(vm, (loader, origin))| Box::new(LeftLevel { vm, loader, origin }));
                    return Err(LoadFailed { error, left });
                }
            };
            let started = std::time::Instant::now();
            let vm = start_vm(previous, url.as_deref(), loader, id, configs, &thread_progress, fixed_random);
            bevy::log::info!("load: VM started in {} ms", started.elapsed().as_millis());
            Ok(prepare(vm, &thread_progress)?)
        });
        self.pending = Some(PendingLoad { package: package.to_owned(), progress, task });
        Ok(())
    }

    pub fn map(&self) -> Option<&str> {
        self.map.as_deref()
    }

    pub fn loading(&self) -> Option<f32> {
        self.pending.as_ref().map(|pending| pending.progress.get())
    }

    pub fn finish_load(&mut self, t: &mut SceneTargets) -> Option<Result<String, LoadError>> {
        if !self.pending.as_ref()?.task.is_finished() {
            return None;
        }
        let PendingLoad { package, task, .. } = self.pending.take()?;
        let prepared = match task.join() {
            Ok(Ok(prepared)) => prepared,
            Ok(Err(LoadFailed { error, left: Some(left) })) => return Some(Ok(self.take_back(left, &error, t))),
            Ok(Err(LoadFailed { error, left: None })) => return Some(Err(error)),
            Err(_) => return Some(Err(LoadError::Panicked { package })),
        };
        let started = std::time::Instant::now();
        self.clear(t);
        let shown = self.show_scene(prepared, t);
        bevy::log::info!("load: scene shown in {} ms (main thread)", started.elapsed().as_millis());
        Some(shown)
    }

    fn take_back(&self, left: Box<LeftLevel>, error: &LoadError, t: &mut SceneTargets) -> String {
        let LeftLevel { vm, loader, origin } = *left;
        let player = vm.player().map(|controller| (controller, vm.store.read_or(controller, p2_unreal::classes::Controller::Pawn, None)));
        t.play.set(Some(PlayWorld::new(vm, loader, -origin, player, self.root.join("Music"))));
        load::keep_level(t, error);
        error.to_string()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{MENU_OVERLAYS, MapScoped, despawn_map_scoped, found_map, map_package, start_map};

    #[test]
    fn map_names_become_package_paths() {
        let expected = PathBuf::from("Maps").join("Startup.fuk").display().to_string();
        assert_eq!(map_package("Startup.fuk"), expected);
        assert_eq!(map_package("Startup"), expected);
    }

    #[test]
    fn travel_takes_the_map_the_search_paths_find() {
        let base = std::env::temp_dir().join(format!("p2-found-map-{}", std::process::id()));
        let (root, shared) = (base.join("Game"), base.join("Shared"));
        for dir in [root.join("System"), root.join("Maps"), shared.join("Maps")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(root.join("Maps").join("Own.fuk"), b"").unwrap();
        std::fs::write(shared.join("Maps").join("Base.fuk"), b"").unwrap();
        let loader = p2_package::Loader::new(&root.join("System"), &[r"..\Maps\*.fuk".into(), r"..\..\Shared\Maps\*.fuk".into()]).unwrap();
        assert_eq!(found_map(&loader, &root, "Own"), map_package("Own"));
        assert_eq!(found_map(&loader, &root, "Own.fuk"), map_package("Own"));
        assert_eq!(found_map(&loader, &root, "Base"), shared.join("Maps").join("Base.fuk").display().to_string());
        assert_eq!(found_map(&loader, &root, "Missing"), map_package("Missing"));
    }

    #[test]
    fn leaving_a_map_despawns_what_was_made_for_it() {
        let mut world = bevy::ecs::world::World::new();
        let root = world.spawn(MapScoped).id();
        let child = world.spawn(bevy::ecs::prelude::ChildOf(root)).id();
        let overlay = world.spawn(MapScoped).id();
        let kept = world.spawn_empty().id();
        despawn_map_scoped(&mut world);
        assert!([root, child, overlay].iter().all(|&entity| world.get_entity(entity).is_err()));
        assert!(world.get_entity(kept).is_ok());
    }

    #[test]
    fn startup_resolves_game_options_and_expansion_ini_before_loading() {
        use super::{LoadMap, Loader, Vm};
        use p2_package::{Ini, LaunchOptions};
        use p2_test_package::PackageBuilder;

        let mut scripts = PackageBuilder::new("Modes");
        for name in ["Base", "Addon", "Custom"] {
            scripts.class(name, None);
        }
        let root = scripts.write_to_temp("startup-target").unwrap();
        let system = root.join("System");
        let copies = root.join("Copies");
        let maps = root.join("Maps");
        for dir in [&system, &maps, &copies.join("System")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for map in ["Lobby", "Addon", "UserMap"] {
            std::fs::write(root.join(map_package(map)), []).unwrap();
        }
        let base = "[URL]\nLocalMap=Lobby.fuk\n[Engine.Engine]\nDefaultGame=Modes.Base";
        let addon = "[URL]\nLocalMap=Addon\n[Engine.Engine]\nDefaultGame=Modes.Addon";
        let name = "Expansion.ini";
        std::fs::write(system.join(name), base).unwrap();
        std::fs::write(copies.join("System").join(name), addon).unwrap();
        let launch = LaunchOptions { ini: Some(name.into()), ..Default::default() };
        let mut loader = Loader::new(&system, &[r"..\Maps\*.fuk".into(), r"..\*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let loader = std::sync::Arc::new(loader);
        let mut vm = Vm::new(loader.clone());
        let custom = "UserMap.fuk?Game=Modes.Custom?Mutator=Extras.One#Door";
        for (dir, map, mode) in [(None, "Lobby", "Base"), (Some(copies), "Addon", "Addon")] {
            let ini = p2_host::inis::GameInis::new(&system, dir, &launch).read(name);
            vm.add_config("System", ini.clone());
            let target = LoadMap::startup(&root, &loader, &ini, ["-log".into(), "Missing".into()]).unwrap();
            assert_eq!(target.package, map_package(map));
            assert!(target.url.is_none());
            assert_eq!(vm.default_game_class(), Some(vm.find_class("Modes", mode).unwrap()));
            let target = LoadMap::startup(&root, &loader, &ini, [custom.into(), map.into()]).unwrap();
            assert_eq!(target.package, map_package("UserMap"));
            assert_eq!(target.url.as_deref(), Some(custom));
            assert_eq!(vm.url_game_class(target.url.as_deref().unwrap()), Some(vm.find_class("Modes", "Custom").unwrap()));
        }
        for value in ["", "?Game=Modes.Custom"] {
            let ini = Ini::parse(&format!("[URL]\nLocalMap={value}"));
            assert_eq!(LoadMap::startup(&root, &loader, &ini, []).unwrap_err(), "no [URL] LocalMap in the system ini");
        }
        let missing = Ini::parse("[URL]\nLocalMap=Gone?Game=Modes.Base");
        assert_eq!(LoadMap::startup(&root, &loader, &missing, []).unwrap_err(), "Startup map Gone could not be found");
    }

    #[test]
    fn start_map_skips_what_names_no_map() {
        let base = std::env::temp_dir().join(format!("p2-game-start-map-{}", std::process::id()));
        let (root, shared) = (base.join("Game"), base.join("Shared"));
        for dir in [root.join("System"), root.join("Maps"), shared.join("Maps")] {
            std::fs::create_dir_all(dir).expect("making the test folders");
        }
        let maps = root.join("Maps");
        std::fs::write(maps.join("Church.fuk"), b"").expect("writing the test map");
        std::fs::write(shared.join("Maps").join("Base.fuk"), b"").expect("writing the shared map");
        let root = p2_package::Loader::new(&root.join("System"), &[r"..\Maps\*.fuk".into(), r"..\..\Shared\Maps\*.fuk".into()]).expect("the folders are read");
        let args = |list: &[&str]| list.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        let file = maps.join("Church.fuk").display().to_string();
        let skipped = args(&["C:\\Games\\p2-game.exe", file.as_str(), "-windowed", "+connect", "Game=x", "Nope", "Church"]);
        assert_eq!(start_map(skipped, &root).as_deref(), Some("Church"));
        assert_eq!(start_map(args(&["Church.fuk"]), &root).as_deref(), Some("Church.fuk"));
        assert_eq!(start_map(args(&["Nope", "-log", "x=1"]), &root), None);
        assert_eq!(start_map(args(&[file.as_str()]), &root), None);
        assert_eq!(start_map(Vec::new(), &root), None);
        assert_eq!(start_map(args(&["Church?Mutator=Pkg.Extra"]), &root).as_deref(), Some("Church?Mutator=Pkg.Extra"));
        assert_eq!(start_map(args(&["-log", "Base"]), &root).as_deref(), Some("Base"));
        assert_eq!(super::url_map("Church?Mutator=Pkg.Extra"), "Church");
    }

    #[test]
    fn the_compiled_image_page_and_host_agree_on_the_render_device_keys() {
        use p2_host::settings::{
            MODERN_AA_QUALITY, MODERN_ANTI_ALIASING, MODERN_BLOOM, MODERN_FILTERING, MODERN_PHOTO_FULL_SIZE, MODERN_PHOTO_SCALE, MODERN_RENDER_SCALE, MODERN_SHARPEN, QUERIES,
        };
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../script/P2Modern");
        let bytes = std::fs::read(folder.join("P2Modern.u")).expect("our P2Modern.u");
        let package = p2_package::Package::parse(&bytes).unwrap();
        use p2_script::{Callee, Expr, ScriptObject};
        let verify = |class: &str, method: &str, keys: &[&str], required: &[&str]| {
            let at = package.export_by_path(&format!("{class}.{method}")).expect("compiled menu function");
            let Some(ScriptObject::Function(function)) = p2_script::read_export(&package, &bytes, at).unwrap() else { panic!("missing {class}.{method}") };
            let statements = p2_script::decode_script(&package, &function.base.script, function.base.script_size).unwrap();
            let (mut calls, mut rows) = (Vec::new(), Vec::new());
            for statement in statements {
                statement.expr.visit(&mut |expr| {
                    let Expr::Call { callee, args } = expr else { return };
                    let name = match *callee {
                        Callee::Virtual(index) | Callee::Global(index) => package.name(index),
                        Callee::Final(index) => package.object_name(index).unwrap(),
                        _ => return,
                    };
                    calls.push(name);
                    if matches!(name, "AddLevelSlider" | "AddLevelCombo" | "AddRow") {
                        let Expr::StringConst(key) = &args[1] else { panic!("expected a settings key in {class}.{method}") };
                        rows.push(key.clone());
                    }
                });
            }
            let source = std::fs::read_to_string(folder.join(format!("Classes/{class}.uc"))).unwrap();
            let expected: Vec<_> = keys.iter().map(|key| {
                assert!(QUERIES.contains(key));
                let name = key.split_whitespace().last().unwrap();
                assert!(source.contains(&format!("\"{name}\"")));
                name
            }).collect();
            assert_eq!(rows, expected, "rebuild P2Modern.u for {class}.{method}");
            for call in required {
                assert!(source.contains(&format!("{call}();")) && calls.contains(call), "{class}.{method} should call {call}");
            }
        };
        let image = [MODERN_ANTI_ALIASING, MODERN_BLOOM, MODERN_SHARPEN, MODERN_AA_QUALITY, MODERN_RENDER_SCALE, MODERN_FILTERING];
        verify("ModernMenuImage", "CreateMenuContents", &image, &["AddPhotoOutputRows", "LoadRows"]);
        verify("ModernMenuPhotoPicture", "AddPageRows", &[], &["AddPhotoOutputRows"]);
        verify("ModernMenuPhotoPicture", "LoadSliders", &[], &["LoadRows"]);
        verify("ModernMenuPage", "AddPhotoOutputRows", &[MODERN_PHOTO_SCALE, MODERN_PHOTO_FULL_SIZE], &[]);
    }

    #[test]
    fn a_menu_overlay_class_declares_only_the_function_it_answers() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../script/P2Modern/P2Modern.u");
        let package = p2_package::Package::parse(&std::fs::read(path).expect("our P2Modern.u")).expect("parsing P2Modern.u");
        for ((_, function), class) in MENU_OVERLAYS {
            let at = package.exports.iter().position(|export| export.package_index == 0 && package.name(export.object_name) == class).expect("the overlay class");
            let declared: Vec<&str> = package
                .exports
                .iter()
                .filter(|export| export.package_index == at as i32 + 1 && package.object_name(export.class_index) != Some("TextBuffer"))
                .map(|export| package.name(export.object_name))
                .collect();
            assert_eq!(declared, [function], "P2Modern.{class} runs on the retail page object, which has none of its other members");
        }
    }
}
