use super::*;
use bevy::time::TimeUpdateStrategy;
use std::time::Duration;

#[test]
fn a_blocked_corona_fades_out_and_one_in_reach_fades_in() {
    let mut app = App::new();
    app.add_plugins(bevy::time::TimePlugin)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
        .init_resource::<LevelCollision>()
        .add_plugins(CoronaPlugin);
    app.world_mut().spawn(SceneView::default());
    let parent = app.world_mut().spawn((ZoneCulled { zones: Vec::new(), min: [0.0; 3], max: [0.0; 3], only_from: None }, Visibility::Inherited)).id();
    let location = Vector::from([100.0, 0.0, 0.0]);
    let rotation = Rotator::from([0; 3]);
    let look = CoronaLook { image: Handle::default(), origin: Vec3::ZERO, location, rotation, size: 1024.0, draw_scale3d: [1.0; 3], hue: 0, saturation: 255, sizes: None, light_radius: 0.0 };
    let place = CoronaPlace { gone: false, location, rotation, blocked: false };
    let [blocked, open] = [(); 2].map(|_| app.world_mut().spawn((look.clone(), place, Transform::default(), Visibility::Hidden, ChildOf(parent))).id());
    let shown = |app: &App, corona: Entity| *app.world().entity(corona).get::<Visibility>().expect("a visibility");
    for _ in 0..5 {
        app.update();
    }
    assert_eq!([shown(&app, blocked), shown(&app, open)], [Visibility::Inherited; 2]);
    app.world_mut().entity_mut(blocked).insert(CoronaPlace { blocked: true, ..place });
    for _ in 0..6 {
        app.update();
    }
    assert_eq!([shown(&app, blocked), shown(&app, open)], [Visibility::Hidden, Visibility::Inherited]);
    let color = app.world().entity(open).get::<CoronaColor>().expect("a colour").0;
    assert!(color[0] > 0.0);
}

#[test]
fn a_moved_corona_takes_the_zones_of_its_new_place() {
    use crate::world::level_collision::StaticCollision;
    let collision = StaticCollision {
        model: crate::world::view::two_zone_model(),
        terrains: Vec::new(),
        meshes: Vec::new(),
        mesh_set: p2_collision::MeshSet::default(),
        solid_meshes: Vec::new(),
        solid_set: p2_collision::MeshSet::default(),
        lamp_casters: Vec::new(),
        bsp_opaque: Default::default(),
        lamp_masked: Vec::new(),
        fixtures: Vec::new(),
    };
    let mut app = App::new();
    app.add_plugins(bevy::time::TimePlugin)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
        .insert_resource(LevelCollision(Some(std::sync::Arc::new(collision))))
        .add_plugins(CoronaPlugin);
    app.world_mut().spawn(SceneView::default());
    let parent = app.world_mut().spawn(Visibility::Inherited).id();
    let rotation = Rotator::from([0; 3]);
    let place = |z: f32| CoronaPlace { gone: false, location: Vector::from([100.0, 0.0, z]), rotation, blocked: false };
    let look = CoronaLook { image: Handle::default(), origin: Vec3::ZERO, location: place(-50.0).location, rotation, size: 1024.0, draw_scale3d: [1.0; 3], hue: 0, saturation: 255, sizes: None, light_radius: 0.0 };
    let corona = app.world_mut().spawn((look, place(-50.0), Transform::default(), Visibility::Hidden, ChildOf(parent))).id();
    let held = |app: &App| app.world().get::<ZoneCulled>(parent).map(|zone| (zone.zones.clone(), zone.min));
    let changed = |app: &App| app.world().entity(parent).get_change_ticks::<ZoneCulled>().map(|ticks| ticks.changed);
    let move_to = |app: &mut App, z: f32| {
        app.world_mut().entity_mut(corona).insert(place(z));
        app.update();
    };
    app.update();
    assert_eq!(held(&app), Some((vec![1], [100.0, 0.0, -50.0])));
    move_to(&mut app, 50.0);
    assert_eq!(held(&app), Some((vec![2], [100.0, 0.0, 50.0])));
    let rezoned = changed(&app);
    move_to(&mut app, 60.0);
    assert_eq!(held(&app), Some((vec![2], [100.0, 0.0, 60.0])));
    assert_eq!(changed(&app), rezoned);
}
