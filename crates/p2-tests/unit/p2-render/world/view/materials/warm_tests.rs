use super::*;
use crate::gpu::compiling::LoadHold;

#[test]
fn plain_effect_proxies_are_unique_and_removed_on_reveal() {
    let mut app = App::new();
    app.init_resource::<Assets<Mesh>>().init_resource::<Assets<MeshLitMaterial>>().init_resource::<Assets<StandardMaterial>>()
        .insert_resource(LoadHold(true)).add_systems(Update, warm_pickups);
    app.update();
    app.update();
    let world = app.world_mut();
    let mut standard = world.query::<&MeshMaterial3d<StandardMaterial>>();
    assert_eq!(standard.iter(world).count(), 2);
    let mut query = world.query::<(&Mesh3d, &MeshMaterial3d<MeshLitMaterial>)>();
    let meshes = world.resource::<Assets<Mesh>>();
    let materials = world.resource::<Assets<MeshLitMaterial>>();
    let mut plain = Vec::new();
    for (mesh, material) in query.iter(world) {
        let mesh = meshes.get(&mesh.0).unwrap();
        assert_eq!(mesh.count_vertices(), 1);
        if mesh.attributes().count() == 3 {
            plain.push(materials.get(&material.0).unwrap().base.alpha_mode);
        }
    }
    assert_eq!(plain.len(), 3);
    assert!(plain.contains(&AlphaMode::Opaque) && plain.contains(&AlphaMode::Premultiplied));
    world.resource_mut::<LoadHold>().0 = false;
    app.update();
    assert_eq!(query.iter(app.world()).count(), 0);
    assert_eq!(standard.iter(app.world()).count(), 0);
}
