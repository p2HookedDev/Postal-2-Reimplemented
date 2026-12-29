use super::*;
use bevy::MinimalPlugins;
use bevy::asset::{AssetPlugin, Assets, RenderAssetUsages};
use bevy::ecs::change_detection::DetectChanges;
use bevy::mesh::PrimitiveTopology;

#[test]
fn marks_only_users_of_the_modified_mesh() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), MeshIndexPlugin));
    let (a, b) = {
        let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
        let mut add = || meshes.add(Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()));
        (add(), add())
    };
    let user_a = app.world_mut().spawn(Mesh3d(a.clone())).id();
    let user_b = app.world_mut().spawn(Mesh3d(b)).id();
    app.update();
    app.update();
    let tick = |app: &App, entity: Entity| app.world().entity(entity).get_ref::<Mesh3d>().unwrap().last_changed();
    let modify = |app: &mut App| {
        let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
        let mut mesh = meshes.get_mut(&a).unwrap();
        let _ = &mut *mesh;
    };

    let (before_a, before_b) = (tick(&app, user_a), tick(&app, user_b));
    modify(&mut app);
    app.update();
    assert_ne!(tick(&app, user_a), before_a);
    assert_eq!(tick(&app, user_b), before_b);

    app.world_mut().entity_mut(user_b).insert(Mesh3d(a.clone()));
    app.world_mut().despawn(user_a);
    app.update();
    let rebound = tick(&app, user_b);
    modify(&mut app);
    app.update();
    assert_ne!(tick(&app, user_b), rebound);
}
