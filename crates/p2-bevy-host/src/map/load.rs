use super::*;
use bevy::app::{App, Plugin};
use bevy::ecs::prelude::{Message, MessageReader, MessageWriter};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::schedule::common_conditions::resource_exists;
use bevy::state::prelude::{AppExtStates, NextState, States, in_state};
use bevy_egui::EguiPrimaryContextPass;
use p2_package::ResolveError;

#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MapState {
    #[default]
    Empty,
    Loading,
    Shown,
}

#[derive(Message, Debug, Clone)]
pub struct LoadMap {
    pub package: String,
    pub url: Option<String>,
}

#[derive(Message, Debug, Clone)]
pub struct MapFailed(pub String);

pub struct MapLoadPlugin;

impl Plugin for MapLoadPlugin {
    fn build(&self, app: &mut App) {
        app.init_state::<MapState>().add_message::<LoadMap>().add_message::<MapFailed>().add_systems(
            EguiPrimaryContextPass,
            (request_travel, begin_loads, finish_loads.run_if(in_state(MapState::Loading)), report_lost_vm, drop_failed_map)
                .chain()
                .in_set(MapSystems::Load)
                .run_if(resource_exists::<Session>),
        );
    }
}

impl Session {
    fn loading_package(&self) -> Option<&str> {
        self.pending.as_ref().map(|pending| pending.package.as_str())
    }
}

fn request_travel(mut play: ResMut<Play>, session: Res<Session>, mut loads: MessageWriter<LoadMap>) {
    let Some(world) = play.world_mut() else { return };
    let Some(url) = world.take_travel() else { return };
    let Some(package) = travel_map(&url).map(|map| found_map(world.loader(), &session.root, &map)).or_else(|| session.map().map(str::to_owned)) else { return };
    loads.write(LoadMap { package, url: Some(url) });
}

fn begin_loads(
    mut loads: MessageReader<LoadMap>,
    mut session: ResMut<Session>,
    mut t: SceneTargets,
    mut next: ResMut<NextState<MapState>>,
    mut failed: MessageWriter<MapFailed>,
) {
    let Some(LoadMap { package, url }) = loads.read().last().cloned() else { return };
    let travel = url.is_some();
    match session.begin_load(&package, url, &mut t) {
        Ok(()) => next.set(MapState::Loading),
        Err(error) if travel && t.play.world().is_some() => keep_level(&mut t, &error),
        Err(error) => fail_load(&mut failed, &mut next, &package, error),
    }
}

pub(super) fn keep_level(t: &mut SceneTargets, error: &LoadError) {
    bevy::log::warn!("travel: {error}");
    let told = t.play.world_mut().and_then(|world| {
        world.with_vm(|vm| {
            let text = load_map_text(vm, error);
            vm.travel_failed(&text)
        })
    });
    if let Some(Err(error)) = told {
        bevy::log::warn!("ClientTravelFailed: {error}");
    }
}

/// A package no search path holds gets retail's text (unverified for the map load's own flags); any other failure, ours.
fn load_map_text(vm: &mut Vm<Arc<Loader>>, error: &LoadError) -> String {
    match error {
        LoadError::Resolve(ResolveError::PackageNotFound(package)) | LoadError::Play { source: ResolveError::PackageNotFound(package), .. } => vm.package_not_found_text(package),
        _ => error.to_string(),
    }
}

fn fail_load(failed: &mut MessageWriter<MapFailed>, next: &mut NextState<MapState>, package: &str, error: LoadError) {
    failed.write(MapFailed(format!("{package} could not be loaded: {error}")));
    next.set(MapState::Empty);
}

fn finish_loads(mut session: ResMut<Session>, mut t: SceneTargets, mut next: ResMut<NextState<MapState>>, mut failed: MessageWriter<MapFailed>) {
    let package = session.loading_package().unwrap_or_default().to_owned();
    match session.finish_load(&mut t) {
        None => {}
        Some(Ok(_)) => {
            if let Some(world) = t.play.world_mut() {
                world.hold_reveal();
            }
            next.set(MapState::Shown);
        }
        Some(Err(error)) => fail_load(&mut failed, &mut next, &package, error),
    }
}

fn report_lost_vm(play: Res<Play>, session: Res<Session>, mut next: ResMut<NextState<MapState>>, mut failed: MessageWriter<MapFailed>) {
    if play.world().is_some_and(PlayWorld::vm_lost) {
        let map = session.map().unwrap_or_default();
        failed.write(MapFailed(format!("{map} stopped: the game's script thread crashed. Details are in diagnostics.txt.")));
        next.set(MapState::Empty);
    }
}

fn drop_failed_map(mut failed: MessageReader<MapFailed>, mut session: ResMut<Session>, mut t: SceneTargets) {
    if let Some(MapFailed(failure)) = failed.read().last() {
        bevy::log::error!("{failure}");
        session.clear(&mut t);
        t.scenes.write(p2_render::world::scene::SceneChange::Clear);
    }
}

pub(super) fn play_loader(game: &Game, map: &str) -> Result<(Arc<Loader>, PackageId), ResolveError> {
    Game::add_map(Game::script_loader(&game.system, p2_host::game_dir::user_data(), p2_host::game_dir::game_folder().as_deref())?, map, &LoadProgress::default())
}

pub(super) fn spawn_play_loader<T: Send + 'static>(
    game: &Game,
    map: &str,
    played: Option<Loader>,
    progress: Arc<LoadProgress>,
    then: impl FnOnce(Result<(Arc<Loader>, PackageId), LoadError>) -> Result<T, LoadFailed> + Send + 'static,
) -> std::thread::JoinHandle<Result<T, LoadFailed>> {
    let (system, map) = (game.system.clone(), map.to_owned());
    std::thread::Builder::new()
        .name("map loading".into())
        .stack_size(p2_unreal::SCRIPT_STACK)
        .spawn(move || {
            let started = std::time::Instant::now();
            let loaded = match played {
                Some(loader) => Ok(loader),
                None => Game::script_loader(&system, p2_host::game_dir::user_data(), p2_host::game_dir::game_folder().as_deref()),
            }
            .and_then(|loader| Game::add_map(loader, &map, &progress));
            if loaded.is_ok() {
                bevy::log::info!("load: {map} packages read in {} ms", started.elapsed().as_millis());
            }
            then(loaded.map_err(LoadError::from))
        })
        .map_err(|error| LoadFailed::from(LoadError::Thread(error)))
        .unwrap_or_else(|failed| std::thread::spawn(move || Err(failed)))
}

pub(super) fn configs(system: &Path) -> p2_unreal::ConfigFiles {
    let copies_dir = p2_host::game_dir::game_folder();
    let launch = p2_package::launch_options_for(system);
    let (machine, legacy) = (p2_host::settings::machine_settings(p2_host::game_dir::user_data()), p2_host::settings::read_settings(copies_dir.clone()));
    p2_unreal::ConfigFiles { user_ini: launch.user_ini.clone(), saved_game_ini: launch.saved_game_ini.clone(), machine, legacy, copies_dir }
}

pub(super) fn set_configs(vm: &mut Vm<Arc<Loader>>, configs: p2_unreal::ConfigFiles) {
    let migrate = configs.legacy.section_names().next().is_some();
    vm.set_config_files(configs);
    if migrate {
        vm.migrate_legacy_settings();
        keep_changed_configs(vm);
        if let Some(folder) = p2_host::game_dir::game_folder() {
            p2_host::settings::retire_legacy_settings(&folder);
        }
    }
}

pub(crate) fn keep_changed_configs(vm: &mut Vm<Arc<Loader>>) -> bool {
    let changed = vm.take_changed_configs();
    for config in &changed {
        if let Some(copy) = &config.copy {
            p2_host::settings::write_ini(copy, &config.text);
        }
        if config.file == Some(p2_unreal::ConfigFile::System)
            && let Some(data) = p2_host::game_dir::user_data()
        {
            let machine = p2_host::settings::machine_sections(|key| vm.config_value(p2_unreal::ConfigFile::System, p2_host::window::ENGINE_SECTION, key));
            p2_host::settings::share_machine_keys(&data, &config.written, &machine);
        }
    }
    !changed.is_empty()
}

const DEFAULT_LEVEL_STEPS: i64 = 2500;
const MAP_BYTES_PER_STEP: u64 = 3000;
const PHASE_FILL_LIMIT: f32 = 0.99;

/// Without a `[LevelLoadingData]` count, retail takes the map's size in the Maps folder beside the System folder,
/// wherever the map was found.
pub(super) fn level_loading_steps(ini: Option<&str>, system_dir: &Path, map: &str) -> i64 {
    match ini {
        Some(steps) => i64::from(p2_package::atoi(steps.trim_start())),
        None => std::fs::metadata(system_dir.join("..").join(map_package(map))).map_or(DEFAULT_LEVEL_STEPS, |file| size_steps(file.len())),
    }
}

pub(super) fn size_steps(size: u64) -> i64 {
    i64::try_from(size / MAP_BYTES_PER_STEP).unwrap_or(i64::MAX)
}

pub(super) fn phase_fill(steps: usize, total: i64) -> f32 {
    if total <= 0 {
        return 0.0;
    }
    (steps as f32 / total as f32).min(PHASE_FILL_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::AssetApp;
    use bevy::ecs::message::Messages;
    use bevy::state::prelude::State;

    #[test]
    fn level_loading_steps_follow_the_ini_then_the_map_in_the_fixed_maps_folder() {
        let root = std::env::temp_dir().join(format!("p2-level-loading-{}", std::process::id()));
        let (system, maps, other) = (root.join("System"), root.join("Maps"), root.join("Other"));
        for dir in [&system, &maps, &other] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(maps.join("Town.fuk"), vec![0_u8; 6_000]).unwrap();
        std::fs::write(other.join("Far.fuk"), vec![0_u8; 6_000]).unwrap();
        std::fs::write(maps.join("Empty.fuk"), b"").unwrap();
        assert_eq!(level_loading_steps(Some(" 1954x"), &system, "Town"), 1954);
        assert_eq!(level_loading_steps(Some("x"), &system, "Town"), 0);
        assert_eq!(level_loading_steps(Some("-3"), &system, "Town"), -3);
        assert_eq!(level_loading_steps(None, &system, "Town"), 2);
        assert_eq!(level_loading_steps(None, &system, "Far"), DEFAULT_LEVEL_STEPS);
        assert_eq!(level_loading_steps(None, &system, "Empty"), 0);
        assert_eq!(size_steps(5_862_000), 1954);
    }

    #[test]
    fn phase_fill_clamps_below_full() {
        assert!((phase_fill(977, 1954) - 0.5).abs() < 1e-6);
        assert!((phase_fill(5000, 1954) - PHASE_FILL_LIMIT).abs() < 1e-6);
        assert!(phase_fill(10, 0).abs() < f32::EPSILON);
    }

    fn host() -> App {
        use bevy::app::PluginGroup;
        let root = std::env::temp_dir().join("p2-bevy-host-no-such-install");
        let mut app = App::new();
        app.add_plugins((
            bevy::MinimalPlugins,
            bevy::asset::AssetPlugin::default(),
            bevy::transform::TransformPlugin,
            bevy::state::app::StatesPlugin,
            p2_render::P2RenderPlugins.build().disable::<p2_render::post::gamma::GammaPlugin>().disable::<p2_render::modern::ModernGraphicsPlugin>().disable::<p2_render::effects::wounds::WoundsPlugin>(),
            crate::play::PlayPlugin,
            crate::animation::AnimationPlugin,
            MapLoadPlugin,
        ))
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<bevy::pbr::StandardMaterial>()
        .init_asset::<SkinnedMeshInverseBindposes>()
        .init_asset::<bevy::audio::AudioSource>()
        .init_resource::<Fluids>()
        .init_resource::<MaterialSwitches>()
        .init_resource::<Projectors>()
        .init_resource::<Particles>()
        .init_resource::<SpawnedActors>()
        .init_resource::<Hud>()
        .insert_resource(Session::new(root));
        app
    }

    #[test]
    fn a_map_that_cannot_be_opened_fails_is_dropped_and_no_map_is_loading() {
        let mut app = host();
        app.world_mut().write_message(LoadMap { package: map_package("Nope"), url: None });
        let level = app.world().resource::<p2_render::effects::particle_frame::DrawnParticles>().level;
        app.world_mut().run_schedule(EguiPrimaryContextPass);
        assert_ne!(app.world().resource::<p2_render::effects::particle_frame::DrawnParticles>().level, level);
        let failures: Vec<String> = app.world_mut().resource_mut::<Messages<MapFailed>>().drain().map(|failed| failed.0).collect();
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].contains("Nope"), "{failures:?}");
        app.update();
        assert_eq!(*app.world().resource::<State<MapState>>().get(), MapState::Empty);
        assert!(app.world().resource::<Session>().loading().is_none());
    }

    #[test]
    fn without_an_area_the_canvas_is_left_alone() {
        let mut app = host();
        app.init_resource::<CanvasArea>().init_resource::<bevy_egui::EguiUserTextures>().add_systems(EguiPrimaryContextPass, hud::canvas::paint_map_canvas);
        let canvas = app.world().resource::<Play>().canvas();
        app.world_mut().run_schedule(EguiPrimaryContextPass);
        assert_eq!(app.world().resource::<Play>().canvas(), canvas);
    }
}
