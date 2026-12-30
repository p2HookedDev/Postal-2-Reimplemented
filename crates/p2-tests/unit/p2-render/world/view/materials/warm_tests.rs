use super::*;
use crate::gpu::compiling::LoadHold;

#[test]
fn plain_effect_proxies_are_unique_and_removed_on_reveal() {
    let mut app = App::new();
    app.init_resource::<Assets<Mesh>>().init_resource::<Assets<MeshLitMaterial>>().init_resource::<Assets<StandardMaterial>>().init_resource::<Assets<BlendedMaterial>>()
        .insert_resource(LoadHold(true)).add_systems(Update, warm_pickups);
    app.update();
    app.update();
    let world = app.world_mut();
    let mut standard = world.query::<&MeshMaterial3d<StandardMaterial>>();
    assert_eq!(standard.iter(world).count(), 2);
    let mut query = world.query::<(&Mesh3d, &MeshMaterial3d<MeshLitMaterial>)>();
    let mut effects = world.query::<(&Mesh3d, &MeshMaterial3d<BlendedMaterial>, Option<&RenderLayers>)>();
    let meshes = world.resource::<Assets<Mesh>>();
    let blended = world.resource::<Assets<BlendedMaterial>>();
    let looks: Vec<_> = effects.iter(world).map(|(mesh, material, layers)| {
        let mesh = meshes.get(&mesh.0).unwrap();
        assert_eq!(mesh.count_vertices(), 1);
        assert_eq!(mesh.get_vertex_size(), 32);
        let material = blended.get(&material.0).unwrap();
        (material.base.alpha_mode, material.base.cull_mode, layers.cloned())
    }).collect();
    assert_eq!(looks.len(), 2);
    assert!(looks.contains(&(AlphaMode::Multiply, Some(Face::Back), Some(RenderLayers::layer(crate::world::components::HUD_PROXY_LAYER)))));
    assert!(looks.contains(&(AlphaMode::Add, None, None)));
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
    assert_eq!(effects.iter(app.world()).count(), 0);
}
