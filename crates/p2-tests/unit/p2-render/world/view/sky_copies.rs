use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use bevy::asset::{AssetApp, AssetPlugin};
use bevy::reflect::TypePath;
use bevy::render::render_resource::AsBindGroup;

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
struct Painted {
    #[uniform(0)]
    shade: u32,
    sky: bool,
    copied: Arc<AtomicUsize>,
}

impl Material for Painted {}

impl SkyLook for Painted {
    type Sky = Self;

    fn sky_look(&self) -> Self {
        self.copied.fetch_add(1, Ordering::Relaxed);
        Self { sky: true, ..self.clone() }
    }
}

struct Sky {
    app: App,
    copied: Arc<AtomicUsize>,
}

impl Sky {
    fn new() -> Self {
        let mut app = App::new();
        app.add_plugins((bevy::MinimalPlugins, AssetPlugin::default())).init_asset::<Painted>().add_systems(Update, follow_sky_material::<Painted>);
        Self { app, copied: Arc::default() }
    }

    fn paint(&mut self, shade: u32) -> Handle<Painted> {
        let copied = self.copied.clone();
        self.store().add(Painted { shade, sky: false, copied })
    }

    fn store(&mut self) -> Mut<'_, Assets<Painted>> {
        self.app.world_mut().resource_mut()
    }

    fn draw(&mut self, material: &Handle<Painted>) -> (Entity, Entity) {
        let world = self.app.world_mut();
        let original = world.spawn(MeshMaterial3d(material.clone())).id();
        (original, world.spawn(SkyCopyOf(original)).id())
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.app.update();
        }
    }

    fn twin(&self, copy: Entity) -> Option<AssetId<Painted>> {
        self.app.world().get::<MeshMaterial3d<Painted>>(copy).map(|material| material.id())
    }

    fn drawn(&self, copy: Entity) -> Option<(u32, bool)> {
        self.app.world().resource::<Assets<Painted>>().get(self.twin(copy)?).map(|material| (material.shade, material.sky))
    }

    fn copied(&self) -> usize {
        self.copied.load(Ordering::Relaxed)
    }

    fn stored(&mut self) -> usize {
        self.store().len()
    }
}

#[test]
fn copies_of_one_material_share_a_twin_made_once() {
    let mut sky = Sky::new();
    let paint = sky.paint(1);
    let copies = [(); 3].map(|()| sky.draw(&paint).1);
    sky.settle();
    assert_eq!(copies.map(|copy| sky.drawn(copy)), [Some((1, true)); 3]);
    assert_eq!(copies.map(|copy| sky.twin(copy)), [sky.twin(copies[0]); 3]);
    assert_ne!(sky.twin(copies[0]), Some(paint.id()));
    assert_eq!((sky.copied(), sky.stored()), (1, 2));
}

#[test]
fn a_change_updates_the_twin_in_place_and_other_changes_copy_nothing() {
    let mut sky = Sky::new();
    let [paint, unrelated] = [1, 9].map(|shade| sky.paint(shade));
    let copies = [(); 2].map(|()| sky.draw(&paint).1);
    sky.settle();
    let twin = sky.twin(copies[0]).unwrap();

    sky.store().get_mut(&unrelated).unwrap().shade = 8;
    sky.store().get_mut(twin).unwrap().shade = 7;
    sky.settle();
    assert_eq!((sky.copied(), sky.store().get(&paint).unwrap().shade), (1, 1));

    for shade in [2, 3] {
        sky.store().get_mut(&paint).unwrap().shade = shade;
    }
    sky.settle();
    assert_eq!(copies.map(|copy| (sky.twin(copy), sky.drawn(copy))), [(Some(twin), Some((3, true))); 2]);
    assert_eq!((sky.copied(), sky.stored()), (2, 3));
}

#[test]
fn a_swap_keeps_the_twin_another_copy_draws_and_frees_it_after_the_last() {
    let mut sky = Sky::new();
    let [first, second] = [1, 2].map(|shade| sky.paint(shade));
    let [(moved, moved_copy), (kept, kept_copy)] = [(); 2].map(|()| sky.draw(&first));
    sky.settle();
    let shared = sky.twin(kept_copy);

    sky.app.world_mut().entity_mut(moved).insert(MeshMaterial3d(second.clone()));
    sky.settle();
    assert_eq!((sky.drawn(moved_copy), sky.drawn(kept_copy)), (Some((2, true)), Some((1, true))));
    assert_eq!((sky.twin(kept_copy), sky.stored()), (shared, 4));

    sky.app.world_mut().entity_mut(kept).insert(MeshMaterial3d(second));
    sky.settle();
    assert_eq!((sky.twin(kept_copy), sky.stored()), (sky.twin(moved_copy), 3));

    sky.store().get_mut(&first).unwrap().shade = 5;
    sky.settle();
    assert_eq!(sky.copied(), 2);
    sky.app.world_mut().entity_mut(kept).insert(MeshMaterial3d(first));
    sky.settle();
    assert_eq!((sky.drawn(kept_copy), sky.copied(), sky.stored()), (Some((5, true)), 3, 4));
}

#[test]
fn leaving_a_level_frees_the_twins_even_when_a_cache_keeps_the_material() {
    let mut sky = Sky::new();
    let [cached, dropped] = [1, 2].map(|shade| sky.paint(shade));
    let originals = [&cached, &dropped].map(|paint| sky.draw(paint).0);
    drop(dropped);
    sky.settle();
    assert_eq!(sky.stored(), 4);
    for original in originals {
        sky.app.world_mut().despawn(original);
    }
    sky.settle();
    assert_eq!(sky.stored(), 1);

    let (_, copy) = sky.draw(&cached);
    sky.settle();
    assert_eq!((sky.drawn(copy), sky.stored()), (Some((1, true)), 2));
}

#[test]
fn a_removed_material_takes_its_twin_and_a_replacement_brings_a_new_one() {
    let mut sky = Sky::new();
    let paint = sky.paint(1);
    let (_, copy) = sky.draw(&paint);
    sky.settle();
    let mut look = sky.store().remove(&paint).unwrap();
    sky.settle();
    assert_eq!((sky.twin(copy), sky.stored()), (None, 0));

    look.shade = 4;
    sky.store().insert(&paint, look).unwrap();
    sky.settle();
    assert_eq!((sky.drawn(copy), sky.stored()), (Some((4, true)), 2));
}

#[test]
fn a_twin_of_another_type_follows_only_its_original() {
    let mut app = App::new();
    app.add_plugins((bevy::MinimalPlugins, AssetPlugin::default()))
        .init_asset::<StandardMaterial>()
        .init_asset::<SkyStandardMaterial>()
        .add_systems(Update, follow_sky_material::<StandardMaterial>);
    let looks = [0.25, 0.75].map(|metallic| app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial { metallic, ..Default::default() }));
    let copies = [1, 0].map(|look: usize| {
        let original = app.world_mut().spawn(MeshMaterial3d(looks[look].clone())).id();
        app.world_mut().spawn(SkyCopyOf(original)).id()
    });
    let drawn = |app: &App| {
        copies.map(|copy| {
            let twin = app.world().get::<MeshMaterial3d<SkyStandardMaterial>>(copy).unwrap();
            app.world().resource::<Assets<SkyStandardMaterial>>().get(&twin.0).unwrap().base.metallic
        })
    };
    app.update();
    assert_eq!(drawn(&app), [0.75, 0.25]);
    app.world_mut().resource_mut::<Assets<StandardMaterial>>().get_mut(&looks[0]).unwrap().metallic = 0.5;
    for _ in 0..2 {
        app.update();
    }
    assert_eq!(drawn(&app), [0.75, 0.5]);
}
