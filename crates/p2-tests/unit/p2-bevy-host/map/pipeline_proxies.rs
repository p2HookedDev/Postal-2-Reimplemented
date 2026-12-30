use super::*;
use bevy::camera::visibility::VisibilityRange;
use bevy::app::App;
use bevy::ecs::system::SystemId;
use bevy::mesh::Mesh3d;
use p2_host::settings::{MODERN_FADE_IN, MODERN_GRAPHICS};
use p2_render::world::scene::{Skin, SkinJoint};

#[test]
fn static_proxies_get_their_own_color_buffers_without_changing_spawn_meshes() {
    let mut meshes = Assets::<Mesh>::default();
    let originals = [713, 3380, 361].map(|count| {
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::all());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; count]);
        SectionView::textured(meshes.add(mesh), None)
    });
    let copies = static_proxy_sections(&mut meshes, &originals);
    assert_eq!(copies.len(), originals.len());
    for (original, copy) in originals.iter().zip(copies) {
        let source = meshes.get(&original.mesh).expect("spawn mesh");
        let proxy = meshes.get(&copy.mesh).expect("proxy mesh");
        assert!(copy.no_scene_lights);
        assert!(source.attribute(Mesh::ATTRIBUTE_COLOR).is_none());
        assert_eq!(proxy.attribute(Mesh::ATTRIBUTE_COLOR).expect("lit layout").len(), source.count_vertices());
    }
}

struct Loading {
    app: App,
    follow: SystemId,
}

#[derive(Debug, PartialEq)]
struct Copies {
    plain: Vec<Entity>,
    fading: Vec<Entity>,
}

fn graphics(modern: &str, fade_in: &str) -> Settings {
    Settings::read(|query| match query {
        MODERN_GRAPHICS => modern.to_owned(),
        MODERN_FADE_IN => fade_in.to_owned(),
        _ => String::new(),
    })
}

impl Loading {
    fn new(settings: Settings) -> Self {
        let mut app = load::tests::host();
        let world = app.world_mut();
        world.insert_resource(LoadHold(true));
        world.insert_resource(settings);
        world.init_resource::<p2_render::world::view::ShownScene>();
        let animated = AnimatedMesh::two_bones();
        let mut section = SectionView::textured(Handle::default(), None);
        section.skin = Some(Skin { inverse_bindposes: Handle::default(), bind: Arc::from([Transform::IDENTITY; 2]) });
        let person = SpawnModel::Skeletal { mesh: Arc::clone(&animated.mesh), sections: vec![section], animated };
        let mut actors = world.resource_mut::<SpawnedActors>();
        actors.spawn_models.insert(spawned::ModelKey::Skeletal { path: "Street.Person".into(), skins: Vec::new() }, Some(person));
        actors.spawn_models.insert(spawned::static_model_key("Street.Missing", &[]), None);
        let follow = world.register_system(follow_pipeline_proxies);
        let mut loading = Self { app, follow };
        loading.add_prop("Street.Lamp");
        loading
    }

    fn add_prop(&mut self, path: &str) {
        let world = self.app.world_mut();
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::all());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3]);
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let model = SpawnModel::Static { mesh: Arc::default(), sections: vec![SectionView::textured(mesh, None)] };
        world.resource_mut::<SpawnedActors>().spawn_models.insert(spawned::static_model_key(path, &[]), Some(model));
    }

    fn step(&mut self) -> Copies {
        let world = self.app.world_mut();
        world.run_system(self.follow).expect("the copies follow the load");
        let mut copies = Copies { plain: Vec::new(), fading: Vec::new() };
        for (section, range) in world.query_filtered::<(Entity, Option<&VisibilityRange>), (With<PipelineProxy>, With<Mesh3d>)>().iter(world) {
            assert!(range.is_none_or(|range| *range == PROXY_FADE));
            let kind = if range.is_some() { &mut copies.fading } else { &mut copies.plain };
            kind.push(section);
        }
        copies.plain.sort_unstable();
        copies.fading.sort_unstable();
        let roots = world.query_filtered::<Entity, (With<PipelineProxy>, With<MapScoped>)>().iter(world).count();
        assert_eq!(roots, copies.plain.len() + copies.fading.len(), "every model here has one section, so a spare root is stranded");
        copies
    }

    fn settled(&mut self) -> Copies {
        let copies = self.step();
        assert_eq!(self.step(), copies, "a second frame changed the copies");
        copies
    }

    fn choose(&mut self, settings: &Settings) -> Copies {
        self.app.insert_resource(settings.clone());
        self.settled()
    }

    fn joints(&mut self) -> usize {
        let world = self.app.world_mut();
        world.query::<&SkinJoint>().iter(world).count()
    }
}

#[test]
fn only_a_mode_that_fades_actors_gets_fading_copies() {
    for (modern, fade_in, fading) in [("False", "4", 0), ("True", "0", 0), ("True", "1", 2), ("True", "", 2)] {
        let mut loading = Loading::new(graphics(modern, fade_in));
        let copies = loading.settled();
        assert_eq!((copies.plain.len(), copies.fading.len()), (2, fading), "modern {modern}, fade in {fade_in:?}");
        assert_eq!(loading.joints(), 2 + fading);
    }
}

#[test]
fn enabling_fades_before_the_scene_is_ready_does_not_consume_the_change() {
    let mut loading = Loading::new(graphics("False", "4"));
    loading.app.world_mut().remove_resource::<Settings>();
    let plain = loading.settled();
    assert_eq!((plain.plain.len(), plain.fading.len()), (2, 0));
    let scene = loading.app.world_mut().remove_resource::<p2_render::world::view::ShownScene>().unwrap();
    assert_eq!(loading.choose(&graphics("True", "4")), plain);
    loading.app.insert_resource(scene);
    let both = loading.settled();
    assert_eq!(both.plain, plain.plain);
    assert_eq!(both.fading.len(), 2);
}

#[test]
fn a_settings_change_during_the_hold_replaces_only_the_fading_copies() {
    let (classic, modern, unfaded) = (graphics("False", "4"), graphics("True", "4"), graphics("True", "0"));
    let mut loading = Loading::new(classic.clone());
    let first = loading.settled();
    assert_eq!((first.plain.len(), first.fading.len()), (2, 0));
    for (settings, fading) in [(&modern, 2), (&unfaded, 0), (&modern, 2), (&classic, 0), (&modern, 2)] {
        let copies = loading.choose(settings);
        assert_eq!(copies.plain, first.plain, "the plain copies were made again");
        assert_eq!(copies.fading.len(), fading);
        assert_eq!(loading.joints(), 2 + fading, "a removed copy left its joints behind");
    }

    loading.add_prop("Street.Bin");
    let late = loading.settled();
    assert_eq!((late.plain.len(), late.fading.len()), (3, 3));
    loading.add_prop("Street.Sign");
    let both = loading.choose(&classic);
    assert_eq!((both.plain.len(), both.fading.len()), (4, 0), "a model that arrives with the change still gets its plain copy");

    loading.app.insert_resource(LoadHold(false));
    assert_eq!(loading.choose(&modern), Copies { plain: Vec::new(), fading: Vec::new() });
    assert_eq!(loading.joints(), 0);
    loading.app.insert_resource(LoadHold(true));
    let again = loading.settled();
    assert_eq!((again.plain.len(), again.fading.len()), (4, 4));
}
