use super::*;
use bevy::app::App;
use bevy::ecs::change_detection::Mut;
use p2_render::world::scene::{ModelView, SceneChange, SectionSource};

const PROP: ObjectId = ObjectId::from_index(3);
const PEER: ObjectId = ObjectId::from_index(5);
const NEAR: &str = "Street.Near";
const FAR: &str = "Street.Far";
const MISSING: &str = "Street.Missing";
const OLD: &str = "old";
const NEIGHBOUR: &str = "neighbour";

#[derive(Clone, Copy, Debug)]
enum Route {
    Placed,
    Follower,
}

struct Street {
    app: App,
    route: Route,
    old: Handle<Mesh>,
    look: MeshActor,
}

impl Street {
    fn new(tag: &str, route: Route) -> Self {
        const FILE: &str = "System/Street.u";
        let mut package = p2_test_package::PackageBuilder::new("Street");
        let class = package.class(STATIC_MESH_CLASS, None);
        for name in ["Near", "Far"] {
            package.static_mesh(class, name, [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        }
        let tag = format!("pending-{tag}-{route:?}");
        let system = package.write_to_temp(&format!("{tag}/System")).unwrap();
        std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
        let root = system.parent().unwrap();

        let (mut vm, actor) = mesh_fixture(&format!("{tag}-look"));
        let mesh = vm.stub(NEAR, STATIC_MESH_CLASS);
        assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
        let mut look = MeshActor { object: PROP, movable: false, scale: [1.0; 3].into(), skins: Vec::new(), ..mesh_actor(&vm, actor).unwrap() };
        look.lighting.unlit = true;

        let mut app = load::tests::host();
        app.init_resource::<p2_render::effects::wounds::WoundSplats>().add_plugins(MapPresentPlugin);
        let world = app.world_mut();
        let mut session = world.resource_mut::<Session>();
        session.library = Library::new(None);
        session.library.open(root, FILE).unwrap();
        session.map_system = Some(Library::system_of(root, FILE));
        world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));

        let (old, _) = triangle(&mut world.resource_mut::<Assets<Mesh>>());
        let (mut models, mut actors) = (Vec::new(), Vec::new());
        for (actor, x) in [(PROP, 1.0), (PEER, 2.0)] {
            let sections = vec![SectionView { source: SectionSource::Fixed(actor), ..SectionView::textured(old.clone(), None) }];
            let transform = Transform::from_xyz(x, 0.0, 0.0);
            match route {
                Route::Placed => models.push(ModelView { sections, instances: vec![transform], zone: None, casts: true }),
                Route::Follower => {
                    let follow = FollowActor { actor, scale: look.scale, pre_pivot: look.pre_pivot, skeletal: None };
                    actors.push(MovingModel { sections, transform, follow, lit: None, lod: None, only_from: None, fixed: true });
                }
            }
        }
        let scene = Scene {
            models,
            placements: Default::default(),
            center: Vec3::ZERO,
            sky: None,
            start: None,
            collision: None,
            fogs: Vec::new(),
            actors,
            attachments: Vec::new(),
            lighting: None,
            light_bakes: None,
            antiportals: Vec::new(),
            light_maps: Vec::new(),
            shadow_surfaces: Default::default(),
            child_scenes: Vec::new(),
        };
        world.write_message(SceneChange::Show(Box::new(scene)));
        app.update();
        let mut street = Self { app, route, old, look };
        street.check(&[OLD]);
        street
    }

    fn spawned(&mut self) -> Mut<'_, SpawnedActors> {
        self.app.world_mut().resource_mut::<SpawnedActors>()
    }

    fn play(&mut self) -> &mut PlayWorld {
        self.app.world_mut().resource_mut::<Play>().into_inner().world_mut().unwrap()
    }

    fn request(&mut self, path: &str, far: Option<&str>) {
        let lod = far.map(|far| (Arc::<[(f32, usize)]>::from([(500.0, 1)]), vec![far.to_owned()]));
        let look = MeshActor { static_mesh: path.to_owned(), lod, ..self.look.clone() };
        self.play().report_look(PROP, Some(look));
        self.app.update();
    }

    fn key(&self, path: &str) -> ModelKey {
        let mut skins = self.look.skins.clone();
        take_skin_colors(&mut skins);
        static_model_key(path, &skins)
    }

    fn hold(&mut self, path: &str) {
        let task = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default).spawn(std::future::pending());
        let key = self.key(path);
        self.spawned().spawn_builds.insert(key, ModelBuild { task });
    }

    fn release(&mut self, path: &str) {
        let key = self.key(path);
        assert!(self.spawned().spawn_builds.shift_remove(&key).is_some());
        self.app.update();
    }

    #[track_caller]
    fn finish(&mut self, path: &str) {
        let key = self.key(path);
        let start = std::time::Instant::now();
        while self.spawned().spawn_builds.get(&key).is_some_and(|build| !build.task.is_finished()) {
            assert!(start.elapsed().as_secs() < 10, "{path} did not finish");
            std::thread::yield_now();
        }
        self.app.update();
        assert!(self.spawned().spawn_models.contains_key(&key), "{path} was not taken in");
    }

    #[track_caller]
    fn check(&mut self, expected: &[&str]) {
        let keys = [NEAR, FAR].map(|path| (path, self.key(path)));
        let world = self.app.world_mut();
        let models = &world.resource::<SpawnedActors>().spawn_models;
        let built: Vec<_> = keys
            .into_iter()
            .filter_map(|(path, key)| match models.get(&key)? {
                Some(SpawnModel::Static { sections, .. }) => Some((sections[0].mesh.clone(), path)),
                _ => None,
            })
            .collect();
        let mut shown: Vec<_> = world
            .query::<(&Mesh3d, &Transform, Option<&FollowActor>)>()
            .iter(world)
            .filter_map(|(mesh, place, follow)| {
                if mesh.0 == self.old {
                    return Some(if place.translation.x as i32 == 1 { OLD } else { NEIGHBOUR });
                }
                follow.filter(|follow| follow.actor == PROP)?;
                Some(built.iter().find(|(built, _)| *built == mesh.0).map_or("unknown", |&(_, path)| path))
            })
            .collect();
        shown.sort_unstable();
        let mut expected = [expected, &[NEIGHBOUR]].concat();
        expected.sort_unstable();
        assert_eq!(shown, expected, "{:?}", self.route);
    }
}

#[test]
fn a_replaced_prop_stays_until_its_new_mesh_is_built() {
    for route in [Route::Placed, Route::Follower] {
        let mut street = Street::new("swap", route);
        street.hold(NEAR);
        street.request(NEAR, None);
        street.check(&[OLD]);
        street.app.update();
        street.check(&[OLD]);
        street.release(NEAR);
        street.check(&[OLD]);
        street.finish(NEAR);
        street.check(&[NEAR]);

        street.hold(FAR);
        street.request(FAR, None);
        street.check(&[NEAR]);
        street.release(FAR);
        street.finish(FAR);
        street.check(&[FAR]);
        street.request(NEAR, None);
        street.check(&[NEAR]);
    }
}

#[test]
fn a_replaced_prop_stays_until_every_distance_level_is_built() {
    for route in [Route::Placed, Route::Follower] {
        let mut street = Street::new("levels", route);
        street.hold(FAR);
        street.request(NEAR, Some(FAR));
        street.finish(NEAR);
        street.check(&[OLD]);
        street.release(FAR);
        street.check(&[OLD]);
        street.finish(FAR);
        street.check(&[NEAR, FAR]);
    }
}

#[test]
fn a_tinted_replacement_carries_the_room_restriction_to_each_distance_level() {
    use p2_render::world::{level_collision::StaticCollision, scene::ZoneCulled};
    let mut street = Street::new("rooms", Route::Placed);
    let leaf = p2_assets::Leaf { zone: 0, permeating: 0, volumetric: 0, visible_zones: 1 };
    let collision = StaticCollision {
        model: Model { leaves: vec![leaf], ..Default::default() },
        terrains: Vec::new(),
        meshes: Vec::new(),
        mesh_set: Default::default(),
        solid_meshes: Vec::new(),
        solid_set: Default::default(),
        bsp_opaque: Default::default(),
        lamp_casters: Vec::new(),
        lamp_masked: Vec::new(),
        fixtures: Vec::new(),
    };
    street.app.insert_resource(LevelCollision(Some(Arc::new(collision))));
    street.look.skins = vec![Some(SkinMaterial::Constant { color: [135; 4], two_sided: true, alpha_blend: false })];
    street.hold(FAR);
    for only_from in [Some(vec![0, 3]), Some(Vec::new()), None] {
        street.look.only_from.clone_from(&only_from);
        street.request(NEAR, Some(FAR));
        if only_from == Some(vec![0, 3]) {
            street.finish(NEAR);
            street.release(FAR);
            street.finish(FAR);
        }
        street.check(&[NEAR, FAR]);
        let world = street.app.world_mut();
        let mut roots = world.query::<(&ActorModel, Option<&ZoneCulled>)>();
        let shown_from: Vec<_> = roots.iter(world).filter(|(actor, _)| actor.0 == PROP).map(|(_, zone)| zone.and_then(|z| z.only_from.clone())).collect();
        assert_eq!(shown_from, [only_from.clone(), only_from]);
    }
}

#[test]
fn a_replacement_overtaken_by_a_later_one_never_shows() {
    for route in [Route::Placed, Route::Follower] {
        let mut street = Street::new("overtaken", route);
        street.request(NEAR, None);
        street.hold(FAR);
        street.request(FAR, None);
        street.check(&[OLD]);
        street.finish(NEAR);
        street.check(&[OLD]);
        street.release(FAR);
        street.finish(FAR);
        street.check(&[FAR]);
    }
}

#[test]
fn a_prop_hidden_or_destroyed_while_its_new_mesh_is_built_leaves_at_once() {
    for route in [Route::Placed, Route::Follower] {
        for destroyed in [false, true] {
            let mut street = Street::new(if destroyed { "destroyed" } else { "hidden" }, route);
            street.hold(NEAR);
            street.request(NEAR, None);
            street.check(&[OLD]);
            if destroyed {
                street.play().destroy(PROP);
            } else {
                street.play().report_look(PROP, None);
            }
            street.app.update();
            street.check(&[]);
            street.release(NEAR);
            street.check(&[]);
            assert_eq!(street.spawned().pending(), 0);
        }
    }
}

#[test]
fn a_fading_replacement_waits_for_one_build_and_keeps_the_latest_colour() {
    let mut street = Street::new("waiting-colour", Route::Placed);
    let skin = |shade| Some(SkinMaterial::Constant { color: [shade; 4], two_sided: true, alpha_blend: false });
    street.look.skins = vec![skin(0)];
    street.hold(NEAR);
    for shade in [12, 85, 180] {
        street.look.skins[0] = skin(shade);
        street.request(NEAR, None);
        street.check(&[OLD]);
        assert_eq!(street.spawned().replacement_colors[&PROP], [[shade; 4]]);
        assert_eq!(street.spawned().spawn_waiting.len(), 1);
    }
    street.release(NEAR);
    street.finish(NEAR);
    street.check(&[NEAR]);
    assert!(street.spawned().replacement_colors.is_empty());
}

#[test]
fn a_replaced_prop_leaves_when_its_new_mesh_cannot_be_found() {
    for route in [Route::Placed, Route::Follower] {
        let mut street = Street::new("missing", route);
        street.request(MISSING, None);
        street.check(&[OLD]);
        street.finish(MISSING);
        street.check(&[]);
        assert_eq!(street.spawned().pending(), 0);
    }
}
